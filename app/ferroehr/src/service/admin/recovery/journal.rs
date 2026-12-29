// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The withdrawals a restored store owes to its journal, done again.
//!
//! The journal holds what the record of [`super`] lacks: what a person asked
//! for, a number without a gap, and proof that it is of this store. So every
//! act but a change of the access policy is done here. A plan changes nothing;
//! applying it notes each act as owed in the store first, and an act is owed
//! until it is done or a person closed it, so a replay that was cut off goes
//! on where it stopped. No specification governs a restore: our own design
//! (#8361).

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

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
use crate::storage::version_repo::meta;
use crate::storage::version_repo::read::VersionAt;
use crate::storage::{erasure, marks};
use crate::system_log::event::{EventActionCode, ObjectClass};
use crate::versioning::committer::CommitterIdentity;
use crate::versioning::lifecycle::state;
use crate::withdrawals::journal::State;
use crate::withdrawals::restore::{Owed, Pending};
use crate::withdrawals::store::{CopyError, Store, left_out};

/// The operation that does an act of the journal again.
const REPLAY: &str = "admin_journal_replay";
/// The operation that closes an act of the journal.
const CLOSE: &str = "admin_journal_close";
/// The operation that accepts what the journal cannot say.
const ACCEPT: &str = "admin_journal_accept_gap";
/// Said of a line that lacks what its kind needs.
const UNSAID: &str = "the line of the journal does not say what has to be in force";

