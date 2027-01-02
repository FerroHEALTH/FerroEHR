// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The withdrawals between a backup and the loss of a database, done again on
//! the restored store.
//!
//! A restore brings back a record erased on a patient's request, a
//! restriction, an opt-out and an ended grant. GDPR Art. 17(1) obliges the
//! controller "to erase personal data without undue delay", and a restore
//! ends none of these (`docs/law/eu/gdpr/text.html`). The record outside the
//! lost database is the external audit repository ([`record`]). It says what
//! was withdrawn from whom and when, and never what a person asked for, so
//! an act that needs more than an id is left to a person and named.
//!
//! [`FerroEhrService::recovery_plan`] changes nothing. A person reads the plan
//! and gives its digest to [`FerroEhrService::apply_recovery`], which does
//! what that plan says and nothing else. An erasure is planned only on the
//! very object the record names by its id, and only when that object is older
//! than the erasure. No specification governs a restore: our own design (#8361).

mod compared;
mod erased;
pub mod journal;
mod moved;
pub mod record;

use serde::Serialize;

use self::record::{Kind, Withdrawal, Withdrawn};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::demographic::precondition::Precondition;
use crate::service::demographic::types::PartyKind;
use crate::service::operator::Act;
use crate::service::version_update::WriteRequest;
use crate::storage::version_repo::meta;
use crate::storage::{ehr_repo, erasure, marks};
use crate::system_log::event::{EventActionCode, ObjectClass};
use crate::versioning::committer::CommitterIdentity;
use crate::versioning::lifecycle::state;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;

/// The operation that notes an act as done again.
pub(crate) const REPLAY: &str = "admin_recovery_replay";
/// The note of an act that was done again.
pub(crate) const REPLAYED: &str = "replayed";
/// The operation that closes an act.
pub(crate) const CLOSE: &str = "admin_recovery_close";

/// What a plan opens with.
// NOTE: no specification governs this: our own design; an AuditEvent names its server by the
// audit source id alone, and a copy of the configuration has the same one.
const ATTENTION: &str = "These records name their server by [audit] source_id alone. A test copy \
     with the same source_id and the same data writes records that look the same, and an erasure on \
     it would be done here. Apply this plan only when no such copy sends to this repository, or \
     every act in it is one of yours.";

/// What a plan says when nothing shows where the restored stores end.
const END_UNKNOWN: &str = "No restored store says where its backup ends, so nothing shows that the \
     repository was asked from early enough. The operator accepted that.";

/// The range a replay looks at.
#[derive(Debug, Clone, Copy)]
pub struct Range {
    /// The instant from which the repository was asked.
    pub since: jiff::Timestamp,
    /// The moment the old server was lost.
    pub lost_at: jiff::Timestamp,
    /// Whether the operator accepts that no store says where it ends.
    pub end_unknown: bool,
}

/// How one withdrawal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Applying the plan does it.
    ToDo,
    /// This run did it.
    Done,
    /// This run tried and could not; the server's log says why.
    Failed,
    /// The store holds it already.
    AlreadyDone,
    /// The store does not hold what it was about, so nothing came back.
    NotInStore,
    /// The store has an object of another kind under the id of the line, which is left alone.
    OtherKind,
    /// An operator closed it, with a reason.
    Closed,
    /// A person has to do it, or close it.
    ByHand,
}

/// Why an operator closes an act left by hand: a fixed word, as free text could name a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// It was done again in a way the store does not show.
    DoneAgain,
    /// The person asked for something else since.
    ChangedSince,
    /// The change took nobody's access away.
    NothingEnded,
    /// The act was not one of this server.
    NotOurs,
    /// A person does it by hand before anybody is let in.
    ByHandNext,
}

impl Reason {
    /// The word the audit trail keeps.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DoneAgain => "done-again",
            Self::ChangedSince => "changed-since",
            Self::NothingEnded => "nothing-ended",
            Self::NotOurs => "not-ours",
            Self::ByHandNext => "by-hand-next",
        }
    }
}

