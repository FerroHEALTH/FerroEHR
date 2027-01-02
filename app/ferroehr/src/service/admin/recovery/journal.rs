// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The withdrawals a restored store owes to its journal, done again.
//!
//! The journal holds what the record of [`super`] lacks: what a person asked
//! for, a number without a gap, and proof that it is of this store. So every
//! act but a change of the access policy is done here: what an object gives access to
//! now is held against its newest line, what differs is written, and the store is read
//! again to know that it is in force. A plan changes nothing;
//! applying it notes each act as owed in the store first, and an act is owed
//! until it is done or a person closed it, so a replay that was cut off goes
//! on where it stopped. No specification governs a restore: our own design
//! (#8361).

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::compared::{holds_as, in_force, restricts_as, same_part, status_as};
use super::erased::held;
use super::moved::BACK;
use super::{Reason, Standing};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::party_binding::protect::rekey::restoring;
use crate::service::FerroEhrService;
use crate::service::content::Content;
use crate::service::demographic::precondition::Precondition;
use crate::service::demographic::types::PartyKind;
use crate::service::operator::Act;
use crate::service::version_update::WriteRequest;
use crate::storage::access_delay::AccessDelayRow;
use crate::storage::marks;
use crate::storage::version_repo::meta;
use crate::storage::version_repo::read::VersionAt;
use crate::system_log::event::{EventActionCode, ObjectClass};
use crate::versioning::Kind;
use crate::versioning::committer::CommitterIdentity;
use crate::withdrawals::access::{EhrAccess, POLICY, PartyAccess, State};
use crate::withdrawals::restore::{Owed, Pending, keeps, stop};
use crate::withdrawals::store::{CopyError, Store};

/// The operation that does an act of the journal again.
pub(super) const REPLAY: &str = "admin_journal_replay";
/// The operation that closes an act of the journal.
const CLOSE: &str = "admin_journal_close";
/// The operation that accepts what the journal cannot say.
const ACCEPT: &str = "admin_journal_accept_gap";
/// Said of an act that was done and does not show.
pub(super) const NOT_IN_FORCE: &str =
    "what the line of the journal says was written and is not in force";
/// Said of a line that lacks what its kind needs.
const UNSAID: &str = "the line of the journal does not say what has to be in force";

/// One act of the journal and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalLine {
    /// The name of the act, the same in every run.
    pub id: Uuid,
    /// What the line says of the object.
    pub act: &'static str,
    /// When the line was written.
    pub at: String,
    /// The EHR, the document or the party, or the digest that stands for a patient of the
    /// identity feed; absent for the access policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<Uuid>,
    /// How it stands.
    pub standing: Standing,
    /// The documents in an erased EHR that are another person's, or may be: each goes to
    /// the record it moved on to, and where one cannot, the EHR is held (#8711). The list
    /// is empty where one may be there and nothing names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documents_of_others: Option<Vec<Uuid>>,
    /// The documents that were moved out of the EHR after the backup and stand in it again
    /// (#8908).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub documents_back: Vec<Uuid>,
    /// What a person has to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_do: Option<&'static str>,
}

/// What one store owes to its journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorePlan {
    /// The store.
    pub store: &'static str,
    /// The newest line the store knows.
    pub ends_at_line: u64,
    /// The newest line of the journal.
    pub journal_ends_at_line: u64,
    /// When the act of that line was done. Of anything later the journal says
    /// nothing, as when it came back from a copy of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_until: Option<String>,
    /// The last commit the store holds from before [`Self::silent_until`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silent_from: Option<String>,
    /// Nobody can say from the journal what was withdrawn before this instant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silent_until: Option<String>,
    /// The keeping of the journal was ended in this store and nothing notes what was done
    /// in it since, so each act but an erasure that differs is left to a person.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_notes_kept: bool,
    /// The newest act on each object, oldest first.
    pub acts: Vec<JournalLine>,
}

