// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one apply does to the patient `PERSON`s, change by change: the
//! bodies it edits, the identifiers it has moved so far, and the bindings and
//! merges it records on the apply's transaction. No specification governs
//! these rules: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party bodies an \
              applied identity change edits and commits"
)]

mod pseudonym;

use std::collections::{BTreeMap, BTreeSet};

use openehr_rm::prelude::DvIdentifier;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use super::super::body::{self, SubjectRef, named};
use super::super::demographics::Demographics;
use super::super::plan;
use super::super::receive::Origin;
use super::super::{ChangeKind, FeedEvent, Identifier, Refusal};
use super::{ApplyError, Claimed};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{AllocatedVoId, VoId};
use crate::service::FerroEhrService;
use crate::service::demographic::held::Held;
use crate::service::demographic::types::PartyKind;
use crate::service::demographic::validate::Container;
use crate::versioning::Kind;
use crate::versioning::body::decoded;
use crate::versioning::change::{Change, WriteEnvelope};
use crate::versioning::lifecycle::state;

/// What an apply starts a `PERSON` from.
#[derive(Debug)]
enum Base {
    /// Its stored head: the tree the next version follows, the lifecycle state
    /// and the body.
    Stored(crate::versioning::object_version_id::TreeId, String, Value),
    /// Nothing: the apply makes it.
    New(AllocatedVoId),
}

/// A patient `PERSON` an apply edits or makes.
#[derive(Debug)]
struct Person {
    template: String,
    base: Base,
    body: Value,
    removes: bool,
}

/// One apply's view of the store: the bodies it edits and the identifiers it
/// has moved so far.
pub(super) struct Work<'a> {
    service: &'a FerroEhrService,
    message: &'a Claimed,
    path: String,
    persons: BTreeMap<Uuid, Person>,
    removed: BTreeSet<(Uuid, String, String)>,
    added: BTreeSet<(Uuid, String, String)>,
    released_types: BTreeMap<String, String>,
    withheld: Vec<Uuid>,
    /// Whether this apply undid a merge.
    undid: bool,
    /// For an identity this apply unmerged that had no `PERSON` when it was
    /// merged: the identities its pseudonyms may stand with.
    freed: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Work<'a> {
    /// The view of an apply of `message` on `service`, the patient
    /// identifiers at `path`.
    pub(super) fn new(service: &'a FerroEhrService, message: &'a Claimed, path: String) -> Self {
        Self {
            service,
            message,
            path,
            persons: BTreeMap::new(),
            removed: BTreeSet::new(),
            added: BTreeSet::new(),
            released_types: BTreeMap::new(),
            withheld: Vec::new(),
            undid: false,
            freed: BTreeMap::new(),
        }
    }
}