/// One withdrawal of the record and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// The name of the act, the same in every run.
    pub id: String,
    /// What was withdrawn.
    pub act: Kind,
    /// Whether the act lifted or withdrew a mark.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lifted: bool,
    /// When the lost server recorded it.
    pub recorded: String,
    /// The id of its record in the repository, where it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    /// The EHR it was about, where the record names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ehr_id: Option<String>,
    /// The EHR this store holds for the patient the record names, when the
    /// record names no EHR and this one is older than the act: most likely the
    /// one it was about, which a person has to look at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_ehr_id: Option<String>,
    /// The document, party, relationship or access-log entry it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
    /// How it stands.
    pub standing: Standing,
    /// What a person has to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_do: Option<&'static str>,
}

/// What a replay would do, or what it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// What to know before anything else.
    pub attention: Vec<&'static str>,
    /// Where the backup ends: the earliest of the last commit of the clinical
    /// store, that of the party store and the last record of the audit store,
    /// each before the loss. An empty store is left out.
    pub backup_ends: Option<String>,
    /// The instant from which the repository was asked.
    pub since: String,
    /// The newest record of the lost server. What was withdrawn between it and
    /// the loss is in no list.
    pub heard_until: String,
    /// The moment of the loss, as the operator gives it.
    pub lost_at: String,
    /// The records of other systems, left out.
    pub records_of_other_systems: usize,
    /// The changes of persons, organisations, agents, and of the users and
    /// groups an identity system feeds: counted, since their records do not
    /// say that an access ended.
    pub other_changes: usize,
    /// The withdrawals.
    pub acts: Vec<Line>,
}

impl Plan {
    /// The digest that names this plan: of everything in it.
    ///
    /// # Errors
    /// `exception`: the plan does not serialise, which its plain shape does not
    /// cause.
    pub fn digest(&self) -> Result<String, ServiceError> {
        let text = serde_json::to_string(self)
            .map_err(|error| ServiceError::internal("writing the plan", error))?;
        Ok(crate::digest::sha256_hex(&text))
    }

    /// How many acts are left, for this command or for a person.
    #[must_use]
    pub fn left(&self) -> usize {
        self.acts
            .iter()
            .filter(|line| {
                matches!(
                    line.standing,
                    Standing::ToDo | Standing::Failed | Standing::ByHand
                )
            })
            .count()
    }
}

/// An act the record describes in full.
#[derive(Debug, Clone, Copy)]
enum Again {
    EraseEhr(EhrId),
    EraseParty(VoId),
    DeleteParty(PartyKind, VoId),
    DeleteRelationship(VoId),
    Object(EhrId, bool),
    Lift(EhrId, Option<VoId>),
}

/// How the store stands to one act.
enum Judged {
    Again(Again),
    Stands(Standing),
    ByHand(&'static str),
}

const ALREADY: Judged = Judged::Stands(Standing::AlreadyDone);
const ABSENT: Judged = Judged::Stands(Standing::NotInStore);
/// The record names no id. A patient's own id is not enough: the EHR the
/// patient has now may be a later one than the act was about.
const UNNAMED: Judged = Judged::ByHand(
    "the record does not say which EHR or object it was about: look it up by its time in the audit \
     repository, do the act again where it is needed, and close it",
);

/// Whether the version of the lost server at `trunk`, committed at `committed`,
/// is the one `act` wrote or a later one.
fn holds(act: &Withdrawal, committed: jiff::Timestamp, trunk: i32) -> bool {
    committed >= act.at || act.version.is_some_and(|written| trunk >= written)
}

/// Whether an operator may close `act`, which is left by hand or is one the
/// command would do (`doable`), for `reason`. While an erased record is still
/// here, and for an act from after the loss, the only reason is that the act
/// was another server's; `candidate` says whether the patient still has a
/// record older than the act.
fn closes(act: &Withdrawal, candidate: bool, doable: bool, reason: &str) -> bool {
    let still_here = act.kind == Kind::EhrErased && (candidate || act.target.ehr.is_some());
    reason == Reason::NotOurs.as_str() || !(doable || act.after_the_loss || still_here)
}

/// `judged`, given the `note` an operator left on `act`. What the store shows
/// goes before a note, so a note never says that something was done.
fn noted(act: &Withdrawal, candidate: bool, judged: Judged, note: Option<&str>) -> Judged {
    let Some(note) = note else {
        return judged;
    };
    let doable = match judged {
        Judged::Stands(_) => return judged,
        Judged::Again(Again::Object(_, true)) if note == REPLAYED => {
            return Judged::ByHand(
                "the objection was made again by a replay and is withdrawn since: close the act \
                 when the patient withdrew it",
            );
        }
        Judged::Again(_) => true,
        Judged::ByHand(_) => false,
    };
    if note != REPLAYED && closes(act, candidate, doable, note) {
        Judged::Stands(Standing::Closed)
    } else {
        judged
    }
}

impl FerroEhrService {
    /// What a replay of `withdrawn` would do on this store, for the
    /// `range` it was asked for. Nothing is changed.
    ///
    /// # Errors
    /// - `bad_request` (`400`): a store ends before the range begins, so nobody
    ///   has looked at what was withdrawn between them, or no store says where
    ///   it ends and the operator did not accept that.
    /// - `exception`: a failure of the store.
    pub async fn recovery_plan(
        &self,
        withdrawn: &Withdrawn,
        range: Range,
    ) -> Result<Plan, ServiceError> {
        Ok(self.judged_plan(withdrawn, range).await?.0)
    }