/// One store of [`JournalPlan::counted`].
#[derive(Debug, Serialize)]
pub struct StoreCount<'a> {
    /// The store.
    pub store: &'static str,
    /// The newest line the store knows.
    pub ends_at_line: u64,
    /// The newest line of the journal.
    pub journal_ends_at_line: u64,
    /// When the act of that line was done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_until: Option<&'a str>,
    /// [`StorePlan::silent_from`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silent_from: Option<&'a str>,
    /// [`StorePlan::silent_until`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silent_until: Option<&'a str>,
    /// [`StorePlan::no_notes_kept`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_notes_kept: bool,
    /// How many acts of each kind stand how.
    pub acts: BTreeMap<&'a str, BTreeMap<Standing, u64>>,
}

/// What a replay of the journals would do, or what it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalPlan {
    /// Each store.
    pub stores: Vec<StorePlan>,
}

impl JournalPlan {
    /// The digest that names this plan.
    ///
    /// # Errors
    /// `exception`: the plan does not serialise, which its plain shape does not
    /// cause.
    pub fn digest(&self) -> Result<String, ServiceError> {
        let text = serde_json::to_string(self)
            .map_err(|error| ServiceError::internal("writing the plan", error))?;
        Ok(crate::digest::sha256_hex(&text))
    }

    /// The plan without an id: how many acts of each kind stand how, in each store,
    /// for a place more people read than the operator.
    #[must_use]
    pub fn counted(&self) -> Vec<StoreCount<'_>> {
        self.stores
            .iter()
            .map(|plan| {
                let mut acts: BTreeMap<&str, BTreeMap<Standing, u64>> = BTreeMap::new();
                for line in &plan.acts {
                    let count = acts
                        .entry(line.act)
                        .or_default()
                        .entry(line.standing)
                        .or_default();
                    *count = count.saturating_add(1);
                }
                StoreCount {
                    store: plan.store,
                    ends_at_line: plan.ends_at_line,
                    journal_ends_at_line: plan.journal_ends_at_line,
                    journal_until: plan.journal_until.as_deref(),
                    silent_from: plan.silent_from.as_deref(),
                    silent_until: plan.silent_until.as_deref(),
                    no_notes_kept: plan.no_notes_kept,
                    acts,
                }
            })
            .collect()
    }

    /// How many acts are not in force.
    #[must_use]
    pub fn left(&self) -> usize {
        self.stores
            .iter()
            .flat_map(|store| &store.acts)
            .filter(|line| {
                matches!(
                    line.standing,
                    Standing::ToDo | Standing::Failed | Standing::ByHand
                )
            })
            .count()
    }

    /// Whether a journal begins after its store ends.
    #[must_use]
    pub fn has_gap(&self) -> bool {
        self.stores.iter().any(|store| store.silent_until.is_some())
    }
}

/// The service failure `store` and its journal answer with.
pub(super) fn failed(store: &Store) -> impl FnOnce(CopyError) -> ServiceError {
    move |error| match error {
        CopyError::Store(error) => error.into(),
        CopyError::Apart(standing) => ServiceError::conflict(store.told(standing)),
        error @ (CopyError::Journal(_) | CopyError::Full(_)) => {
            ServiceError::conflict(error.to_string())
        }
        error @ CopyError::Cut(_) => ServiceError::internal("reading the journal", error),
    }
}

/// `body` as the content of a write.
fn content<T>(body: Value) -> Content<T>
where
    T: serde::de::DeserializeOwned,
{
    // NOTE: RM common master06 §Version Lifecycle: a draft may lack mandatory values, and the
    // write judges the state it is committed in.
    match openehr_its::json::from_canonical_value(&body) {
        Ok(read) => Content::Read(read),
        Err(_lacks) => Content::Lacking(body),
    }
}

impl FerroEhrService {
    /// What a replay of the journals of `stores` would do. Nothing is changed.
    ///
    /// # Errors
    /// `conflict` (`409`): a journal is damaged, ends before its store, or is of
    /// another store or key; and a failure of a store.
    pub async fn journal_plan(&self, stores: &[Store]) -> Result<JournalPlan, ServiceError> {
        Ok(self.journal_pending(stores).await?.0)
    }