impl Work<'_> {
    /// The announcement of `pix` in this message, other than a merge.
    fn announcement(&self, pix: &str) -> Option<&FeedEvent> {
        self.message
            .events
            .iter()
            .find(|event| event.id == pix && event.kind != ChangeKind::Merge)
    }

    /// Loads `person` for editing; `None` when it is deleted or gone.
    async fn person(&mut self, person: Uuid) -> Result<Option<&mut Person>, ApplyError> {
        if !self.persons.contains_key(&person) {
            let service = self.service;
            let Some(current) = service
                .party_current(PartyKind::Person, VoId(person))
                .await?
            else {
                return Ok(None);
            };
            if current.deleted {
                return Ok(None);
            }
            let read = service
                .read_party(PartyKind::Person, VoId(person), None, None)
                .await?;
            let mut conn = acquire(&service.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            let lifecycle: String =
                sqlx::query_scalar("SELECT lifecycle_state FROM vo_head WHERE vo_id = $1")
                    .bind(person)
                    .fetch_one(&mut *conn)
                    .await?;
            let template = read
                .body
                .pointer("/archetype_details/template_id/value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            self.persons.insert(
                person,
                Person {
                    template,
                    base: Base::Stored(current.tree, lifecycle, read.body.clone()),
                    body: read.body,
                    removes: false,
                },
            );
        }
        Ok(self.persons.get_mut(&person))
    }

    /// Applies one change of the message.
    pub(super) async fn event(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
    ) -> Result<(), ApplyError> {
        if event.id.is_empty() {
            return Err(ApplyError::Refused(Refusal::Ambiguous));
        }
        match event.kind {
            ChangeKind::Merge => self.merge(tx, event).await,
            ChangeKind::Unanswered => Err(ApplyError::Refused(Refusal::Unanswered)),
            ChangeKind::Create | ChangeKind::Update | ChangeKind::Delete => {
                let known = plan::identity(tx, &event.id).await?;
                if let Some(survivor) = known.as_ref().and_then(|k| k.merged_into.clone()) {
                    match (event.active, event.replaced_by.as_deref()) {
                        (Some(false), Some(named)) if named == survivor => return Ok(()),
                        (Some(true), None) => self.unmerge(tx, &event.id).await?,
                        _ => return Err(ApplyError::Refused(Refusal::MergedStateMissing)),
                    }
                }
                self.announce(tx, event).await
            }
        }
    }

    /// Records the identity `pix` bound to `person`, merged into `merged_into`.
    async fn bind(
        tx: &mut PgConnection,
        pix: &str,
        person: Option<Uuid>,
        merged_into: Option<&str>,
    ) -> Result<(), ApplyError> {
        sqlx::query(
            "INSERT INTO pmir_identity (pix_id, person_id, merged_into) VALUES ($1, $2, $3) \
             ON CONFLICT (pix_id) DO UPDATE SET \
               person_id = COALESCE(EXCLUDED.person_id, pmir_identity.person_id), \
               merged_into = EXCLUDED.merged_into, updated_at = now()",
        )
        .bind(pix)
        .bind(person)
        .bind(merged_into)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// Moves the record subjects `subjects` from the `PERSON` `from` onto
    /// `to`, which declares each of `needed` afterwards.
    ///
    /// The move is of the bodies this apply holds; a refusal commits none of
    /// them, so no `PERSON` gives up a subject another does not take.
    ///
    /// # Errors
    /// [`Refusal::NoHolder`] when `to` is deleted or does not declare one of
    /// them after the move; a failure of the reads.
    async fn rehome(
        &mut self,
        from: Uuid,
        to: Uuid,
        subjects: &[SubjectRef],
        needed: &[SubjectRef],
    ) -> Result<(), ApplyError> {
        if subjects.is_empty() {
            return Ok(());
        }
        let moved = self
            .person(from)
            .await?
            .map_or_default(|person| body::take_record_subjects(&mut person.body, subjects));
        let homed = self.person(to).await?.is_some_and(|person| {
            body::put_record_subjects(&mut person.body, moved);
            body::declares(&person.body, needed)
        });
        if homed {
            Ok(())
        } else {
            Err(ApplyError::Refused(Refusal::NoHolder))
        }
    }

    /// Keeps `subjects`, which moved from the `PERSON` `from` onto `to`,
    /// withheld there for every other message that split them off `from`.
    async fn withhold(
        &mut self,
        tx: &mut PgConnection,
        (from, to): (Uuid, Uuid),
        subjects: &[SubjectRef],
    ) -> Result<(), ApplyError> {
        if subjects.is_empty() {
            return Ok(());
        }
        let (namespaces, ids): (Vec<&str>, Vec<&str>) = subjects
            .iter()
            .map(|(namespace, id)| (namespace.as_str(), id.as_str()))
            .unzip();
        let carried = sqlx::query(
            "INSERT INTO pmir_suppression (message_id, holder_id, kind, namespace, value) \
             SELECT s.message_id, $2, s.kind, s.namespace, s.value FROM pmir_suppression s \
             WHERE s.holder_id = $1 AND s.kind = 'subject' AND s.message_id <> $5 \
               AND EXISTS (SELECT 1 FROM unnest($3::text[], $4::text[]) AS m(namespace, value) \
                 WHERE m.namespace = s.namespace AND lower(m.value) = lower(s.value)) \
             ON CONFLICT DO NOTHING",
        )
        .bind(from)
        .bind(to)
        .bind(&namespaces)
        .bind(&ids)
        .bind(&self.message.message_id)
        .execute(&mut *tx)
        .await?;
        if carried.rows_affected() > 0 {
            self.withheld.push(to);
        }
        Ok(())
    }

    /// The `PERSON`s this apply withheld a record subject of.
    pub(super) fn withheld(&mut self) -> Vec<Uuid> {
        std::mem::take(&mut self.withheld)
    }

    /// Whether this apply undid a merge.
    pub(super) const fn undid(&self) -> bool {
        self.undid
    }

    /// A merge of `event.id` into the identity its `replaced-by` link names:
    /// the merged `PERSON`'s record subjects move onto the survivor's, but for
    /// one the survivor declares itself, which both keep. An identity merged
    /// into another one leaves that one first.
    async fn merge(&mut self, tx: &mut PgConnection, event: &FeedEvent) -> Result<(), ApplyError> {
        let Some(survivor) = event
            .replaced_by
            .clone()
            .filter(|s| !s.is_empty() && *s != event.id)
        else {
            return Err(ApplyError::Refused(Refusal::Survivor));
        };
        let known = plan::identity(tx, &event.id).await?;
        if known.as_ref().and_then(|k| k.merged_into.as_deref()) == Some(survivor.as_str()) {
            return Ok(());
        }
        let survivor_known = plan::identity(tx, &survivor).await?;
        if survivor_known
            .as_ref()
            .is_some_and(|k| k.merged_into.is_some())
        {
            return Err(ApplyError::Refused(Refusal::Survivor));
        }
        if known.as_ref().is_some_and(|k| k.merged_into.is_some()) {
            self.unmerge(tx, &event.id).await?;
        }
        let identified = plan::resolve(tx, known.as_ref(), &event.identifiers, None).await?;
        let survivor_identifiers = self
            .announcement(&survivor)
            .map_or_default(|announced| announced.identifiers.clone());
        let survivor_person = plan::resolve(
            tx,
            survivor_known.as_ref(),
            &survivor_identifiers,
            identified,
        )
        .await?;
        let survivor_person = match survivor_person {
            Some(person) => Some(person),
            None => {
                self.survivor(tx, &survivor, (&event.id, identified))
                    .await?
            }
        };
        // NOTE: PMIR 1.6.0 §2:3.93.4.1.2.4, the deprecated Patient may carry none of its former
        // identifiers; the survivor's announcement does, on a PERSON other than the survivor's.
        let merged = match (identified, survivor_person) {
            (None, Some(survivor)) => {
                plan::resolve(tx, None, &survivor_identifiers, Some(survivor)).await?
            }
            (identified, _) => identified,
        };
        let mut subjects: Vec<SubjectRef> = Vec::new();
        if let (Some(from), Some(to)) = (merged, survivor_person)
            && from != to
        {
            let own = self
                .person(to)
                .await?
                .map_or_default(|person| body::record_subjects(&person.body));
            subjects = self
                .person(from)
                .await?
                .map_or_default(|person| body::record_subjects(&person.body));
            subjects.retain(|subject| !named(&own, subject));
            self.rehome(from, to, &subjects, &subjects).await?;
            self.withhold(tx, (from, to), &subjects).await?;
        }
        let own = self.own_subjects(survivor_person, &subjects).await?;
        Self::bind(tx, &survivor, survivor_person, None).await?;
        Self::bind(tx, &event.id, merged, Some(&survivor)).await?;
        sqlx::query(
            "INSERT INTO pmir_merge (id, message_id, merged_pix, survivor_pix, merged_person, \
             survivor_person, subjects, survivor_subjects, stood_from) \
             SELECT $1, $2, $3, $4, $5, $6, $7, $8, \
               CASE WHEN g.origin = $9 THEN COALESCE((SELECT f.behind_from FROM pmir_feed f), \
                                                     g.received_at) ELSE g.received_at END \
             FROM pmir_message g WHERE g.message_id = $2",
        )
        .bind(Uuid::now_v7())
        .bind(&self.message.message_id)
        .bind(&event.id)
        .bind(&survivor)
        .bind(merged)
        .bind(survivor_person)
        .bind(sqlx::types::Json(&subjects))
        .bind(own.map(sqlx::types::Json))
        // NOTE: our own design (#8332), a merge read back stood since some moment after the last
        // check that found the feed whole; the Registry does not say when.
        .bind(Origin::ReadBack.code())
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// The record subjects `survivor` declares of its own, without `moved`, which a
    /// merge brought; `None` without a `PERSON`.
    async fn own_subjects(
        &mut self,
        survivor: Option<Uuid>,
        moved: &[SubjectRef],
    ) -> Result<Option<Vec<SubjectRef>>, ApplyError> {
        let Some(survivor) = survivor else {
            return Ok(None);
        };
        Ok(self.person(survivor).await?.map(|person| {
            let mut own = body::record_subjects(&person.body);
            own.retain(|subject| !named(moved, subject));
            own
        }))
    }

    /// The unmerge of `pix`: the record subjects its standing merge moved go
    /// back to its `PERSON` from wherever later merges took them, and it stands
    /// unmerged. A subject that merges into `pix` brought stays with it.
    ///
    /// # Errors
    /// [`Refusal::MergedStateMissing`] when no merge of it stands, and
    /// [`Refusal::NoHolder`] as [`Self::rehome`] gives it, but for a subject a
    /// reverted merge brought and no `PERSON` on the way holds any more.
    async fn unmerge(&mut self, tx: &mut PgConnection, pix: &str) -> Result<(), ApplyError> {
        let Some(merge) = plan::standing_merge(tx, pix).await? else {
            return Err(ApplyError::Refused(Refusal::MergedStateMissing));
        };
        if merge.merged_person.is_none() {
            let line = Self::line(tx, &merge.survivor_pix).await?;
            self.freed.insert(pix.to_owned(), line);
        }
        if let Some(to) = merge.merged_person {
            let trail = plan::trail(tx, &merge).await?;
            let brought = plan::moved_into(tx, pix).await?;
            for (from, subjects) in trail.homes {
                let needed: Vec<SubjectRef> = subjects
                    .iter()
                    .filter(|s| named(&brought.standing, s) || !named(&brought.reverted, s))
                    .cloned()
                    .collect();
                self.rehome(from, to, &subjects, &needed).await?;
                let theirs: Vec<SubjectRef> = subjects
                    .into_iter()
                    .filter(|subject| named(&brought.standing, subject))
                    .collect();
                self.withhold(tx, (from, to), &theirs).await?;
            }
            for onward in trail.onward {
                let left: Vec<SubjectRef> = onward
                    .subjects
                    .into_iter()
                    .filter(|subject| !named(&merge.subjects, subject))
                    .collect();
                sqlx::query("UPDATE pmir_merge SET subjects = $2 WHERE id = $1")
                    .bind(onward.id)
                    .bind(sqlx::types::Json(left))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        sqlx::query("UPDATE pmir_merge SET reverted_by = $2 WHERE id = $1")
            .bind(merge.id)
            .bind(&self.message.message_id)
            .execute(&mut *tx)
            .await?;
        self.undid = true;
        sqlx::query(
            "UPDATE pmir_identity SET merged_into = NULL, updated_at = now() WHERE pix_id = $1",
        )
        .bind(pix)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// An update, a create or a delete of `event.id`: its `PERSON` carries the
    /// identifiers the Registry announces and no other.
    async fn announce(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
    ) -> Result<(), ApplyError> {
        let known = plan::identity(tx, &event.id).await?;
        let pseudonyms: &[Identifier] = match event.kind {
            ChangeKind::Delete => &[],
            _ => &event.pseudonyms,
        };
        self.admit(pseudonyms)?;
        let holder = if pseudonyms.is_empty() {
            plan::resolve(tx, known.as_ref(), &event.identifiers, None).await?
        } else {
            Some(self.holder(tx, event, known.as_ref(), None).await?)
        };
        let Some(holder) = holder else {
            Self::bind(tx, &event.id, None, None).await?;
            return Ok(());
        };
        for pseudonym in pseudonyms {
            self.declare(tx, holder, &event.id, pseudonym).await?;
        }
        let announced: &[Identifier] = match event.kind {
            ChangeKind::Delete => &[],
            _ => &event.identifiers,
        };
        for row in plan::unannounced(tx, holder, announced).await? {
            self.remove(holder, &row.issuer, &row.value, &row.identifier_type)
                .await?;
        }
        for identifier in announced {
            self.gain(tx, holder, identifier).await?;
        }
        if let Some(stated) = &event.demographics {
            self.fill(holder, stated).await?;
        }
        if event.kind == ChangeKind::Delete {
            sqlx::query(
                "UPDATE pmir_identity SET person_id = NULL, updated_at = now() WHERE pix_id = $1",
            )
            .bind(&event.id)
            .execute(&mut *tx)
            .await?;
        } else {
            Self::bind(tx, &event.id, Some(holder), None).await?;
        }
        Ok(())
    }

    /// Writes what `stated` says of who the patient is into `holder`, where it
    /// holds nothing.
    async fn fill(&mut self, holder: Uuid, stated: &Demographics) -> Result<(), ApplyError> {
        let service = self.service;
        let Some(person) = self.person(holder).await? else {
            return Ok(());
        };
        let values = service
            .unheld(&person.template, &person.body, stated)
            .await?;
        if !values.is_empty() {
            person.body = service
                .mapped_party_body(Some(&person.body), &person.template, &values)
                .await?;
        }
        Ok(())
    }

    /// Removes the identifier `issuer` `value` (as stored) from `holder`.
    async fn remove(
        &mut self,
        holder: Uuid,
        issuer: &str,
        value: &str,
        identifier_type: &str,
    ) -> Result<(), ApplyError> {
        if !self
            .removed
            .insert((holder, issuer.to_owned(), value.to_owned()))
        {
            return Ok(());
        }
        self.released_types
            .insert(issuer.to_owned(), identifier_type.to_owned());
        let path = self.path.clone();
        if let Some(person) = self.person(holder).await? {
            person.removes |= body::remove_identifier(&mut person.body, &path, issuer, value);
        }
        Ok(())
    }

    /// Makes `holder` carry `identifier`: moved from the one `PERSON` whose
    /// identity gave it up, or written when no `PERSON` carries it.
    ///
    /// # Errors
    /// [`Refusal::NoHolder`] when `holder` is deleted, [`Refusal::Contested`]
    /// and [`Refusal::UnknownDomainType`] as they say; a failure of the reads.
    async fn gain(
        &mut self,
        tx: &mut PgConnection,
        holder: Uuid,
        identifier: &Identifier,
    ) -> Result<(), ApplyError> {
        let key = (holder, identifier.system.clone(), identifier.value.clone());
        if self.added.contains(&key) {
            return Ok(());
        }
        let rows: Vec<_> = plan::carried(tx, identifier)
            .await?
            .into_iter()
            .filter(|row| {
                !self
                    .removed
                    .contains(&(row.holder, row.issuer.clone(), row.value.clone()))
            })
            .collect();
        if rows.iter().any(|row| row.holder == holder) {
            return Ok(());
        }
        if self.person(holder).await?.is_none() {
            return Err(ApplyError::Refused(Refusal::NoHolder));
        }
        let identifier_type = match rows.as_slice() {
            [] => match (
                self.service.pmir_domains.get(&identifier.system),
                self.released_types.get(&identifier.system),
            ) {
                (Some(named), _) => Some(named.clone()),
                (None, Some(released)) => Some(released.clone()),
                (None, None) => plan::domain_type(tx, &identifier.system).await?,
            },
            [row] => {
                if !self.gives_up(tx, row.holder, identifier).await? {
                    return Err(ApplyError::Refused(Refusal::Contested));
                }
                let (from, issuer, value, kind) = (
                    row.holder,
                    row.issuer.clone(),
                    row.value.clone(),
                    row.identifier_type.clone(),
                );
                self.remove(from, &issuer, &value, &kind).await?;
                Some(kind)
            }
            _ => return Err(ApplyError::Refused(Refusal::Contested)),
        };
        let Some(identifier_type) = identifier_type else {
            tracing::error!(
                issuer = %identifier.system,
                "an ITI-93 message links an identifier of a domain with no DV_IDENTIFIER type: \
                 name the domain in [[pix.identifier_domain]] and retry the message"
            );
            return Err(ApplyError::Refused(Refusal::UnknownDomainType));
        };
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

    /// Whether the identity `from`'s `PERSON` is bound to gives up
    /// `identifier` in this message: it is merged, merged here, deleted, or
    /// announced without it.
    async fn gives_up(
        &self,
        tx: &mut PgConnection,
        from: Uuid,
        identifier: &Identifier,
    ) -> Result<bool, ApplyError> {
        let Some(pix) = plan::identity_of(tx, from).await? else {
            return Ok(false);
        };
        if plan::identity(tx, &pix)
            .await?
            .is_some_and(|identity| identity.merged_into.is_some())
        {
            return Ok(true);
        }
        Ok(self.message.events.iter().any(|event| {
            event.id == pix
                && (matches!(event.kind, ChangeKind::Merge | ChangeKind::Delete)
                    || !event.identifiers.contains(identifier))
        }))
    }

    /// The versions the apply commits, the `PERSON`s that give something up
    /// first, each checked on what the message changes.
    pub(super) async fn changes(self) -> Result<Vec<Change>, ApplyError> {
        let mut edited: Vec<(Uuid, Person)> = self
            .persons
            .into_iter()
            .filter(|(_, person)| match &person.base {
                Base::Stored(_, _, original) => person.body != *original,
                Base::New(_) => true,
            })
            .collect();
        edited.sort_by_key(|(id, person)| (!person.removes, *id));
        let mut changes = Vec::with_capacity(edited.len());
        for (id, person) in edited {
            let lifecycle = match &person.base {
                Base::Stored(_, lifecycle, _) => lifecycle.clone(),
                Base::New(_) => {
                    self.service
                        .first_state(&person.body, &person.template)
                        .await?
                }
            };
            let incomplete = matches!(lifecycle.as_str(), state::INCOMPLETE);
            let body = decoded(Kind::Person, person.body, incomplete)?;
            let envelope = WriteEnvelope {
                lifecycle_state: Some(lifecycle),
                ..WriteEnvelope::default()
            };
            changes.push(match person.base {
                Base::Stored(tree, lifecycle, original) => {
                    let held = Held::new(&original, &lifecycle);
                    self.service
                        .demographic_change_check(Kind::Person, (VoId(id), &body), held, incomplete)
                        .await?;
                    Change::modify(VoId(id), Kind::Person, body, Some(tree), None, envelope)
                }
                Base::New(allocated) => {
                    let container = Container::New(VoId(id));
                    self.service
                        .demographic_body_check(Kind::Person, &body, incomplete, Some(container))
                        .await?;
                    Change::create_allocated(allocated, Kind::Person, body, envelope)
                }
            });
        }
        Ok(changes)
    }
}
