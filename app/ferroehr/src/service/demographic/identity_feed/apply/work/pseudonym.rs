// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The pseudonyms an applied message announces: the `PERSON` that declares
//! them, made when there is none, and what one may never do.
//!
//! A pseudonym is the reference by which an EHR names its patient, so a
//! `PERSON` declaring the wrong one opens somebody else's record. It is
//! declared where nobody declares it, and one that another identity's `PERSON`
//! declares refuses the message. Only a merge, and the undoing of one, takes it
//! from one `PERSON` to another. No specification governs these rules: our own
//! design (#8337).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body an \
              applied identity change makes"
)]

use std::collections::BTreeSet;

use openehr_rm::prelude::DvIdentifier;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use super::super::super::body::{self, SubjectRef, named};
use super::super::super::owner::{self, Announced};
use super::super::super::plan;
use super::super::super::{ChangeKind, FeedEvent, Identifier, Refusal};
use super::super::super::{question, waiting};
use super::super::ApplyError;
use super::{Base, Person, Work};
use crate::templates::identity::canonical_key;

/// The `DV_IDENTIFIER.type` a pseudonym is declared with: HL7 v2 table 0203,
/// the patient internal identifier.
const PSEUDONYM_TYPE: &str = "PI";

/// Whose a `PERSON` is, to the identity a message announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    /// Of no identity the feed named.
    Nobodys,
    /// Its own.
    Own,
    /// Of an identity the same message merges into it.
    Merging,
    /// Of an identity that waits to be merged into it.
    Waiting,
    /// Of an identity that stands merged into it.
    Merged,
    /// Of an identity it was merged into until this message, when it had no
    /// `PERSON` of its own.
    Survivors,
    /// Of any other identity.
    Anothers,
}

/// The refusal of a pseudonym at `check`, which the log names without a value.
fn held_at(check: &'static str) -> ApplyError {
    tracing::warn!(
        check,
        "a pseudonym of an ITI-93 message is another patient's"
    );
    ApplyError::Refused(Refusal::PseudonymHeld)
}

/// `pseudonym` as a record subject reference.
fn reference(pseudonym: &Identifier) -> SubjectRef {
    (pseudonym.system.clone(), pseudonym.value.clone())
}