    async fn journal_pending(
        &self,
        stores: &[Store],
    ) -> Result<(JournalPlan, Vec<Pending>), ServiceError> {
        let mut plan = JournalPlan { stores: Vec::new() };
        let mut all = Vec::new();
        for store in stores {
            let pending = store.pending().await.map_err(failed(store))?;
            let mut acts = Vec::with_capacity(pending.acts.len());
            for act in &pending.acts {
                let back = self.came_back(act).await?;
                let standing = match self.journal_standing(store, act).await? {
                    Standing::AlreadyDone if !back.is_empty() => Standing::ToDo,
                    standing => standing,
                };
                let others = self.documents_of_others(store, act, standing).await?;
                acts.push(JournalLine {
                    id: act.id,
                    act: act.sealed.state.name(),
                    at: act.at.to_string(),
                    object_id: Some(act.sealed.object).filter(|id| *id != POLICY),
                    standing,
                    to_do: held(standing, others.as_ref()).or((!back.is_empty()).then_some(BACK)),
                    documents_of_others: others,
                    documents_back: back,
                });
            }
            let silent_from = match pending.silent_until {
                None => None,
                Some(until) => meta::newest_commit_before(store.pool(), until).await?,
            };
            plan.stores.push(StorePlan {
                store: store.name(),
                ends_at_line: pending.store,
                journal_ends_at_line: pending.journal,
                journal_until: pending.until.map(|at| at.to_string()),
                silent_from: silent_from.map(|at| at.to_string()),
                silent_until: pending.silent_until.map(|at| at.to_string()),
                no_notes_kept: pending.unnoted,
                acts,
            });
            all.push(pending);
        }
        Ok((plan, all))
    }

    /// Does what the plan of `stores` named by `digest` says, as `operator`,
    /// and returns how each act stands. One that fails stays owed and holds up
    /// no other. `accept_gap` says that a person knows from when to when the
    /// journal is silent.
    ///
    /// # Errors
    /// Those of [`Self::journal_plan`]; `conflict` (`409`) when the plan is
    /// another one by now; `bad_request` (`400`) for a gap nobody accepted.
    /// Nothing is done then.
    pub async fn apply_journal(
        &self,
        operator: &CommitterIdentity,
        stores: &[Store],
        digest: &str,
        accept_gap: bool,
    ) -> Result<JournalPlan, ServiceError> {
        let (mut plan, all) = self.journal_pending(stores).await?;
        if plan.digest()? != digest {
            return Err(ServiceError::conflict(
                "the plan is not the one this digest names, so nothing is done: read the plan \
                 again",
            ));
        }
        if plan.has_gap() && !accept_gap {
            return Err(ServiceError::precondition(
                "the journal begins after this backup ends: read `silent_from` and `silent_until` \
                 of the plan, look elsewhere for what was withdrawn between them, and accept the \
                 gap with --accept-gap",
            ));
        }
        for part in &plan.stores {
            if let Some(until) = &part.silent_until {
                self.accepted_gap(operator, part.store, until).await?;
            }
        }
        for (store, pending) in stores.iter().zip(&all) {
            store.take_over(pending).await.map_err(failed(store))?;
        }
        for ((store, pending), part) in stores.iter().zip(&all).zip(&mut plan.stores) {
            for (act, line) in pending.acts.iter().zip(&mut part.acts) {
                line.standing = self.journal_act(operator, store, act).await;
            }
            // An identifier that went from one party to another is free once the other was
            // done, so what failed is tried again for as long as that helps.
            let mut left = usize::MAX;
            loop {
                let failed: Vec<_> = pending
                    .acts
                    .iter()
                    .zip(&mut part.acts)
                    .filter(|(_, line)| line.standing == Standing::Failed)
                    .collect();
                if failed.is_empty() || failed.len() >= left {
                    break;
                }
                left = failed.len();
                for (act, line) in failed {
                    line.standing = self.journal_act(operator, store, act).await;
                }
            }
            for line in &mut part.acts {
                line.to_do = held(line.standing, line.documents_of_others.as_ref())
                    .or((!line.documents_back.is_empty()).then_some(BACK));
            }
            // The acts done here are lines of the journal too.
            store.copy().await.map_err(failed(store))?;
        }
        if all.iter().any(|pending| !pending.acts.is_empty())
            && self.pmir_standing().await?.is_some()
        {
            // A merge that was undone after the backup stands again, and no line says so.
            let recorded = Act {
                operation: REPLAY,
                action: EventActionCode::Update,
                object: ObjectClass::ApplicationActivity,
                object_id: Some("pix-read-back".to_owned()),
            };
            self.operate(operator.clone(), recorded, self.pmir_read_back())
                .await?;
        }
        let mut lines = plan.stores.iter().flat_map(|part| &part.acts);
        if lines.any(|line| !line.documents_back.is_empty()) {
            // No replica serves the store yet, so whoever opens the record first is told.
            Box::pin(self.settle_records_in_doubt()).await?;
        }
        Ok(plan)
    }

