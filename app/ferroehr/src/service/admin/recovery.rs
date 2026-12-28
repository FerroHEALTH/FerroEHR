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
//! An act is done by the state of the store and never by a list of what was
//! replayed, so a second run finds the first one's work, and an act a person
//! did by hand. No specification governs a restore: our own design (#8361).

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

/// How one withdrawal stands after a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// This replay did it.
    Done,
    /// The store held it already.
    AlreadyDone,
    /// The store does not hold what it was about, so nothing came back.
    NotInStore,
    /// A person has to do it.
    ByHand,
}

/// One withdrawal of the record and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Replayed {
    /// What was withdrawn.
    pub act: Kind,
    /// When the lost server recorded it.
    pub recorded: String,
    /// The EHR it was about, where the store or the record names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ehr_id: Option<String>,
    /// The document, party, relationship or access-log entry it was about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
    /// How it stands.
    pub standing: Standing,
    /// What a person has to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_do: Option<&'static str>,
}

/// How an act stands, and what is left of it for a person.
type Judged = (Standing, Option<&'static str>);

const DONE: Judged = (Standing::Done, None);
const ALREADY: Judged = (Standing::AlreadyDone, None);
const ABSENT: Judged = (Standing::NotInStore, None);

const fn by_hand(what: &'static str) -> Judged {
    (Standing::ByHand, Some(what))
}

/// The act names nothing the store can be asked for.
const UNNAMED: Judged = by_hand(
    "the record names nothing this server can find: look the act up by its time in the audit \
     repository and do it again",
);

impl FerroEhrService {
    /// The instant of the newest record this store held when it was backed
    /// up, given `heard_until`, the last instant the lost server was heard.
    /// `None` when the store holds no audit record.
    ///
    /// # Errors
    /// `exception`: a database fault.
    pub async fn backup_ends(
        &self,
        heard_until: jiff::Timestamp,
    ) -> Result<Option<jiff::Timestamp>, ServiceError> {
        let Some(store) = &self.audit_store else {
            return Ok(None);
        };
        Ok(store.newest_record_until(heard_until).await?)
    }

    /// Does each act of `withdrawn` again that this store does not hold, as
    /// `operator`, and says how each one stands. Each act done is recorded as
    /// the operation it repeats.
    ///
    /// # Errors
    /// The failure of an act or of a read. What was done before it stays, and
    /// a second run goes on after it.
    pub async fn replay_withdrawals(
        &self,
        operator: &CommitterIdentity,
        withdrawn: &Withdrawn,
    ) -> Result<Vec<Replayed>, ServiceError> {
        let mut replayed = Vec::with_capacity(withdrawn.acts.len());
        for act in &withdrawn.acts {
            let ehr = self.ehr_of(act).await?;
            let (standing, to_do) = Box::pin(self.replay_one(operator, act, ehr)).await?;
            replayed.push(Replayed {
                act: act.kind,
                recorded: act.at.to_string(),
                ehr_id: ehr.map(|id| id.to_string()),
                object_id: act
                    .target
                    .object
                    .map(|id| id.to_string())
                    .or_else(|| act.target.entry.clone()),
                standing,
                to_do,
            });
        }
        Ok(replayed)
    }

    /// The EHR `act` was about: the one its record names, else the one of the
    /// patient it names, else the owner of the `EHR_ACCESS` it changed.
    async fn ehr_of(&self, act: &Withdrawal) -> Result<Option<EhrId>, ServiceError> {
        if let Some(ehr) = act.target.ehr {
            return Ok(Some(ehr));
        }
        if let Some(subject) = &act.target.subject {
            let mut conn = acquire(&self.pool).await?;
            return Ok(
                ehr_repo::ehr_id_by_subject(&mut *conn, &subject.id, &subject.namespace).await?,
            );
        }
        match act.target.object {
            Some(object) if act.kind == Kind::AccessSettings => {
                let held = meta::vo_owner_kind(&self.pool, object).await?;
                Ok(held.and_then(|(owner, ..)| owner))
            }
            _ => Ok(None),
        }
    }

    async fn replay_one(
        &self,
        operator: &CommitterIdentity,
        act: &Withdrawal,
        ehr: Option<EhrId>,
    ) -> Result<Judged, ServiceError> {
        match act.kind {
            Kind::EhrErased
            | Kind::ResearchObjection
            | Kind::Restriction
            | Kind::AccessSettings => {
                let Some(ehr) = ehr else {
                    let named = act.target.subject.is_some() || act.target.object.is_some();
                    return Ok(if named { ABSENT } else { UNNAMED });
                };
                let mut conn = acquire(&self.pool).await?;
                let found = erasure::existence(&mut conn, &[ehr]).await?;
                drop(conn);
                let held = found.first().is_some_and(|(_, held, ..)| *held);
                let erased = found.first().and_then(|(_, _, erased, _)| *erased);
                if act.kind != Kind::EhrErased {
                    return if held {
                        self.replay_on_ehr(operator, act, ehr).await
                    } else {
                        Ok(ABSENT)
                    };
                }
                // A record created again under the id of an erased one stays.
                if erased.is_some_and(|erased| erased.to_jiff() >= act.at) {
                    return Ok(ALREADY);
                }
                if !held {
                    return Ok(if erased.is_some() { ALREADY } else { ABSENT });
                }
                let again = Act {
                    operation: "admin_ehr_delete",
                    action: EventActionCode::Delete,
                    object: ObjectClass::Ehr,
                    object_id: Some(ehr.to_string()),
                };
                self.operate(operator.clone(), again, self.admin_ehr_delete(ehr))
                    .await?;
                Ok(DONE)
            }
            Kind::LogEntryErased => {
                let Some(uid) = act.target.entry.as_deref() else {
                    return Ok(UNNAMED);
                };
                Ok(match self.access_log_store()?.read(uid).await {
                    Ok(None) => ABSENT,
                    Ok(Some(AccessLogRecord::AccessLogTombstone(_))) => ALREADY,
                    Ok(Some(AccessLogRecord::AccessLogEntry(_))) => by_hand(
                        "erase the entry again with `ferroehr access-log erase`, which asks for \
                         the grounds",
                    ),
                    Err(error) => {
                        return Err(ServiceError::internal("reading the access log", error));
                    }
                })
            }
            Kind::PartyErased
            | Kind::PartyDeleted
            | Kind::RelationshipDeleted
            | Kind::PartyChanged => match act.target.object {
                Some(object) => self.replay_on_party(operator, act, object).await,
                None => Ok(UNNAMED),
            },
        }
    }

    /// Replays an objection, a restriction or a change of the access settings
    /// of `ehr`, which the store holds.
    async fn replay_on_ehr(
        &self,
        operator: &CommitterIdentity,
        act: &Withdrawal,
        ehr: EhrId,
    ) -> Result<Judged, ServiceError> {
        let mark = |operation| Act {
            operation,
            action: EventActionCode::Update,
            object: ObjectClass::ApplicationActivity,
            object_id: None,
        };
        match act.kind {
            Kind::ResearchObjection => {
                let row = marks::research_objection(&self.pool, ehr).await?;
                let newer = row.objected_at.is_some_and(|made| made >= act.at);
                let holds = if act.lifted {
                    row.objected_at.is_none()
                } else {
                    row.objected_at.is_some() && row.ground.is_none()
                };
                if newer || holds {
                    return Ok(ALREADY);
                }
                // NOTE: GDPR Art. 21(6): an override needs a ground of the controller, which the
                // record does not hold, so an objection comes back without one.
                let again = self.set_research_objection(ehr, !act.lifted, None);
                self.operate(operator.clone(), mark("admin_research_objection"), again)
                    .await?;
                Ok(DONE)
            }
            Kind::Restriction => {
                let grain = act.target.object;
                if let Some(object) = grain
                    && meta::vo_owner_kind(&self.pool, object).await?.is_none()
                {
                    return Ok(ABSENT);
                }
                let register = marks::restrictions(&self.pool, ehr).await?;
                let mut of_grain = register.iter().filter(|row| row.vo_id == grain);
                let newer = of_grain.clone().any(|row| {
                    row.requested_at >= act.at || row.lifted_at.is_some_and(|at| at >= act.at)
                });
                let in_force = of_grain.any(|row| row.lifted_at.is_none());
                if newer || in_force != act.lifted {
                    return Ok(ALREADY);
                }
                if !act.lifted {
                    // NOTE: GDPR Art. 18(1): a restriction stands on one of the grounds (a) to
                    // (d), which the record does not hold and nobody may guess.
                    return Ok(by_hand(
                        "restrict the processing again, with the ground of the request you keep",
                    ));
                }
                let again = self.lift_restriction(ehr, grain);
                self.operate(operator.clone(), mark("admin_lift_restriction"), again)
                    .await?;
                Ok(DONE)
            }
            _ => {
                let Some(current) =
                    meta::current_version_meta_by_kind(&self.pool, ehr, "EHR_ACCESS").await?
                else {
                    return Ok(ABSENT);
                };
                let held = current.time_committed >= act.at
                    || act.version.is_some_and(|at| current.trunk_version >= at);
                Ok(if held {
                    ALREADY
                } else {
                    by_hand(
                        "write the access settings of this EHR again, an opt-out included, from \
                         the request you keep",
                    )
                })
            }
        }
    }

    /// Replays the erasure, the deletion or the change of the party or the
    /// relationship `object`.
    async fn replay_on_party(
        &self,
        operator: &CommitterIdentity,
        act: &Withdrawal,
        object: VoId,
    ) -> Result<Judged, ServiceError> {
        let Some(current) = meta::current_demographic_meta(&self.demographic_pool, object).await?
        else {
            return Ok(ABSENT);
        };
        let again = |operation| Act {
            operation,
            action: EventActionCode::Delete,
            object: ObjectClass::Demographic,
            object_id: Some(object.to_string()),
        };
        if act.kind == Kind::PartyErased {
            let work = self.physical_party_delete(object);
            self.operate(operator.clone(), again("admin_party_delete"), work)
                .await?;
            return Ok(DONE);
        }
        if current.lifecycle_state == state::DELETED
            || current.time_committed >= act.at
            || act.version.is_some_and(|at| current.trunk_version >= at)
        {
            return Ok(ALREADY);
        }
        if act.kind == Kind::PartyChanged {
            return Ok(by_hand(
                "look at this party, role or user, and end again what was ended",
            ));
        }
        let precondition = Precondition::parse(None, None)?;
        if act.kind == Kind::RelationshipDeleted {
            let work = self.party_relationship_delete(object, precondition, WriteRequest::new(()));
            self.operate(operator.clone(), again("party_relationship_delete"), work)
                .await?;
            return Ok(DONE);
        }
        let (kind, operation) = match current.kind.as_str() {
            "AGENT" => (PartyKind::Agent, "agent_delete"),
            "GROUP" => (PartyKind::Group, "group_delete"),
            "ORGANISATION" => (PartyKind::Organisation, "organisation_delete"),
            "PERSON" => (PartyKind::Person, "person_delete"),
            "ROLE" => (PartyKind::Role, "role_delete"),
            _ => return Ok(UNNAMED),
        };
        let work = self.party_delete(kind, object, precondition, WriteRequest::new(()));
        self.operate(operator.clone(), again(operation), work)
            .await?;
        Ok(DONE)
    }
}
