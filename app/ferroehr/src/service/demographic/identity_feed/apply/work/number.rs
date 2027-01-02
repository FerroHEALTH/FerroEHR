// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose a number is that a message announces for a patient: theirs, or another one's
//! who has it already (`number`, #8857).
//!
//! A number of another patient stays where it is, and so does one on a `PERSON` of
//! nobody the Registry named; what else the message says is worked in. No specification
//! governs these rules: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use openehr_rm::prelude::DvIdentifier;
use sqlx::PgConnection;
use uuid::Uuid;

use super::super::super::number::{self, Claim};
use super::super::super::owner::{line, stands_for};
use super::super::super::plan::Row;
use super::super::super::{
    ChangeKind, FeedEvent, Identifier, LeftOut, Refusal, body, left_out, owner, plan, waiting,
};
use super::super::ApplyError;
use super::Work;
use crate::party_binding::grants::caller::patient::CarriedRow;

/// What becomes of a number a `PERSON` carries once the message is worked in.
#[derive(Clone, PartialEq, Eq)]
enum Hold {
    /// Its patient, this one, gives it up.
    GivesUp(String),
    /// Its patient keeps it.
    Keeps,
    /// Its patient waits to be merged into this one, and keeps it until then.
    Waits,
    /// The `PERSON` is of nobody the Registry named.
    Nobodys,
}

/// Whose a number is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    /// Nobody else has it.
    Theirs,
    /// Another patient has it, or the Registry states it for one as well.
    Anothers,
    /// The `PERSON` of a patient who waits to be merged into this one carries it.
    Waits,
    /// A `PERSON` of nobody the Registry named carries it.
    Nobodys,
}

/// The identifier `row` carries, without who carries it.
fn named(row: &CarriedRow) -> Row {
    Row {
        issuer: row.issuer.clone(),
        value: row.value.clone(),
        identifier_type: row.identifier_type.clone(),
    }
}