    /// Does `act` again when it is owed, and returns how it stands then.
    async fn journal_act(
        &self,
        operator: &CommitterIdentity,
        store: &Store,
        act: &Owed,
    ) -> Standing {
        let done = async {
            let noted = self.note_what_came_back(operator, act).await?;
            let mut standing = self.journal_standing(store, act).await?;
            if standing == Standing::ToDo {
                let recorded = Act {
                    operation: REPLAY,
                    action: EventActionCode::Update,
                    object: ObjectClass::ApplicationActivity,
                    object_id: Some(act.id.to_string()),
                };
                let work = Box::pin(self.do_journal_act(store, act));
                standing = self.operate(operator.clone(), recorded, work).await?;
                if standing == Standing::ByHand {
                    store.hold(act.id).await.map_err(failed(store))?;
                }
            } else if noted && standing == Standing::AlreadyDone {
                standing = Standing::Done;
            }
            let erased = act.sealed.state.is_erased() || act.sealed.state == State::DocumentErased;
            if erased && standing != Standing::ByHand {
                self.register_erased(operator, store, act).await?;
            }
            if standing != Standing::ByHand {
                self.settle(store, (act.id, act.sealed.object)).await?;
            }
            Ok::<_, ServiceError>(standing)
        };
        match done.await {
            Ok(standing) => standing,
            Err(error) => {
                let cause: &(dyn std::error::Error + 'static) = &error;
                tracing::error!(error = cause, act = %act.id, "an act was not done again");
                Standing::Failed
            }
        }
    }

    /// Closes the owed acts `ids` for `reason`, as `operator`. The audit trail
    /// keeps who closed what and why. Returns how many were closed.
    ///
    /// # Errors
    /// `bad_request` (`400`): an id names no act that is owed; none is closed.
    pub async fn close_journal_acts(
        &self,
        operator: &CommitterIdentity,
        stores: &[Store],
        ids: &[Uuid],
        reason: Reason,
    ) -> Result<usize, ServiceError> {
        let mut owing = BTreeMap::new();
        for store in stores {
            for (id, object) in store.owing().await.map_err(failed(store))? {
                owing.insert(id, (store, object));
            }
        }
        let mut named = Vec::with_capacity(ids.len());
        for (index, id) in ids.iter().enumerate() {
            let (store, object) = *owing.get(id).ok_or_else(|| {
                ServiceError::precondition(format!(
                    "id {} of the list names no act this database owes: nothing is closed. Apply \
                     the plan first",
                    index.saturating_add(1)
                ))
            })?;
            named.push((store, *id, object));
        }
        for (store, id, object) in &named {
            let closed = format!("{id}:{}", reason.as_str());
            self.note(operator, CLOSE, closed).await?;
            if reason != Reason::ByHandNext {
                store.let_go(*id).await.map_err(failed(store))?;
            }
            self.settle(store, (*id, *object)).await?;
        }
        Ok(named.len())
    }

    /// Begins the journal of `store` in its empty directory, as `operator`, who
    /// accepts that nothing says what was withdrawn from `silent_from` until now.
    /// That is recorded before anything is done. Returns how many lines it begins
    /// with.
    ///
    /// # Errors
    /// `conflict` (`409`): the store stands even or was restored, or the
    /// directory holds a journal.
    pub async fn begin_journal_anew(
        &self,
        operator: &CommitterIdentity,
        store: &Store,
    ) -> Result<u64, ServiceError> {
        let standing = store.standing().await.map_err(failed(store))?;
        let from = Store::silent_from(standing).map_err(failed(store))?;
        let from = from.map_or_else(|| "unknown".to_owned(), |from| from.to_string());
        let gap = format!("{from}/{}", jiff::Timestamp::now());
        self.accepted_gap(operator, store.name(), &gap).await?;
        store.begin_anew().await.map_err(failed(store))
    }

    /// Ends the keeping of a journal, as `operator`, who accepts that from now on nothing
    /// says what was withdrawn and nobody can tell a restored database. That is recorded
    /// before anything is done. Returns whether one was kept.
    ///
    /// # Errors
    /// `conflict` (`409`): a store still owes what a replay has to put in force; and a
    /// failure of a store.
    pub async fn end_journal(&self, operator: &CommitterIdentity) -> Result<bool, ServiceError> {
        let mut kept = Vec::new();
        for (name, pool) in [("clinical", &self.pool), ("party", &self.demographic_pool)] {
            match keeps(pool).await? {
                None => {}
                Some(0) => kept.push((name, pool)),
                Some(_) => {
                    return Err(ServiceError::conflict(
                        "a replay after a restore is not at its end: put [recovery] back, and run \
                         `ferroehr recovery replay --journal --operator NAME`",
                    ));
                }
            }
        }
        for (name, pool) in &kept {
            let gap = format!("{}/", jiff::Timestamp::now());
            self.accepted_gap(operator, name, &gap).await?;
            stop(pool, *name == "clinical").await?;
        }
        Ok(!kept.is_empty())
    }

    async fn accepted_gap(
        &self,
        operator: &CommitterIdentity,
        store: &str,
        gap: &str,
    ) -> Result<(), ServiceError> {
        self.note(operator, ACCEPT, format!("{store}:{gap}")).await
    }

    /// How `store` stands to `act`: what its object gives access to now, held against
    /// the line. No instant is compared, so no clock decides.
    async fn journal_standing(&self, store: &Store, act: &Owed) -> Result<Standing, ServiceError> {
        let now = store.now(act.sealed.object).await.map_err(failed(store))?;
        let line = self.held_part(&act.sealed.state).await?;
        Ok(match (&line, &now) {
            (State::Policy, _) => Standing::ByHand,
            // Nothing brings the content of a document back, so whatever was noted since.
            (State::DocumentErased, now) => {
                let document = self.document_standing(VoId(act.sealed.object)).await?;
                let an_ehr = matches!(now, State::Ehr(_)) && document == Standing::NotInStore;
                if an_ehr {
                    Standing::OtherKind
                } else {
                    document
                }
            }
            // The store has a document under the id, and the line is of an EHR (#8829).
            (_, State::DocumentErased) => Standing::OtherKind,
            (_, State::Erased | State::EhrErased { .. }) => Standing::NotInStore,
            _ if in_force(&line, &now) => Standing::AlreadyDone,
            _ if act.changed => Standing::ByHand,
            // It was brought back after the backup. Nobody has an access too many, and what
            // it held besides is in no line of the journal.
            (State::Party(line), State::Party(now))
                if line.created == now.created && now.content.is_none() =>
            {
                Standing::ByHand
            }
            _ => Standing::ToDo,
        })
    }

    /// `line` without the restrictions of and the holds on objects the store does not
    /// hold, since a document that was written after the backup did not come back, and
    /// without a hold that ran out.
    async fn held_part(&self, line: &State) -> Result<State, ServiceError> {
        let mut line = line.clone();
        if let State::Ehr(ehr) = &mut line {
            let restrictions = std::mem::take(&mut ehr.restrictions);
            for one in restrictions {
                if match one.object {
                    None => true,
                    Some(object) => self.is_held(object).await?,
                } {
                    ehr.restrictions.push(one);
                }
            }
            let holds = std::mem::take(&mut ehr.holds);
            for one in holds {
                if one.withheld_until > jiff::Timestamp::now() && self.is_held(one.object).await? {
                    ehr.holds.push(one);
                }
            }
        }
        Ok(line)
    }

    /// Whether the clinical store holds the versioned object `object`.
    async fn is_held(&self, object: Uuid) -> Result<bool, ServiceError> {
        let kind = meta::vo_owner_kind(&self.pool, VoId(object)).await?;
        Ok(kind.is_some())
    }

    /// Puts what the line of `act` says in force, and reads the store again to know that
    /// it is; [`Standing::ByHand`] for an erased EHR that is held for another person.
    async fn do_journal_act(&self, store: &Store, act: &Owed) -> Result<Standing, ServiceError> {
        let object = act.sealed.object;
        let line = self.held_part(&act.sealed.state).await?;
        let now = store.now(object).await.map_err(failed(store))?;
        match (&line, &now) {
            (State::Ehr(line), State::Ehr(now)) if line.created == now.created => {
                self.put_ehr_access(EhrId(object), line, now).await?;
            }
            (State::Party(line), State::Party(now)) if line.created == now.created => {
                self.put_party_access(VoId(object), line).await?;
            }
            (State::DocumentErased, _) => {
                self.erase_document_again(VoId(object)).await?;
                return Ok(Standing::Done);
            }
            // The record the backup holds was erased, also where another one was made under
            // its id since.
            (State::EhrErased { moved_on }, State::Ehr(_)) => {
                return self.erase_ehr_again(EhrId(object), Some(moved_on)).await;
            }
            (_, State::Ehr(_)) => return self.erase_ehr_again(EhrId(object), None).await,
            (_, State::Party(_)) => {
                self.physical_party_delete(VoId(object)).await?;
                return Ok(Standing::Done);
            }
            _ => return Err(ServiceError::exception(UNSAID)),
        }
        let now = store.now(object).await.map_err(failed(store))?;
        if in_force(&line, &now) {
            Ok(Standing::Done)
        } else {
            Err(ServiceError::exception(NOT_IN_FORCE))
        }
    }

    /// Writes what differs between `line` and `now`, what the EHR `ehr` gives access to.
    async fn put_ehr_access(
        &self,
        ehr: EhrId,
        line: &EhrAccess,
        now: &EhrAccess,
    ) -> Result<(), ServiceError> {
        for one in &line.restrictions {
            if !now.restrictions.iter().any(|held| restricts_as(one, held)) {
                let row = marks::RestrictionRow {
                    id: one.id,
                    ehr_id: ehr,
                    vo_id: one.object.map(VoId),
                    ground: one.ground.clone(),
                    requested_at: one.requested_at,
                    lifted_at: one.lifted_at,
                    note: None,
                };
                self.put_restriction(row).await?;
            }
        }
        // An EHR under a restriction takes no new `EHR_STATUS` or `EHR_ACCESS`. The register
        // has the restriction by now, so only its marks go while they are written: nobody is
        // served, and `settle` computes the marks again before the act is owed no more.
        marks::set_marks_aside(&mut *acquire(&self.pool).await?, ehr).await?;
        let written = self.put_ehr_marks(ehr, line, now).await;
        marks::refresh_restriction_marks(&mut *acquire(&self.pool).await?, ehr).await?;
        written
    }

    /// Notes that `store` owes the act `id` on `object` no more, once each restriction the
    /// register has in force is marked again: a crash may have come while one was not.
    async fn settle(&self, store: &Store, (id, object): (Uuid, Uuid)) -> Result<(), ServiceError> {
        if store.clinical() {
            let mut conn = acquire(&self.pool).await?;
            marks::refresh_restriction_marks(&mut conn, EhrId(object)).await?;
        }
        store.settle(id).await.map_err(failed(store))?;
        Ok(())
    }

    /// Puts what `line` says of `ehr` beside its restrictions in force.
    async fn put_ehr_marks(
        &self,
        ehr: EhrId,
        line: &EhrAccess,
        now: &EhrAccess,
    ) -> Result<(), ServiceError> {
        for one in &line.holds {
            if !now.holds.iter().any(|held| holds_as(one, held)) {
                let row = AccessDelayRow {
                    id: one.id,
                    ehr_id: ehr,
                    vo_id: VoId(one.object),
                    basis: "professional".to_owned(),
                    withheld_at: one.withheld_at,
                    withheld_until: one.withheld_until,
                    released_at: one.released_at,
                    note: None,
                };
                self.put_person_hold(&row).await?;
            }
        }
        if (line.objects, &line.overridden) != (now.objects, &now.overridden) {
            self.set_research_objection(ehr, line.objects, line.overridden.as_deref())
                .await?;
        }
        if !status_as(line, now) {
            let flags = (line.is_queryable, line.is_modifiable);
            self.put_ehr_status(ehr, flags, line.subject.as_deref())
                .await?;
        }
        if !same_part(line.settings.as_deref(), now.settings.as_deref()) {
            let settings = line.settings.as_deref().map(stored).transpose()?;
            self.put_ehr_access_settings(ehr, settings.unwrap_or(Value::Null))
                .await?;
        }
        Ok(())
    }

    /// Writes the restored `EHR_STATUS` of `ehr` again with the flags and the
    /// subject the journal holds; what else it says stays as the backup has it.
    async fn put_ehr_status(
        &self,
        ehr: EhrId,
        (is_queryable, is_modifiable): (bool, bool),
        subject: Option<&str>,
    ) -> Result<(), ServiceError> {
        let held = meta::current_version_meta_by_kind(&self.pool, ehr, "EHR_STATUS")
            .await?
            .ok_or_else(|| ServiceError::exception(UNSAID))?;
        let at = VersionAt::Current(held.vo_id);
        let read = crate::versioning::read::read(&self.pool, self.spec_profile, at)
            .await?
            .ok_or_else(|| ServiceError::exception(UNSAID))?;
        let mut status = read.canonical;
        let flags = status
            .as_object_mut()
            .ok_or_else(|| ServiceError::exception(UNSAID))?;
        flags.insert("is_queryable".to_owned(), Value::Bool(is_queryable));
        flags.insert("is_modifiable".to_owned(), Value::Bool(is_modifiable));
        if let Some(subject) = subject {
            flags.insert("subject".to_owned(), stored(subject)?);
        }
        self.replace_ehr_status_content(ehr, WriteRequest::new(content(status)))
            .await?;
        Ok(())
    }

    /// Deletes `party`, or writes a version of it that gives access to what `line` says
    /// and holds everything else as the backup has it.
    async fn put_party_access(&self, party: VoId, line: &PartyAccess) -> Result<(), ServiceError> {
        let class = meta::current_demographic_meta(&self.demographic_pool, party)
            .await?
            .ok_or_else(|| ServiceError::exception(UNSAID))?
            .kind;
        let party_kind = match class.as_str() {
            "AGENT" => Some(PartyKind::Agent),
            "GROUP" => Some(PartyKind::Group),
            "ORGANISATION" => Some(PartyKind::Organisation),
            "PERSON" => Some(PartyKind::Person),
            "ROLE" => Some(PartyKind::Role),
            _ => None,
        };
        let whatever_is_held = Precondition::parse(None, None)?;
        let Some(kept) = &line.content else {
            let nothing = WriteRequest::new(());
            match party_kind {
                Some(kind) => {
                    self.party_delete(kind, party, whatever_is_held, nothing)
                        .await?
                }
                None => {
                    self.party_relationship_delete(party, whatever_is_held, nothing)
                        .await?
                }
            };
            return Ok(());
        };
        let kind = Kind::from_type(&class).ok_or_else(|| ServiceError::exception(UNSAID))?;
        let mut body = crate::versioning::read::read(
            &self.demographic_pool,
            self.spec_profile,
            VersionAt::Current(party),
        )
        .await?
        .ok_or_else(|| ServiceError::exception(UNSAID))?
        .canonical;
        kept.lay_over(kind, &mut body, &self.binding)?;
        let state = Some(line.lifecycle_state.clone());
        if let Some(kind) = party_kind {
            let mut request = WriteRequest::new(content(body));
            request.lifecycle_state = state;
            let writing = self.party_update_content(kind, party, whatever_is_held, request);
            restoring(party.0, writing).await?;
        } else {
            let mut request = WriteRequest::new(content(body));
            request.lifecycle_state = state;
            let writing = self.party_relationship_update_content(party, whatever_is_held, request);
            restoring(party.0, writing).await?;
        }
        Ok(())
    }
}

/// A stored canonical text of the journal, read.
fn stored(text: &str) -> Result<Value, ServiceError> {
    serde_json::from_str(text)
        .map_err(|error| ServiceError::internal("reading a line of the journal", error))
}