    /// Does what the plan of `withdrawn` named by `digest` says, as `operator`,
    /// and returns how each act stands. An act that fails is told and holds up
    /// no other.
    ///
    /// Each act is recorded as the operation it repeats, and beside it as a
    /// replay that names the act and its first instant.
    ///
    /// # Errors
    /// Those of [`Self::recovery_plan`], and `conflict` (`409`) when the plan
    /// is another one by now: nothing is done.
    pub async fn apply_recovery(
        &self,
        operator: &CommitterIdentity,
        (withdrawn, range): (&Withdrawn, Range),
        digest: &str,
    ) -> Result<Plan, ServiceError> {
        let (mut plan, again) = self.judged_plan(withdrawn, range).await?;
        if plan.digest()? != digest {
            return Err(ServiceError::conflict(
                "the plan is not the one this digest names, so nothing is done: read the plan \
                 again",
            ));
        }
        for (line, again) in plan.acts.iter_mut().zip(again) {
            let Some(again) = again else {
                continue;
            };
            line.standing =
                match Box::pin(self.do_again(operator, again, (line, range.lost_at))).await {
                    Ok(standing) => {
                        line.to_do = (standing == Standing::ByHand).then_some(erased::HELD);
                        standing
                    }
                    Err(error) => {
                        let cause: &(dyn std::error::Error + 'static) = &error;
                        tracing::error!(error = cause, act = %line.id, "an act was not done again");
                        Standing::Failed
                    }
                };
        }
        Ok(plan)
    }

    /// Closes the acts `keys` of the plan of `withdrawn` for `reason`, as
    /// `operator`: acts left by hand, and for [`Reason::NotOurs`] one the
    /// command would do too. The audit trail keeps who closed what and why, and
    /// a later plan reads it there. Returns how many were closed.
    ///
    /// # Errors
    /// - Those of [`Self::recovery_plan`].
    /// - `bad_request` (`400`): a key names no act of the plan that can be
    ///   closed for this reason. None is closed.
    /// - `conflict` (`409`): this server keeps no local audit store.
    /// - `service_overloaded`: a record could not be written.
    pub async fn close_withdrawals(
        &self,
        operator: &CommitterIdentity,
        (withdrawn, range): (&Withdrawn, Range),
        keys: &[String],
        reason: Reason,
    ) -> Result<usize, ServiceError> {
        if self.audit_store.is_none() || !self.audit_enabled() {
            return Err(ServiceError::conflict(
                "the local audit store is off, and a closed act is kept there alone",
            ));
        }
        let (plan, _) = self.judged_plan(withdrawn, range).await?;
        for (index, key) in keys.iter().enumerate() {
            let mut acts = withdrawn.acts.iter().zip(&plan.acts);
            let named = acts.find(|(_, line)| line.id == *key);
            let open = named.is_some_and(|(act, line)| {
                let doable = line.standing == Standing::ToDo;
                (doable || line.standing == Standing::ByHand)
                    && closes(
                        act,
                        line.candidate_ehr_id.is_some(),
                        doable,
                        reason.as_str(),
                    )
            });
            if !open {
                return Err(ServiceError::precondition(format!(
                    "id {} of the list names no act of this plan that can be closed as {}: \
                     nothing is closed",
                    index.saturating_add(1),
                    reason.as_str()
                )));
            }
        }
        for key in keys {
            let object = format!(
                "{key}:{}:{}",
                range.lost_at.as_nanosecond(),
                reason.as_str()
            );
            self.note(operator, CLOSE, object).await?;
        }
        Ok(keys.len())
    }

    /// Records `operation` on `object` as an act of `operator` of its own.
    async fn note(
        &self,
        operator: &CommitterIdentity,
        operation: &'static str,
        object: String,
    ) -> Result<(), ServiceError> {
        let act = Act {
            operation,
            action: EventActionCode::Update,
            object: ObjectClass::ApplicationActivity,
            object_id: Some(object),
        };
        self.operate(operator.clone(), act, async { Ok(()) }).await
    }

    /// Where the restored stores end, given that the server was lost at
    /// `lost_at`: the earliest of their last instants, since each is backed up
    /// on its own. `None` when none of them holds anything.
    async fn backup_ends(
        &self,
        lost_at: jiff::Timestamp,
    ) -> Result<Option<jiff::Timestamp>, ServiceError> {
        let mut ends = vec![
            meta::newest_commit_before(&self.pool, lost_at).await?,
            meta::newest_commit_before(&self.demographic_pool, lost_at).await?,
        ];
        if let Some(store) = &self.audit_store {
            ends.push(store.newest_record_before(lost_at).await?);
        }
        Ok(ends.into_iter().flatten().min())
    }

    async fn judged_plan(
        &self,
        withdrawn: &Withdrawn,
        range: Range,
    ) -> Result<(Plan, Vec<Option<Again>>), ServiceError> {
        let Range { since, lost_at, .. } = range;
        let ends = self.backup_ends(lost_at).await?;
        match ends {
            Some(ends) if since > ends => {
                return Err(ServiceError::precondition(format!(
                    "a restored store ends at {ends} and the repository was asked from {since}: \
                     nobody has looked at what was withdrawn between them. Ask it from {ends}"
                )));
            }
            None if !range.end_unknown => {
                return Err(ServiceError::precondition(
                    "no restored store holds anything from before the loss, so nothing says where \
                     the backup ends and whether the repository was asked from early enough. \
                     Accept that by name, or look whether the backup is in this database",
                ));
            }
            _ => {}
        }
        let notes = match &self.audit_store {
            Some(store) => store.withdrawal_notes(lost_at).await?,
            None => std::collections::BTreeMap::new(),
        };
        let mut acts = Vec::with_capacity(withdrawn.acts.len());
        let mut again = Vec::with_capacity(withdrawn.acts.len());
        for act in &withdrawn.acts {
            let note = notes.get(&act.key).map(String::as_str);
            let candidate = self.candidate(act).await?;
            let judged = self.judge(act, lost_at).await?;
            let judged = noted(act, candidate.is_some(), judged, note);
            let (standing, to_do, next) = match judged {
                Judged::Again(next) => (Standing::ToDo, None, Some(next)),
                Judged::Stands(standing) => (standing, None, None),
                Judged::ByHand(what) => (Standing::ByHand, Some(what), None),
            };
            let object = act.target.object.map(|id| id.to_string());
            acts.push(Line {
                id: act.key.clone(),
                act: act.kind,
                lifted: act.lifted,
                recorded: act.at.to_string(),
                record: act.record.clone(),
                ehr_id: act.target.ehr.map(|id| id.to_string()),
                candidate_ehr_id: candidate.map(|id| id.to_string()),
                object_id: object.or_else(|| act.target.entry.clone()),
                standing,
                to_do,
            });
            again.push(next);
        }
        let unknown = ends.is_none().then_some(END_UNKNOWN);
        let plan = Plan {
            attention: [ATTENTION].into_iter().chain(unknown).collect(),
            backup_ends: ends.map(|ends| ends.to_string()),
            since: since.to_string(),
            heard_until: withdrawn.heard_until.to_string(),
            lost_at: lost_at.to_string(),
            records_of_other_systems: withdrawn.of_others,
            other_changes: withdrawn.other_changes,
            acts,
        };
        Ok((plan, again))
    }

    /// The EHR this store holds for the patient of `act`, which names no EHR,
    /// when that EHR is older than the act.
    async fn candidate(&self, act: &Withdrawal) -> Result<Option<EhrId>, ServiceError> {
        let Some(subject) = &act.subject else {
            return Ok(None);
        };
        let mut conn = acquire(&self.pool).await?;
        let held = ehr_repo::ehr_id_by_subject(&mut *conn, &subject.id, &subject.namespace).await?;
        let Some(ehr) = held else {
            return Ok(None);
        };
        let created = erasure::ehr_created(&mut conn, ehr).await?;
        Ok(created
            .is_some_and(|created| created < act.at)
            .then_some(ehr))
    }

    /// How the store stands to `act`. What was committed from `lost_at` on was
    /// written on the restored server.
    async fn judge(
        &self,
        act: &Withdrawal,
        lost_at: jiff::Timestamp,
    ) -> Result<Judged, ServiceError> {
        if act.after_the_loss {
            return Ok(Judged::ByHand(
                "it was recorded after the moment you gave as the loss: when the old server still ran \
                 then, give a later --lost-at; when the restored server wrote it, close it with \
                 --reason not-ours",
            ));
        }
        match (act.kind, act.target.ehr, act.target.object) {
            (Kind::EhrErased, Some(ehr), _) => self.judge_ehr_erasure(act, ehr).await,
            (Kind::ResearchObjection | Kind::Restriction, Some(ehr), _) => {
                self.judge_mark(act, ehr).await
            }
            (Kind::AccessSettings, ehr, object) => {
                self.judge_settings(act, ehr, object, lost_at).await
            }
            (Kind::LogEntryErased, ..) => {
                let Some(uid) = act.target.entry.as_deref() else {
                    return Ok(UNNAMED);
                };
                let held = self.access_log_store()?.read(uid).await;
                Ok(
                    match held
                        .map_err(|error| ServiceError::internal("reading the access log", error))?
                    {
                        None => ABSENT,
                        Some(AccessLogRecord::AccessLogTombstone(_)) => ALREADY,
                        Some(AccessLogRecord::AccessLogEntry(_)) => Judged::ByHand(
                            "erase the entry again with `ferroehr access-log erase`, which asks for \
                         the grounds",
                        ),
                    },
                )
            }
            (
                Kind::PartyErased
                | Kind::PartyDeleted
                | Kind::RelationshipDeleted
                | Kind::PartyChanged,
                _,
                Some(object),
            ) => self.judge_party(act, object, lost_at).await,
            _ => Ok(UNNAMED),
        }
    }

    /// The EHR has to be the one that was erased: held, older than the
    /// erasure, and never erased before under this id.
    async fn judge_ehr_erasure(
        &self,
        act: &Withdrawal,
        ehr: EhrId,
    ) -> Result<Judged, ServiceError> {
        let mut conn = acquire(&self.pool).await?;
        let created = erasure::ehr_created(&mut conn, ehr).await?;
        let known = erasure::existence(&mut conn, &[ehr]).await?;
        let erased = known
            .first()
            .is_some_and(|(_, _, erased, _)| erased.is_some());
        Ok(match created {
            None if erased => ALREADY,
            None => ABSENT,
            Some(created) if created >= act.at => ALREADY,
            Some(_) if erased => Judged::ByHand(
                "a record was made again under the id of one erased earlier: look which of the two \
                 this act erased, and erase the record again when it was this one",
            ),
            Some(_) => Judged::Again(Again::EraseEhr(ehr)),
        })
    }

    async fn judge_mark(&self, act: &Withdrawal, ehr: EhrId) -> Result<Judged, ServiceError> {
        if marks::ehr_marks(&self.pool, ehr).await?.is_none() {
            return Ok(ABSENT);
        }
        if act.kind == Kind::ResearchObjection {
            let row = marks::research_objection(&self.pool, ehr).await?;
            return Ok(match (row.objected_at, act.lifted) {
                (Some(made), _) if made >= act.at => ALREADY,
                (Some(_), true) => Judged::Again(Again::Object(ehr, false)),
                (None, false) => Judged::Again(Again::Object(ehr, true)),
                // NOTE: GDPR Art. 21(6): the controller may override an objection on a ground.
                // The record of an override reads as that of an objection, so neither is undone.
                (Some(_), false) if row.ground.is_some() => Judged::ByHand(
                    "the store holds an objection the controller overrode: look whether the \
                     patient objected again after it",
                ),
                (None, true) | (Some(_), false) => ALREADY,
            });
        }
        let grain = act.target.object;
        if let Some(object) = grain
            && meta::vo_owner_kind(&self.pool, object).await?.is_none()
        {
            return Ok(ABSENT);
        }
        let register = marks::restrictions(&self.pool, ehr).await?;
        let of_grain = || register.iter().filter(|row| row.vo_id == grain);
        let newer = of_grain()
            .any(|row| row.requested_at >= act.at || row.lifted_at.is_some_and(|at| at >= act.at));
        let in_force = of_grain().any(|row| row.lifted_at.is_none());
        Ok(match (in_force, act.lifted) {
            _ if newer => ALREADY,
            (false, true) | (true, false) => ALREADY,
            (true, true) => Judged::Again(Again::Lift(ehr, grain)),
            // NOTE: GDPR Art. 18(1): a restriction stands on one of the grounds (a) to (d), which
            // the record does not hold and nobody may guess.
            (false, false) => Judged::ByHand(
                "restrict the processing again, with the ground of the request you keep",
            ),
        })
    }

    async fn judge_settings(
        &self,
        act: &Withdrawal,
        ehr: Option<EhrId>,
        object: Option<VoId>,
        lost_at: jiff::Timestamp,
    ) -> Result<Judged, ServiceError> {
        let ehr = match (ehr, object) {
            (Some(ehr), _) => ehr,
            (None, None) => return Ok(UNNAMED),
            (None, Some(object)) => {
                let held = meta::vo_owner_kind(&self.pool, object).await?;
                let Some(ehr) = held.and_then(|(owner, ..)| owner) else {
                    return Ok(ABSENT);
                };
                ehr
            }
        };
        let current = meta::current_version_meta_by_kind(&self.pool, ehr, "EHR_ACCESS").await?;
        Ok(match current {
            None => ABSENT,
            Some(current) if current.time_committed >= lost_at => Judged::ByHand(
                "the access settings of this EHR were written on the restored server: look whether \
                 what the patient asked for is in them, and close the act when it is",
            ),
            Some(current) if holds(act, current.time_committed, current.trunk_version) => ALREADY,
            Some(_) => Judged::ByHand(
                "write the access settings of this EHR again, an opt-out or an exclusion included, \
                 from the request you keep",
            ),
        })
    }

    async fn judge_party(
        &self,
        act: &Withdrawal,
        object: VoId,
        lost_at: jiff::Timestamp,
    ) -> Result<Judged, ServiceError> {
        let current = meta::current_demographic_meta(&self.demographic_pool, object).await?;
        let Some(current) = current else {
            return Ok(ABSENT);
        };
        if act.kind == Kind::PartyErased {
            let created = meta::time_created(&self.demographic_pool, object).await?;
            return Ok(if created.is_some_and(|created| created < act.at) {
                Judged::Again(Again::EraseParty(object))
            } else {
                ALREADY
            });
        }
        if current.lifecycle_state == state::DELETED {
            return Ok(ALREADY);
        }
        if current.time_committed >= lost_at {
            return Ok(Judged::ByHand(
                "this was written on the restored server and is in force: end what the act ended, or \
                 close it when it is meant to stand",
            ));
        }
        if act.kind == Kind::PartyChanged
            && holds(act, current.time_committed, current.trunk_version)
        {
            return Ok(ALREADY);
        }
        let kind = match (act.kind, current.kind.as_str()) {
            (Kind::RelationshipDeleted, _) => {
                return Ok(Judged::Again(Again::DeleteRelationship(object)));
            }
            (Kind::PartyDeleted, "AGENT") => PartyKind::Agent,
            (Kind::PartyDeleted, "GROUP") => PartyKind::Group,
            (Kind::PartyDeleted, "ORGANISATION") => PartyKind::Organisation,
            (Kind::PartyDeleted, "PERSON") => PartyKind::Person,
            (Kind::PartyDeleted, "ROLE") => PartyKind::Role,
            _ => {
                return Ok(Judged::ByHand(
                    "look whether this change ended a grant, a membership or a relationship, and \
                     end it again; when it ended none, close it",
                ));
            }
        };
        Ok(Judged::Again(Again::DeleteParty(kind, object)))
    }

    /// Does `again`, the act of `line`, as `operator`, for the restore after the
    /// loss at `lost_at`; [`Standing::ByHand`] for an erased EHR that is held for another
    /// person, which is no replay of the act yet.
    async fn do_again(
        &self,
        operator: &CommitterIdentity,
        again: Again,
        (line, lost_at): (&Line, jiff::Timestamp),
    ) -> Result<Standing, ServiceError> {
        let act = |operation, action, object, id: Option<String>| Act {
            operation,
            action,
            object,
            object_id: id,
        };
        let party = |operation, id: VoId| {
            let id = Some(id.to_string());
            act(
                operation,
                EventActionCode::Delete,
                ObjectClass::Demographic,
                id,
            )
        };
        let mark = |operation| {
            let object = ObjectClass::ApplicationActivity;
            act(operation, EventActionCode::Update, object, None)
        };
        let by = operator.clone();
        match again {
            Again::EraseEhr(ehr) => {
                let id = Some(ehr.to_string());
                let act = act(
                    "admin_ehr_delete",
                    EventActionCode::Delete,
                    ObjectClass::Ehr,
                    id,
                );
                // The records of the repository do not say what had moved on from it.
                let work = self.erase_ehr_again(ehr, None);
                if self.operate(by, act, work).await? == Standing::ByHand {
                    return Ok(Standing::ByHand);
                }
            }
            Again::EraseParty(id) => {
                let work = self.physical_party_delete(id);
                self.operate(by, party("admin_party_delete", id), work)
                    .await?;
            }
            Again::DeleteParty(kind, id) => {
                let operation = match kind {
                    PartyKind::Agent => "agent_delete",
                    PartyKind::Group => "group_delete",
                    PartyKind::Organisation => "organisation_delete",
                    PartyKind::Person => "person_delete",
                    PartyKind::Role => "role_delete",
                };
                let whatever_is_held = Precondition::parse(None, None)?;
                let work = self.party_delete(kind, id, whatever_is_held, WriteRequest::new(()));
                self.operate(by, party(operation, id), work).await?;
            }
            Again::DeleteRelationship(id) => {
                let whatever_is_held = Precondition::parse(None, None)?;
                let work =
                    self.party_relationship_delete(id, whatever_is_held, WriteRequest::new(()));
                self.operate(by, party("party_relationship_delete", id), work)
                    .await?;
            }
            Again::Object(ehr, objected) => {
                let work = self.set_research_objection(ehr, objected, None);
                self.operate(by, mark("admin_research_objection"), work)
                    .await?;
            }
            Again::Lift(ehr, grain) => {
                let work = self.lift_restriction(ehr, grain);
                self.operate(by, mark("admin_lift_restriction"), work)
                    .await?;
            }
        }
        let named = format!("{}:{}:{}", line.id, lost_at.as_nanosecond(), line.recorded);
        self.note(operator, REPLAY, named).await?;
        Ok(Standing::Done)
    }
}