impl Work<'_> {
    /// Makes `holder`, the `PERSON` of the patient `pix`, carry `identifier`: moved from
    /// the `PERSON` whose identity gave it up, or written when no `PERSON` carries it.
    /// One of another patient stays there, and `pix` waits for it. One that came off the
    /// `PERSON` of a patient whose merge waits goes back there (#8878).
    ///
    /// # Errors
    /// [`Refusal::NoHolder`] when `holder` is deleted and
    /// [`Refusal::UnknownDomainType`] as it says; a failure of the reads.
    pub(super) async fn gain(
        &mut self,
        tx: &mut PgConnection,
        (holder, pix): (Uuid, &str),
        identifier: &Identifier,
    ) -> Result<(), ApplyError> {
        let key = (holder, identifier.system.clone(), identifier.value.clone());
        if self.added.contains(&key) {
            return Ok(());
        }
        let rows = self.rows(tx, identifier).await?;
        if rows.iter().any(|row| row.holder == holder) {
            return Ok(());
        }
        if self.person(holder).await?.is_none() {
            return Err(ApplyError::Refused(Refusal::NoHolder));
        }
        let whose = self.whose_number(tx, &rows, pix, identifier).await?;
        if matches!(whose, Whose::Nobodys | Whose::Waits) {
            return Ok(());
        }
        let kept = left_out::kept(tx, pix, identifier).await?;
        let identifier_type = match &kept {
            Some(kept) => Some(kept.identifier_type.clone()),
            None => self.type_of(tx, &rows, identifier).await?,
        };
        let Some(identifier_type) = identifier_type else {
            tracing::error!(
                issuer = %identifier.system,
                "an ITI-93 message links an identifier of a domain with no DV_IDENTIFIER type: \
                 name the domain in [[pix.identifier_domain]] and retry the message"
            );
            return Err(ApplyError::Refused(Refusal::UnknownDomainType));
        };
        // NOTE: our own design (#8867), a number of a sign-in's type would be a way to sign in.
        if self
            .service
            .binding
            .sign_in_types()
            .contains(&identifier_type)
        {
            self.left_out.insert(LeftOut::SignIn);
            self.signs_in.insert(pix.to_owned());
            return Ok(());
        }
        if whose == Whose::Anothers {
            self.wait(pix, identifier, identifier_type);
            return Ok(());
        }
        // NOTE: our own design (#8878), until the merge is decided its number finds the record of the
        // merged patient alone, so it is never written on the survivor's PERSON.
        let key = match kept {
            Some(kept) => {
                let key = (kept.person_id, key.1, key.2);
                if self.added.contains(&key) || self.is_policy_party(tx, kept.person_id).await? {
                    return Ok(());
                }
                if self.person(kept.person_id).await?.is_none() {
                    return Err(ApplyError::Refused(Refusal::NoHolder));
                }
                key
            }
            None => key,
        };
        let holder = key.0;
        let value = openehr_its::json::to_canonical_value(&DvIdentifier {
            issuer: Some(identifier.system.clone()),
            assigner: None,
            id: identifier.value.clone(),
            r#type: (!identifier_type.is_empty()).then_some(identifier_type),
        });
        let path = self.path.clone();
        let service = self.service;
        if let Some(person) = self.person(holder).await?
            && !body::push_identifier(&mut person.body, &path, &value)
        {
            person.body = service
                .mapped_party_body(Some(&person.body), &person.template, &[(path, value)])
                .await?;
        }
        self.added.insert(key);
        Ok(())
    }

    /// Gives the `PERSON` `waits` of a patient whose merge waits back each number that came
    /// off it and that `event`, which states that merge, states for them (#8878).
    ///
    /// # Errors
    /// What `gain` returns.
    pub(super) async fn come_back(
        &mut self,
        tx: &mut PgConnection,
        (waits, event): (Uuid, &FeedEvent),
    ) -> Result<(), ApplyError> {
        for identifier in &event.identifiers {
            if left_out::kept(tx, &event.id, identifier).await?.is_some() {
                self.gain(tx, (waits, &event.id), identifier).await?;
            }
        }
        Ok(())
    }

    /// Takes the identifiers `event` announces for an identity without a `PERSON`
    /// off every `PERSON` whose patient gives it up. The identity waits for one that is
    /// another patient's as well, whether or not that one has a `PERSON`.
    ///
    /// # Errors
    /// A failure of the reads.
    pub(super) async fn withdraw(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
    ) -> Result<(), ApplyError> {
        for identifier in &event.identifiers {
            let rows = self.rows(tx, identifier).await?;
            let waits = match self.whose_number(tx, &rows, &event.id, identifier).await? {
                Whose::Anothers => true,
                Whose::Nobodys | Whose::Waits => false,
                Whose::Theirs => {
                    !self.others_stated(&event.id, identifier).is_empty()
                        || number::claimed_type(tx, identifier).await?.is_some()
                }
            };
            if waits && let Some(kind) = self.type_of(tx, &rows, identifier).await? {
                self.wait(&event.id, identifier, kind);
            }
        }
        Ok(())
    }

    /// The `PERSON`s that carry `identifier` and from which this apply did not take it.
    async fn rows(
        &self,
        tx: &mut PgConnection,
        identifier: &Identifier,
    ) -> Result<Vec<CarriedRow>, ApplyError> {
        let mut rows = plan::carried(tx, identifier).await?;
        rows.retain(|row| !self.removed.contains(&(row.holder, named(row))));
        Ok(rows)
    }

    /// Whose `identifier` is, which the message announces for `pix` and `rows` carry. It
    /// leaves the `PERSON` of each patient who gives it up.
    async fn whose_number(
        &mut self,
        tx: &mut PgConnection,
        rows: &[CarriedRow],
        pix: &str,
        identifier: &Identifier,
    ) -> Result<Whose, ApplyError> {
        let mut whose = Whose::Theirs;
        for row in rows {
            if self.is_policy_party(tx, row.holder).await? {
                whose = Whose::Nobodys;
                continue;
            }
            match self.hold(tx, row.holder, pix, identifier).await? {
                Hold::GivesUp(patient) => {
                    self.remove(row.holder, named(row)).await?;
                    self.given_up.insert((
                        patient,
                        identifier.system.clone(),
                        identifier.value.clone(),
                    ));
                }
                Hold::Keeps if whose == Whose::Theirs => whose = Whose::Anothers,
                Hold::Waits if whose == Whose::Theirs => whose = Whose::Waits,
                Hold::Keeps | Hold::Waits => {}
                Hold::Nobodys => {
                    self.nobodys.insert(row.holder);
                    whose = Whose::Nobodys;
                }
            }
        }
        // NOTE: our own design (#8857), the survivor of a merge is the patient who had it, so the
        // number stays with them whoever waits for it.
        if whose == Whose::Theirs
            && !self.had(pix, identifier)
            && self.is_stated_for_another(tx, pix, identifier).await?
        {
            whose = Whose::Anothers;
        }
        Ok(whose)
    }

    /// Whether the patient `pix` stands for had `identifier` on a `PERSON` this message
    /// took it off.
    fn had(&self, pix: &str, identifier: &Identifier) -> bool {
        self.given_up.contains(&(
            stands_for(&self.message.events, pix).to_owned(),
            identifier.system.clone(),
            identifier.value.clone(),
        ))
    }

    /// The changes of the message that state `identifier` for a patient other than `pix`.
    fn others_stated(&self, pix: &str, identifier: &Identifier) -> Vec<&FeedEvent> {
        let events = &self.message.events;
        let own = stands_for(events, pix);
        let states = |event: &&FeedEvent| {
            matches!(event.kind, ChangeKind::Create | ChangeKind::Update)
                && event.replaced_by.is_none()
                && event.active != Some(false)
                && event.identifiers.contains(identifier)
                && stands_for(events, &event.id) != own
        };
        events.iter().filter(states).collect()
    }

    /// Whether the Registry states `identifier` for a patient other than `pix` who has, or
    /// gets here, a `PERSON` it could open the record of. Neither has it then: nothing
    /// says whose it is.
    async fn is_stated_for_another(
        &self,
        tx: &mut PgConnection,
        pix: &str,
        identifier: &Identifier,
    ) -> Result<bool, ApplyError> {
        for event in self.others_stated(pix, identifier) {
            let known = plan::identity(tx, &event.id).await?.unwrap_or_default();
            if known.person.is_some()
                || !(known.erased || event.pseudonyms.is_empty())
                || self.had(&event.id, identifier)
            {
                return Ok(true);
            }
        }
        Ok(number::is_claimed(tx, identifier, &self.named()).await?)
    }

    /// The `DV_IDENTIFIER` type `identifier` is written with: that of a `PERSON` it comes
    /// from, else the one its domain has.
    async fn type_of(
        &self,
        tx: &mut PgConnection,
        rows: &[CarriedRow],
        identifier: &Identifier,
    ) -> Result<Option<String>, ApplyError> {
        if let Some(row) = rows.first() {
            return Ok(Some(row.identifier_type.clone()));
        }
        let configured = self.service.pmir_domains.get(&identifier.system);
        if let Some(named) = configured.or_else(|| self.released_types.get(&identifier.system)) {
            return Ok(Some(named.clone()));
        }
        if let Some(kept) = number::claimed_type(tx, identifier).await? {
            return Ok(Some(kept));
        }
        Ok(plan::domain_type(tx, &identifier.system).await?)
    }

    /// Has `pix` wait for `identifier`, which another patient has.
    fn wait(&mut self, pix: &str, identifier: &Identifier, identifier_type: String) {
        self.claims.insert(Claim {
            issuer: identifier.system.clone(),
            value: identifier.value.clone(),
            pix: pix.to_owned(),
            identifier_type,
        });
    }

    /// The patients the message says something of.
    fn named(&self) -> Vec<String> {
        let events = self.message.events.iter();
        events.map(|event| event.id.clone()).collect()
    }

    /// Keeps which patients of the message wait for a number of another one.
    ///
    /// # Errors
    /// A failure of the store.
    pub(super) async fn keep_claims(&self, tx: &mut PgConnection) -> Result<(), ApplyError> {
        number::keep(tx, &self.named(), &self.claims).await?;
        // NOTE: our own design (#8863), the Registry can have stated a number a PERSON got here for
        // a patient without one, of whom nothing is kept.
        let holders: Vec<Uuid> = self.added.iter().map(|(holder, ..)| *holder).collect();
        for (holder, issuer, value) in &self.added {
            left_out::given_back(tx, *holder, (issuer, value)).await?;
        }
        sqlx::query(
            "UPDATE pmir_identity SET numbers_to_ask_since = COALESCE( \
                      CASE WHEN NOT numbers_to_ask_behind THEN numbers_to_ask_since END, now()), \
                    numbers_to_ask_behind = false \
              WHERE person_id = ANY ($1) AND merged_into IS NULL",
        )
        .bind(&holders)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// The `PERSON`s this message leaves as they are, whose splits stay: of nobody the
    /// Registry named with a number it announces, or with a sign-in and a pseudonym it says
    /// is another's.
    pub(in super::super) fn untouched(&self) -> Vec<Uuid> {
        self.nobodys.union(&self.astray).copied().collect()
    }

    /// What becomes of `identifier` on the `PERSON` `from`: its identity gives it up when
    /// it is merged, merged here, deleted, or announced without it. One that waits to be
    /// merged into `pix` keeps it, and one that waits for another gives it up when that
    /// one is announced without it.
    async fn hold(
        &self,
        tx: &mut PgConnection,
        from: Uuid,
        pix: &str,
        identifier: &Identifier,
    ) -> Result<Hold, ApplyError> {
        let Some(patient) = owner::patient(tx, from).await? else {
            return Ok(Hold::Nobodys);
        };
        let Some(own) = plan::identity_of(tx, from).await? else {
            return Ok(Hold::Nobodys);
        };
        if self.waits_into(tx, &own, pix).await? {
            return Ok(Hold::Waits);
        }
        let merged = plan::identity(tx, &own)
            .await?
            .is_some_and(|identity| identity.merged_into.is_some());
        // NOTE: our own design (#8867), the merge may be worked in after its survivor is announced.
        if !merged && own != pix && stands_for(&self.message.events, &own) == pix {
            let mut persons = vec![from];
            for one in line(&self.message.events, &own) {
                persons.extend(
                    plan::identity(tx, one)
                        .await?
                        .and_then(|known| known.person),
                );
            }
            if waiting::is_protected(tx, &persons).await? {
                return Ok(Hold::Waits);
            }
        }
        let survivor = waiting::survivor_of(tx, &own).await?;
        let speaks = survivor.as_ref().unwrap_or(&own);
        let gives_up = merged
            || self.message.events.iter().any(|event| {
                event.id == *speaks
                    && (matches!(event.kind, ChangeKind::Merge | ChangeKind::Delete)
                        || !event.identifiers.contains(identifier))
            });
        Ok(if gives_up {
            Hold::GivesUp(stands_for(&self.message.events, &patient).to_owned())
        } else {
            Hold::Keeps
        })
    }
}