impl Work<'_> {
    /// Refuses `pseudonyms` when the `[privacy]` subject rule admits one of them
    /// not: an EHR could not name its patient by it.
    ///
    /// # Errors
    /// [`Refusal::NotPseudonymous`].
    pub(super) fn admit(&self, pseudonyms: &[Identifier]) -> Result<(), ApplyError> {
        let admitted = pseudonyms.iter().all(|pseudonym| {
            self.service
                .privacy
                .admits_subject(&pseudonym.system, &pseudonym.value)
        });
        if admitted {
            Ok(())
        } else {
            Err(ApplyError::Refused(Refusal::NotPseudonymous))
        }
    }

    /// The identities `pix` stands merged into, one after the other.
    pub(super) async fn line(
        tx: &mut PgConnection,
        pix: &str,
    ) -> Result<BTreeSet<String>, ApplyError> {
        let mut line = BTreeSet::new();
        let mut next = Some(pix.to_owned());
        while let Some(pix) = next {
            next = plan::standing_merge(tx, &pix)
                .await?
                .map(|merge| merge.survivor_pix);
            line.insert(pix);
        }
        Ok(line)
    }

    /// The `PERSON`s that declare `pseudonym` as this apply leaves them so far.
    async fn declarers(
        &self,
        tx: &mut PgConnection,
        pseudonym: &Identifier,
    ) -> Result<BTreeSet<Uuid>, ApplyError> {
        let subject = [reference(pseudonym)];
        let mut declarers: BTreeSet<Uuid> = plan::declarers(tx, pseudonym)
            .await?
            .into_iter()
            .filter(|holder| !self.persons.contains_key(holder))
            .collect();
        declarers.extend(
            self.persons
                .iter()
                .filter(|(_, person)| body::declares(&person.body, &subject))
                .map(|(holder, _)| *holder),
        );
        Ok(declarers)
    }

    /// Whose the `PERSON` `holder` is to the identity `pix`, into which
    /// `merging` is being merged.
    async fn whose(
        &self,
        tx: &mut PgConnection,
        holder: Uuid,
        pix: &str,
        merging: Option<&str>,
    ) -> Result<Whose, ApplyError> {
        let Some(owner) = owner::of(tx, holder).await? else {
            return Ok(Whose::Nobodys);
        };
        if owner == pix {
            return Ok(Whose::Own);
        }
        if self
            .freed
            .get(pix)
            .is_some_and(|line| line.contains(&owner))
        {
            return Ok(Whose::Survivors);
        }
        let merges_here = |event: &FeedEvent| {
            event.kind == ChangeKind::Merge
                && event.id == owner
                && event.replaced_by.as_deref() == Some(pix)
        };
        let merged_into = plan::identity(tx, &owner)
            .await?
            .and_then(|identity| identity.merged_into);
        Ok(if merged_into.as_deref() == Some(pix) {
            Whose::Merged
        } else if merging == Some(owner.as_str()) || self.message.events.iter().any(merges_here) {
            Whose::Merging
        } else if self.waits_into(tx, &owner, pix).await? {
            Whose::Waiting
        } else {
            Whose::Anothers
        })
    }

    /// The `PERSON` of the identity `pix` a merge of `merging` names as its
    /// survivor, which none carries yet: that of the pseudonyms the message
    /// announces for it; `None` when it announces none.
    ///
    /// # Errors
    /// As [`Self::holder`].
    pub(super) async fn survivor(
        &mut self,
        tx: &mut PgConnection,
        pix: &str,
        merging: (&str, Option<Uuid>),
    ) -> Result<Option<Uuid>, ApplyError> {
        let Some(event) = self
            .announcement(pix)
            .filter(|event| event.kind != ChangeKind::Delete && !event.pseudonyms.is_empty())
            .cloned()
        else {
            return Ok(None);
        };
        self.admit(&event.pseudonyms)?;
        self.holder(tx, &event, Some(merging)).await
    }

    /// The `PERSON` of the identity `event` announces with a pseudonym, which is
    /// bound to none: the one that declares a pseudonym of it, the one that
    /// carries an identifier of it, or else one made for it; `None` for one whose
    /// `PERSON` was erased, or into whom such a one is merged, which gets none made
    /// (GDPR Art. 17, #8686).
    ///
    /// `merging` is the identity being merged into it, with its `PERSON`, whose
    /// pseudonyms and identifiers the survivor announces already.
    ///
    /// # Errors
    /// [`Refusal::PseudonymHeld`] when another identity's `PERSON` declares one
    /// of the pseudonyms, or the one found by an identifier declares another;
    /// [`Refusal::Ambiguous`] when several are found; those of [`Self::make`].
    pub(super) async fn holder(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
        merging: Option<(&str, Option<Uuid>)>,
    ) -> Result<Option<Uuid>, ApplyError> {
        let (merged, exclude) = merging.map_or((None, None), |(pix, person)| (Some(pix), person));
        let mut own = BTreeSet::new();
        for pseudonym in &event.pseudonyms {
            for declarer in self.declarers(tx, pseudonym).await? {
                match self.whose(tx, declarer, &event.id, merged).await? {
                    Whose::Own | Whose::Nobodys if Some(declarer) != exclude => {
                        own.insert(declarer);
                    }
                    Whose::Anothers => return Err(held_at("holder")),
                    _ => {}
                }
            }
        }
        let mut own = own.into_iter();
        match (own.next(), own.next()) {
            (Some(_), Some(_)) => return Err(ApplyError::Refused(Refusal::Ambiguous)),
            (Some(person), None) => return Ok(Some(person)),
            (None, _) => {}
        }
        let announced = Announced::by(event, &self.message.events, &self.message.holders);
        if let Some(found) = owner::resolve(tx, announced, None, exclude).await?
            && matches!(
                self.whose(tx, found, &event.id, merged).await?,
                Whose::Own | Whose::Nobodys
            )
        {
            self.unclaimed(found, event, &[]).await?;
            return Ok(Some(found));
        }
        let into_them = self.message.events.iter().filter(|change| {
            change.kind == ChangeKind::Merge && change.replaced_by.as_ref() == Some(&event.id)
        });
        let same: Vec<&str> = std::iter::once(event.id.as_str())
            .chain(merged)
            .chain(into_them.map(|change| change.id.as_str()))
            .collect();
        if plan::erased(tx, &same).await? {
            tracing::info!(
                "an ITI-93 message announces a patient whose PERSON was erased here; none is made"
            );
            crate::telemetry::metrics::metrics()
                .pmir_persons_not_made
                .add(1, &[]);
            return Ok(None);
        }
        self.make(tx, event).await.map(Some)
    }

    /// Takes the pseudonyms `event` announces for an identity without a `PERSON` off
    /// the survivors this apply unmerged it from, whose they are not.
    pub(super) async fn disown(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
    ) -> Result<(), ApplyError> {
        for pseudonym in &event.pseudonyms {
            let subject = [reference(pseudonym)];
            for declarer in self.declarers(tx, pseudonym).await? {
                if self.whose(tx, declarer, &event.id, None).await? == Whose::Survivors {
                    self.may_move([declarer, declarer], &subject);
                    self.take_off(declarer, &subject).await?;
                    self.forget(tx, &event.id, &subject).await?;
                }
            }
        }
        Ok(())
    }

    /// Takes the record subjects `subjects` off the `PERSON` `from`, for nobody.
    pub(super) async fn take_off(
        &mut self,
        from: Uuid,
        subjects: &[SubjectRef],
    ) -> Result<(), ApplyError> {
        if let Some(person) = self.person(from).await? {
            body::take_record_subjects(&mut person.body, subjects);
        }
        Ok(())
    }

    /// Takes each pseudonym whose patient the Registry changed, as it is held, off every
    /// `PERSON` that declares it by now and is not its patient's, and out of the merges
    /// that stand, whose undoing would give it back. A `PERSON` with a sign-in or a
    /// representation keeps it, split, for an administrator.
    ///
    /// # Errors
    /// A failure of the reads.
    pub(super) async fn give_up(&mut self, tx: &mut PgConnection) -> Result<(), ApplyError> {
        self.omitted.judge_astray_anew();
        for one in self.held.clone() {
            let subject = std::slice::from_ref(&one.subject);
            let declarers: Vec<Uuid> = self
                .declarers(tx, &one.pseudonym())
                .await?
                .into_iter()
                .collect();
            for declarer in plan::declared_astray(tx, &one, &declarers).await? {
                if waiting::is_protected(tx, &[declarer]).await? {
                    let events = self.message.events.iter();
                    let of = events.filter(|event| one.concerns(event));
                    self.omitted
                        .astray(declarer, of.map(|event| event.id.clone()));
                    continue;
                }
                self.take_off(declarer, subject).await?;
                if let Some(person) = self.person(declarer).await? {
                    person.removes = true;
                }
                sqlx::query(
                    "UPDATE pmir_merge m SET subjects = (SELECT COALESCE(jsonb_agg(s.subject \
                       ORDER BY s.at), '[]') FROM jsonb_array_elements(m.subjects) \
                       WITH ORDINALITY s (subject, at) \
                       WHERE NOT (s.subject ->> 0 = $1 AND lower(s.subject ->> 1) = lower($2))) \
                     WHERE m.reverted_by IS NULL AND EXISTS (SELECT FROM \
                       jsonb_array_elements(m.subjects) s (subject) \
                       WHERE s.subject ->> 0 = $1 AND lower(s.subject ->> 1) = lower($2))",
                )
                .bind(&one.subject.0)
                .bind(&one.subject.1)
                .execute(&mut *tx)
                .await?;
            }
        }
        Ok(())
    }

    /// `event` with the pseudonyms its patient has: none for a delete, and those whose
    /// patient the Registry changed as they are held.
    pub(super) fn settled(&self, event: &FeedEvent) -> FeedEvent {
        FeedEvent {
            pseudonyms: match event.kind {
                ChangeKind::Delete => Vec::new(),
                _ => question::settled(&event.id, &event.pseudonyms, &self.held),
            },
            ..event.clone()
        }
    }

    /// Holds that `found`, the `PERSON` of the patient `event` announces, declares
    /// no pseudonym of the domain but the announced ones and those merges `brought`.
    ///
    /// # Errors
    /// [`Refusal::PseudonymHeld`] when it does: the index and the `PERSON`
    /// disagree on whose record is meant.
    pub(super) async fn unclaimed(
        &mut self,
        found: Uuid,
        event: &FeedEvent,
        brought: &[SubjectRef],
    ) -> Result<(), ApplyError> {
        let announced: Vec<SubjectRef> = event.pseudonyms.iter().map(reference).collect();
        let declared = self
            .person(found)
            .await?
            .map_or_default(|person| body::record_subjects(&person.body));
        let foreign = declared.iter().any(|subject| {
            announced.iter().any(|(domain, _)| *domain == subject.0)
                && !named(&announced, subject)
                && !named(brought, subject)
        });
        if foreign {
            Err(held_at("unclaimed"))
        } else {
            Ok(())
        }
    }

    /// Makes the `PERSON` of the identity `event` announces, with the
    /// pseudonyms nobody declares, and binds the identity to it. Its patient
    /// identifiers follow as those of any `PERSON` do.
    ///
    /// # Errors
    /// [`Refusal::Unmapped`] when the patient mapping has no place for a
    /// pseudonym; the refusals of the template.
    async fn make(&mut self, tx: &mut PgConnection, event: &FeedEvent) -> Result<Uuid, ApplyError> {
        let Some(first) = event.pseudonyms.first() else {
            return Err(ApplyError::Refused(Refusal::Unmapped));
        };
        let (template, drawn) = self.drawn(first).await?;
        let allocated = self.service.allocate_party_id();
        let holder = allocated.id().0;
        self.persons.insert(
            holder,
            Person {
                template,
                base: Base::New(allocated),
                body: body::emptied(drawn),
                removes: false,
            },
        );
        for pseudonym in &event.pseudonyms {
            if self.declarers(tx, pseudonym).await?.is_empty() {
                self.put(holder, pseudonym).await?;
            }
        }
        Self::bind(tx, &event.id, Some(holder), None).await?;
        Ok(holder)
    }

    /// Makes `holder`, the `PERSON` of the identity `event` announces, declare
    /// `pseudonym`.
    ///
    /// # Errors
    /// [`Refusal::PseudonymHeld`] when the `PERSON` of an unrelated identity, or
    /// of none, or more than one `PERSON` declares it, or when nobody does and
    /// `holder` is that of an identity merged into this one, which would keep it, or
    /// is refused by [`Self::unclaimed`];
    /// [`Refusal::NoHolder`] and [`Refusal::Unmapped`] when `holder` cannot take it.
    pub(super) async fn declare(
        &mut self,
        tx: &mut PgConnection,
        holder: Uuid,
        event: &FeedEvent,
        pseudonym: &Identifier,
    ) -> Result<(), ApplyError> {
        let pix = event.id.as_str();
        let declarers = self.declarers(tx, pseudonym).await?;
        if declarers.contains(&holder) {
            return Ok(());
        }
        let mut declarers = declarers.into_iter();
        let declarer = match (declarers.next(), declarers.next()) {
            (None, _) if owner::borrowed(tx, pix, holder).await? => {
                return Err(held_at("borrowed"));
            }
            (None, _) => {
                let brought = plan::moved_into(tx, pix).await?.standing;
                self.unclaimed(holder, event, &brought).await?;
                if self
                    .pseudonym_waits(tx, (pix, holder), None, pseudonym)
                    .await?
                {
                    return Ok(());
                }
                return self.put(holder, pseudonym).await;
            }
            (Some(declarer), None) => declarer,
            (Some(_), Some(_)) => return Err(held_at("declared-twice")),
        };
        let subject = [reference(pseudonym)];
        match self.whose(tx, declarer, pix, None).await? {
            Whose::Merging | Whose::Waiting => Ok(()),
            Whose::Survivors => {
                self.may_move([declarer, holder], &subject);
                self.rehome(declarer, holder, &subject, &subject).await?;
                self.forget(tx, pix, &subject).await
            }
            Whose::Merged => {
                if self
                    .pseudonym_waits(tx, (pix, holder), Some(declarer), pseudonym)
                    .await?
                {
                    return Ok(());
                }
                self.rehome(declarer, holder, &subject, &subject).await?;
                self.withhold(tx, (declarer, holder), &subject).await?;
                self.remember(tx, pix, (declarer, holder), &subject[0])
                    .await
            }
            // NOTE: our own design (#8867), whoever has a sign-in keeps it split, for an administrator.
            Whose::Anothers if self.omitted.is_astray(declarer) => Ok(()),
            Whose::Nobodys | Whose::Own | Whose::Anothers => Err(held_at("declared-elsewhere")),
        }
    }

    /// Whether `pseudonym`, which `declarer` declares by now, waits for an administrator
    /// before the `PERSON` of `patient` does: one of the two has a sign-in or a
    /// representation, and nobody approved it.
    async fn pseudonym_waits(
        &mut self,
        tx: &mut PgConnection,
        patient: (&str, Uuid),
        declarer: Option<Uuid>,
        pseudonym: &Identifier,
    ) -> Result<bool, ApplyError> {
        let subject = reference(pseudonym);
        let from = declarer.unwrap_or(patient.1);
        if self
            .approved
            .as_ref()
            .is_some_and(|wait| wait.is_pseudonym(patient, &subject))
        {
            self.may_move([from, patient.1], &[subject]);
            return Ok(false);
        }
        let waits = self.opens_to_somebody(tx, &[from, patient.1]).await?;
        if waits && self.outdated {
            return Err(ApplyError::Refused(Refusal::ApprovalOutdated));
        }
        if waits {
            self.waits.push(subject);
        }
        Ok(waits)
    }

    /// Takes `subjects`, which go back to the identity `pix`, off the standing
    /// merges that moved them on from its former survivors.
    async fn forget(
        &self,
        tx: &mut PgConnection,
        pix: &str,
        subjects: &[SubjectRef],
    ) -> Result<(), ApplyError> {
        for survivor in self.freed.get(pix).into_iter().flatten() {
            let Some(mut merge) = plan::standing_merge(tx, survivor).await? else {
                continue;
            };
            merge.subjects.retain(|moved| !named(subjects, moved));
            sqlx::query("UPDATE pmir_merge SET subjects = $2 WHERE id = $1")
                .bind(merge.id)
                .bind(sqlx::types::Json(&merge.subjects))
                .execute(&mut *tx)
                .await?;
        }
        Ok(())
    }

    /// Records that `subject` moved from the `PERSON` `from`, of an identity
    /// that stands merged, onto `to`, of `pix`, so the undoing of the merge gives it back.
    /// Nobody has confirmed the merge with it, unless this very pseudonym was approved.
    async fn remember(
        &self,
        tx: &mut PgConnection,
        pix: &str,
        (from, to): (Uuid, Uuid),
        subject: &SubjectRef,
    ) -> Result<(), ApplyError> {
        let Some(merged) = plan::identity_of(tx, from).await? else {
            return Ok(());
        };
        let Some(mut merge) = plan::standing_merge(tx, &merged).await? else {
            return Ok(());
        };
        merge.subjects.push(subject.clone());
        let approved = self
            .approved
            .as_ref()
            .is_some_and(|wait| wait.is_pseudonym((pix, to), subject));
        sqlx::query(
            "UPDATE pmir_merge SET subjects = $2, merged_person = $3, survivor_person = $4, \
                    confirmed_by = CASE WHEN $5 THEN confirmed_by END, \
                    confirmed_at = CASE WHEN $5 THEN confirmed_at END, \
                    confirm_reason = CASE WHEN $5 THEN confirm_reason END \
             WHERE id = $1",
        )
        .bind(merge.id)
        .bind(sqlx::types::Json(&merge.subjects))
        .bind(from)
        .bind(to)
        .bind(approved)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// The patient template's id and a `PERSON` of it that holds `pseudonym` at
    /// the mapped place and nothing else, the element named by the template.
    ///
    /// # Errors
    /// [`Refusal::Unmapped`] when the mapping has no such place; the refusals of
    /// the template.
    async fn drawn(&self, pseudonym: &Identifier) -> Result<(String, Value), ApplyError> {
        let Some((template, path)) = self.service.binding.patient_record_subject() else {
            return Err(ApplyError::Refused(Refusal::Unmapped));
        };
        let value = openehr_its::json::to_canonical_value(&DvIdentifier {
            issuer: Some(pseudonym.system.clone()),
            assigner: None,
            id: pseudonym.value.clone(),
            r#type: Some(PSEUDONYM_TYPE.to_owned()),
        });
        let drawn = self
            .service
            .mapped_party_body(None, template, &[(path.to_owned(), value)])
            .await?;
        Ok((template.to_owned(), drawn))
    }

    /// Writes `pseudonym` into the body of `holder`, at the mapped place of the
    /// patient template.
    ///
    /// # Errors
    /// [`Refusal::NoHolder`] when `holder` is deleted, [`Refusal::Unmapped`]
    /// when it is of another template or the mapping has no such place.
    async fn put(&mut self, holder: Uuid, pseudonym: &Identifier) -> Result<(), ApplyError> {
        let (template, drawn) = self.drawn(pseudonym).await?;
        let template = canonical_key(&template);
        let Some(person) = self.person(holder).await? else {
            return Err(ApplyError::Refused(Refusal::NoHolder));
        };
        if canonical_key(&person.template) == template {
            body::declare(&mut person.body, drawn);
        }
        if body::declares(&person.body, &[reference(pseudonym)]) {
            Ok(())
        } else {
            Err(ApplyError::Refused(Refusal::Unmapped))
        }
    }
}