/// One act of the journal and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JournalLine {
    /// The name of the act, the same in every run.
    pub id: Uuid,
    /// The kind of the act.
    pub act: String,
    /// When it was done.
    pub at: String,
    /// The EHR it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ehr_id: Option<Uuid>,
    /// The restriction, the document or the party it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<Uuid>,
    /// How it stands.
    pub standing: Standing,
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
                        .entry(&line.act)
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
fn failed(store: &Store) -> impl FnOnce(CopyError) -> ServiceError {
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
                acts.push(JournalLine {
                    id: act.id,
                    act: act.sealed.kind.clone(),
                    at: act.at.to_string(),
                    ehr_id: act.sealed.ehr_id,
                    object_id: act.sealed.object_id,
                    standing: self.journal_standing(store, act).await?,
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
            // The acts done here are lines of the journal too.
            store.copy().await.map_err(failed(store))?;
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
            let mut standing = self.journal_standing(store, act).await?;
            if standing == Standing::ToDo {
                let recorded = Act {
                    operation: REPLAY,
                    action: EventActionCode::Update,
                    object: ObjectClass::ApplicationActivity,
                    object_id: Some(act.id.to_string()),
                };
                let work = Box::pin(self.do_journal_act(act));
                self.operate(operator.clone(), recorded, work).await?;
                standing = Standing::Done;
            }
            if standing != Standing::ByHand {
                store.settle(act.id, None).await.map_err(failed(store))?;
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
        let mut named = Vec::with_capacity(ids.len());
        for (index, id) in ids.iter().enumerate() {
            let mut owing = None;
            for store in stores {
                if store.owes(*id).await.map_err(failed(store))? {
                    owing = Some(store);
                }
            }
            let store = owing.ok_or_else(|| {
                ServiceError::precondition(format!(
                    "id {} of the list names no act this database owes: nothing is closed. Apply \
                     the plan first",
                    index.saturating_add(1)
                ))
            })?;
            named.push((store, *id));
        }
        for (store, id) in &named {
            let object = format!("{id}:{}", reason.as_str());
            self.note(operator, CLOSE, object).await?;
            store
                .settle(*id, Some(reason.as_str()))
                .await
                .map_err(failed(store))?;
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

    async fn accepted_gap(
        &self,
        operator: &CommitterIdentity,
        store: &str,
        gap: &str,
    ) -> Result<(), ServiceError> {
        self.note(operator, ACCEPT, format!("{store}:{gap}")).await
    }

    /// How `store` stands to `act`. What was asked for since goes before it.
    async fn journal_standing(&self, store: &Store, act: &Owed) -> Result<Standing, ServiceError> {
        let sealed = &act.sealed;
        if let Some(ehr) = sealed.ehr_id.map(EhrId) {
            let mut conn = acquire(&self.pool).await?;
            let created = erasure::ehr_created(&mut conn, ehr).await?;
            drop(conn);
            return Ok(match (created, sealed.kind.as_str()) {
                (None, _) => Standing::NotInStore,
                (Some(created), "ehr_erased") if created < act.at => Standing::ToDo,
                (Some(created), _) if created >= act.at => Standing::AlreadyDone,
                (Some(_), "access_settings") => {
                    let held =
                        meta::current_version_meta_by_kind(&self.pool, ehr, "EHR_ACCESS").await?;
                    match held {
                        None => Standing::NotInStore,
                        Some(held) if held.time_committed >= act.at => Standing::AlreadyDone,
                        Some(_) => Standing::ToDo,
                    }
                }
                _ if store.superseded(act).await.map_err(failed(store))? => Standing::AlreadyDone,
                _ => Standing::ToDo,
            });
        }
        let Some(party) = sealed.object_id.map(VoId) else {
            // A change of the access policy: which version was in force is for the
            // controller to say.
            return Ok(Standing::ByHand);
        };
        let Some(held) = meta::current_demographic_meta(&self.demographic_pool, party).await?
        else {
            return Ok(Standing::NotInStore);
        };
        if sealed.kind == "party_erased" {
            let created = meta::time_created(&self.demographic_pool, party).await?;
            return Ok(if created.is_some_and(|created| created < act.at) {
                Standing::ToDo
            } else {
                Standing::AlreadyDone
            });
        }
        let deleted = held.lifecycle_state == state::DELETED;
        Ok(match sealed.kind.as_str() {
            _ if held.time_committed >= act.at => Standing::AlreadyDone,
            "party_deleted" if deleted => Standing::AlreadyDone,
            // It was brought back after the backup. Nobody has an access too many, and
            // its names are in no line of the journal.
            _ if deleted => Standing::ByHand,
            _ => Standing::ToDo,
        })
    }

    async fn do_journal_act(&self, act: &Owed) -> Result<(), ServiceError> {
        let sealed = &act.sealed;
        let object = sealed.object_id.map(VoId);
        match (sealed.ehr_id.map(EhrId), &sealed.state) {
            (Some(ehr), None) if sealed.kind == "ehr_erased" => self.admin_ehr_delete(ehr).await,
            (
                Some(ehr),
                Some(State::Restriction {
                    object,
                    ground,
                    requested_at,
                    lifted_at,
                }),
            ) => {
                let row = marks::RestrictionRow {
                    id: sealed
                        .object_id
                        .ok_or_else(|| ServiceError::exception(UNSAID))?,
                    ehr_id: ehr,
                    vo_id: object.map(VoId),
                    ground: ground.clone(),
                    requested_at: *requested_at,
                    lifted_at: *lifted_at,
                    note: None,
                };
                self.put_restriction(row).await
            }
            (
                Some(ehr),
                Some(State::ResearchObjection {
                    objected_at,
                    ground,
                }),
            ) => {
                self.set_research_objection(ehr, objected_at.is_some(), ground.as_deref())
                    .await
            }
            (
                Some(ehr),
                Some(State::EhrStatus {
                    is_queryable,
                    is_modifiable,
                    subject,
                }),
            ) => {
                let flags = (*is_queryable, *is_modifiable);
                self.put_ehr_status(ehr, flags, subject.as_deref()).await
            }
            (Some(ehr), Some(State::Version { content, .. })) => {
                let settings = match content {
                    None => Value::Null,
                    Some(text) => stored(text)?
                        .get("settings")
                        .cloned()
                        .unwrap_or(Value::Null),
                };
                self.put_ehr_access_settings(ehr, settings).await
            }
            (None, state) => {
                let party = object.ok_or_else(|| ServiceError::exception(UNSAID))?;
                self.do_party_act(party, &sealed.kind, state.as_ref()).await
            }
            _ => Err(ServiceError::exception(UNSAID)),
        }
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

    /// Erases, deletes or writes `party` as the act of `kind` left it. Its names and
    /// contacts are not in the journal, so those of the backup stay.
    async fn do_party_act(
        &self,
        party: VoId,
        kind: &str,
        left: Option<&State>,
    ) -> Result<(), ServiceError> {
        if kind == "party_erased" {
            return self.physical_party_delete(party).await;
        }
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
        if kind == "party_deleted" {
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
        }
        let Some(State::Version {
            lifecycle_state,
            content: kept,
            ..
        }) = left
        else {
            return Err(ServiceError::exception(UNSAID));
        };
        let mut body = stored(
            kept.as_deref()
                .ok_or_else(|| ServiceError::exception(UNSAID))?,
        )?;
        let held = crate::versioning::read::read(
            &self.demographic_pool,
            self.spec_profile,
            VersionAt::Current(party),
        )
        .await?
        .ok_or_else(|| ServiceError::exception(UNSAID))?
        .canonical;
        if let Some(attributes) = body.as_object_mut() {
            for name in left_out(&class) {
                if let Some(value) = held.get(*name) {
                    attributes.insert((*name).to_owned(), value.clone());
                }
            }
        }
        if let Some(kind) = party_kind {
            let mut request = WriteRequest::new(content(body));
            request.lifecycle_state = Some(lifecycle_state.clone());
            let writing = self.party_update_content(kind, party, whatever_is_held, request);
            restoring(party.0, writing).await?;
        } else {
            let mut request = WriteRequest::new(content(body));
            request.lifecycle_state = Some(lifecycle_state.clone());
            self.party_relationship_update_content(party, whatever_is_held, request)
                .await?;
        }
        Ok(())
    }
}

/// A stored canonical text of the journal, read.
fn stored(text: &str) -> Result<Value, ServiceError> {
    serde_json::from_str(text)
        .map_err(|error| ServiceError::internal("reading a line of the journal", error))
}
