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

mod apart;
mod number;
mod pseudonym;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use super::super::body::{self, SubjectRef, named};
use super::super::demographics::Demographics;
use super::super::left_out;
use super::super::number::Claim;
use super::super::owner::{self, Announced};
use super::super::plan::{self, Row};
use super::super::question::{self, Placed};
use super::super::receive::Origin;
use super::super::waiting::{self, Wait};
use super::super::{ChangeKind, FeedEvent, Identifier, LeftOut, Refusal};
use super::{ApplyError, Claimed};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{AllocatedVoId, VoId};
use crate::party_binding::policy_mark;
use crate::party_binding::protect::fed::Fed;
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
    removed: BTreeSet<(Uuid, Row)>,
    added: BTreeSet<(Uuid, String, String)>,
    released_types: BTreeMap<String, String>,
    withheld: Vec<Uuid>,
    /// The pseudonyms whose patient the Registry changed, of the patients of the message.
    held: Vec<Placed>,
    /// Whether this apply undid a merge.
    undid: bool,
    /// For an identity this apply unmerged that had no `PERSON` when it was
    /// merged: the identities its pseudonyms may stand with.
    freed: BTreeMap<String, BTreeSet<String>>,
    /// The numbers of another patient the message states for one of its own.
    claims: BTreeSet<Claim>,
    /// The `PERSON`s of nobody the Registry named that carry a number of the message.
    nobodys: BTreeSet<Uuid>,
    /// What the message says that the feed may not write.
    left_out: BTreeSet<LeftOut>,
    /// The protected `PERSON`s that keep a pseudonym the Registry says is another's.
    astray: BTreeSet<Uuid>,
    /// What an administrator approved, in a message that is an approval.
    approved: Option<Wait>,
    /// Whether what was approved is no longer what the administrator was shown.
    outdated: bool,
    /// The pseudonyms the patient announced here waits for.
    waits: Vec<SubjectRef>,
    /// What the commit may write on a protected `PERSON` beside numbers.
    fed: Fed,
    /// The numbers this apply took off a `PERSON`, each with the patient who had it once the
    /// merges of the message are made.
    given_up: BTreeSet<(String, String, String)>,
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
            held: Vec::new(),
            undid: false,
            freed: BTreeMap::new(),
            claims: BTreeSet::new(),
            nobodys: BTreeSet::new(),
            left_out: BTreeSet::new(),
            astray: BTreeSet::new(),
            approved: None,
            outdated: false,
            waits: Vec::new(),
            fed: Fed::default(),
            given_up: BTreeSet::new(),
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
    async fn event(&mut self, tx: &mut PgConnection, event: &FeedEvent) -> Result<(), ApplyError> {
        if event.id.is_empty() {
            return Err(ApplyError::Refused(Refusal::Ambiguous));
        }
        match event.kind {
            ChangeKind::Merge => self.merge(tx, event).await,
            ChangeKind::Unanswered | ChangeKind::Approved => {
                Err(ApplyError::Refused(Refusal::Unanswered))
            }
            ChangeKind::Create | ChangeKind::Update | ChangeKind::Delete => {
                let known = plan::identity(tx, &event.id).await?;
                if let Some(survivor) = known.as_ref().and_then(|k| k.merged_into.clone()) {
                    match (event.active, event.replaced_by.as_deref()) {
                        (Some(false), Some(named)) if named == survivor => return Ok(()),
                        (Some(true), None) => self.unmerge(tx, &event.id).await?,
                        _ => return Err(ApplyError::Refused(Refusal::MergedStateMissing)),
                    }
                }
                if waiting::is_restated(tx, event).await? {
                    return Ok(());
                }
                if waiting::survivor_of(tx, &event.id).await?.is_some() {
                    return Err(ApplyError::Refused(Refusal::MergedStateMissing));
                }
                self.announce(tx, event).await
            }
        }
    }

    /// Records the identity `pix` bound to `person`, merged into `merged_into`. One the
    /// feed did not know, whose `PERSON` was erased before a restore, takes the mark of
    /// the register (#8696).
    async fn bind(
        tx: &mut PgConnection,
        pix: &str,
        person: Option<Uuid>,
        merged_into: Option<&str>,
    ) -> Result<(), ApplyError> {
        sqlx::query(
            "INSERT INTO pmir_identity \
               (pix_id, person_id, merged_into, erased_at, numbers_to_ask_since) \
             VALUES ($1, $2, $3, CASE WHEN $2 IS NULL THEN (SELECT d.deleted_at \
               FROM party_deletion d WHERE d.vo_id = pmir_identity_digest($1)) END, \
               CASE WHEN $2 IS NOT NULL THEN now() END) \
             ON CONFLICT (pix_id) DO UPDATE SET \
               person_id = COALESCE(EXCLUDED.person_id, pmir_identity.person_id), \
               merged_into = EXCLUDED.merged_into, updated_at = now(), \
               numbers_to_ask_since = CASE \
                 WHEN EXCLUDED.person_id IS DISTINCT FROM pmir_identity.person_id \
                 THEN COALESCE(CASE WHEN NOT pmir_identity.numbers_to_ask_behind \
                                 THEN pmir_identity.numbers_to_ask_since END, \
                            EXCLUDED.numbers_to_ask_since, pmir_identity.numbers_to_ask_since) \
                 ELSE pmir_identity.numbers_to_ask_since END, \
               numbers_to_ask_behind = pmir_identity.numbers_to_ask_behind \
                 AND EXCLUDED.person_id IS NOT DISTINCT FROM pmir_identity.person_id, \
               erased_at = CASE WHEN EXCLUDED.person_id IS NULL THEN pmir_identity.erased_at END",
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

    /// What this apply left out for the feed may not write it.
    pub(super) fn left_out(&self) -> Vec<&'static str> {
        let astray = (!self.astray.is_empty()).then_some(LeftOut::Pseudonym);
        let kinds = self.left_out.iter().copied().chain(astray);
        kinds.map(LeftOut::code).collect()
    }

    /// Whether `person` is a policy party, which only an administrator writes: what the
    /// message says of it is left out, and what it splits there stays split.
    async fn is_policy_party(
        &mut self,
        tx: &mut PgConnection,
        person: Uuid,
    ) -> Result<bool, ApplyError> {
        let marked = policy_mark::marked(tx, VoId(person)).await?;
        if marked {
            self.left_out.insert(LeftOut::PolicyParty);
            self.nobodys.insert(person);
        }
        Ok(marked)
    }

    /// What the commit of this apply may write on a protected `PERSON` beside numbers.
    pub(super) fn fed(&mut self) -> Fed {
        std::mem::take(&mut self.fed)
    }

    /// Lets the commit move `subjects` between `persons`.
    fn may_move(&mut self, persons: [Uuid; 2], subjects: &[SubjectRef]) {
        for person in persons {
            let own = self.fed.subjects.entry(person).or_default();
            own.extend_from_slice(subjects);
        }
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
        let mut survivor_known = plan::identity(tx, &survivor).await?;
        if survivor_known
            .as_ref()
            .is_some_and(|k| k.merged_into.is_some())
        {
            // NOTE: our own design (#8867), a merge that waits stays as it is when its survivor
            // is merged on and the Registry states it once more.
            if waiting::is_restated(tx, event).await? {
                return match known.and_then(|known| known.person) {
                    Some(waits) => self.come_back(tx, (waits, event)).await,
                    None => Ok(()),
                };
            }
            return Err(ApplyError::Refused(Refusal::Survivor));
        }
        if known.as_ref().is_some_and(|k| k.merged_into.is_some()) {
            self.unmerge(tx, &event.id).await?;
            survivor_known = plan::identity(tx, &survivor).await?;
        }
        let Claimed {
            events, holders, ..
        } = self.message;
        let merging = Announced::by(event, events, holders);
        let identified = owner::resolve(tx, merging, known.as_ref(), None).await?;
        let announced = self.announcement(&survivor).cloned();
        let surviving = Announced {
            pix: &survivor,
            identifiers: announced
                .as_ref()
                .map_or_default(|event| event.identifiers.as_slice()),
            pseudonyms: announced
                .as_ref()
                .map_or_default(|event| event.pseudonyms.as_slice()),
            events,
            holders,
        };
        let survivor_person =
            owner::resolve(tx, surviving, survivor_known.as_ref(), identified).await?;
        let survivor_person = match survivor_person {
            Some(person) => Some(person),
            None => {
                self.survivor(tx, &survivor, (&event.id, identified))
                    .await?
            }
        };
        // NOTE: PMIR 1.6.0 §2:3.93.4.1.2.4 says nothing of the identifiers of either Patient, so one
        // without its former ones is known by the survivor's, on a PERSON other than theirs.
        let merged = match (identified, survivor_person) {
            (None, Some(person)) => {
                let merged = Announced {
                    pix: &event.id,
                    ..surviving
                };
                owner::resolve(tx, merged, None, Some(person)).await?
            }
            (identified, _) => identified,
        };
        let mut subjects: Vec<SubjectRef> = Vec::new();
        if let (Some(from), Some(to)) = (merged, survivor_person)
            && from != to
        {
            let pair = [(event.id.as_str(), from), (survivor.as_str(), to)];
            if self.merge_waits(tx, pair).await? {
                return self.come_back(tx, (from, event)).await;
            }
            let Some(moved) = self.bring(tx, from, to).await? else {
                waiting::end_merge(tx, &event.id).await?;
                return Ok(());
            };
            subjects = moved;
        }
        waiting::end_merge(tx, &event.id).await?;
        let own = self.own_subjects(survivor_person, &subjects).await?;
        Self::bind(tx, &survivor, survivor_person, None).await?;
        Self::bind(tx, &event.id, merged, Some(&survivor)).await?;
        let pair = [
            (event.id.as_str(), merged),
            (survivor.as_str(), survivor_person),
        ];
        self.keep_made(tx, pair, (&subjects, own)).await
    }

    /// Records the merge of the first of `pair` into the second, each with their `PERSON`: the
    /// record subjects it moved, and those the survivor declared of its own.
    async fn keep_made(
        &self,
        tx: &mut PgConnection,
        [(merged_pix, merged), (survivor_pix, survivor)]: [(&str, Option<Uuid>); 2],
        (moved, own): (&[SubjectRef], Option<Vec<SubjectRef>>),
    ) -> Result<(), ApplyError> {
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
        .bind(merged_pix)
        .bind(survivor_pix)
        .bind(merged)
        .bind(survivor)
        .bind(sqlx::types::Json(moved))
        .bind(own.map(sqlx::types::Json))
        // NOTE: our own design (#8332), a merge read back stood since some moment after the last
        // check that found the feed whole; the Registry does not say when.
        .bind(Origin::ReadBack.code())
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// Whether the patient `own` waits to be merged into `pix`, also when the one they wait
    /// for is merged on into `pix`, by now or in this message, or waits for them.
    async fn waits_into(
        &self,
        tx: &mut PgConnection,
        own: &str,
        pix: &str,
    ) -> Result<bool, ApplyError> {
        let mut seen = BTreeSet::new();
        let mut next = waiting::survivor_of(tx, own).await?;
        while let Some(one) = next {
            if one == pix {
                return Ok(true);
            }
            let here = owner::line(&self.message.events, &one).next();
            next = match here {
                Some(survivor) => Some(survivor.to_owned()),
                None => match plan::identity(tx, &one).await?.and_then(|k| k.merged_into) {
                    Some(survivor) => Some(survivor),
                    None => waiting::survivor_of(tx, &one).await?,
                },
            };
            if !seen.insert(one) {
                break;
            }
        }
        Ok(false)
    }

    /// Whether the merge of the first of `pair` into the second, each with their `PERSON`,
    /// waits for an administrator: one of the two has a sign-in or a representation, and
    /// nobody approved it. Both are bound to their own `PERSON` then, and nothing moves.
    ///
    /// # Errors
    /// [`Refusal::ApprovalOutdated`] when it was approved as it no longer is.
    async fn merge_waits(
        &mut self,
        tx: &mut PgConnection,
        pair: [(&str, Uuid); 2],
    ) -> Result<bool, ApplyError> {
        let [merged, survivor] = pair;
        let persons = [merged.1, survivor.1];
        if self
            .approved
            .as_ref()
            .is_some_and(|wait| wait.is_merge(merged, survivor))
            || !waiting::is_protected(tx, &persons).await?
            || self.is_policy_party(tx, merged.1).await?
            || self.is_policy_party(tx, survivor.1).await?
        {
            return Ok(false);
        }
        if self.outdated {
            return Err(ApplyError::Refused(Refusal::ApprovalOutdated));
        }
        for (pix, person) in pair {
            Self::bind(tx, pix, Some(person), None).await?;
        }
        waiting::keep_merge(tx, &self.message.message_id, merged, survivor).await?;
        tracing::warn!(
            "a merge of the patient identity feed waits for an administrator, since a PERSON of it \
             has a sign-in or a representation: see `ferroehr pmir list`"
        );
        Ok(true)
    }

    /// Moves the record subjects the `PERSON` `from` of a merged patient declares onto `to`,
    /// the survivor's, but for one both declare; `None` when either is a policy party, which
    /// takes no part in a merge of the feed.
    async fn bring(
        &mut self,
        tx: &mut PgConnection,
        from: Uuid,
        to: Uuid,
    ) -> Result<Option<Vec<SubjectRef>>, ApplyError> {
        if self.is_policy_party(tx, from).await? || self.is_policy_party(tx, to).await? {
            return Ok(None);
        }
        let own = self
            .person(to)
            .await?
            .map_or_default(|person| body::record_subjects(&person.body));
        let mut subjects = self
            .person(from)
            .await?
            .map_or_default(|person| body::record_subjects(&person.body));
        subjects.retain(|subject| !named(&own, subject));
        if self
            .approved
            .as_ref()
            .is_some_and(|wait| wait.person_id == from && wait.survivor_person == Some(to))
        {
            self.may_move([from, to], &subjects);
        }
        self.rehome(from, to, &subjects, &subjects).await?;
        self.withhold(tx, (from, to), &subjects).await?;
        Ok(Some(subjects))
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

    /// An update, a create or a delete of `event.id`: its `PERSON` carries the
    /// identifiers the Registry announces and no other.
    async fn announce(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
    ) -> Result<(), ApplyError> {
        self.merges_into(tx, event).await?;
        for (waits, row) in left_out::take_withdrawn(tx, event).await? {
            self.remove(waits, row).await?;
        }
        let known = plan::identity(tx, &event.id).await?;
        let bound = known.as_ref().is_some_and(|known| known.person.is_some());
        let event = &self.settled(event);
        let pseudonyms = event.pseudonyms.as_slice();
        self.admit(pseudonyms)?;
        let holder = if bound || pseudonyms.is_empty() {
            let announced = Announced::by(event, &self.message.events, &self.message.holders);
            owner::resolve(tx, announced, known.as_ref(), None).await?
        } else {
            self.holder(tx, event, None).await?
        };
        let Some(holder) = holder else {
            if event.kind != ChangeKind::Delete {
                self.withdraw(tx, event).await?;
                self.disown(tx, event).await?;
            }
            Self::bind(tx, &event.id, None, None).await?;
            return Ok(());
        };
        if self.is_policy_party(tx, holder).await? {
            return Ok(());
        }
        for pseudonym in pseudonyms {
            self.declare(tx, holder, event, pseudonym).await?;
        }
        let waits = std::mem::take(&mut self.waits);
        // NOTE: our own design (#8867), a Registry may send the pseudonyms in the feed alone, so an
        // answer without one leaves what waits as it is.
        if event.kind == ChangeKind::Delete || !pseudonyms.is_empty() {
            let patient = (event.id.as_str(), holder);
            waiting::keep_pseudonyms(tx, &self.message.message_id, patient, &waits).await?;
        }
        let announced: &[Identifier] = match event.kind {
            ChangeKind::Delete => &[],
            _ => &event.identifiers,
        };
        for row in plan::unannounced(tx, holder, announced).await? {
            self.remove(holder, row).await?;
        }
        for identifier in announced {
            self.gain(tx, (holder, &event.id), identifier).await?;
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
            if !pseudonyms.is_empty() {
                question::keep_announced(tx, &event.id, pseudonyms).await?;
            }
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
            self.fed.filled.insert(holder);
        }
        Ok(())
    }

    /// Removes the identifier `row` names from `holder`.
    async fn remove(&mut self, holder: Uuid, row: Row) -> Result<(), ApplyError> {
        if !self.removed.insert((holder, row.clone())) {
            return Ok(());
        }
        self.released_types
            .insert(row.issuer.clone(), row.identifier_type.clone());
        let path = self.path.clone();
        if let Some(person) = self.person(holder).await? {
            person.removes |= body::remove_identifier(&mut person.body, &path, &row);
        }
        Ok(())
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
            let incomplete = state::may_lack_values(&lifecycle);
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
