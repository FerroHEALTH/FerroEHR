// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The move of a document into the record it belongs to, once two persons are
//! apart again (#8332).
//!
//! openEHR has no operation that moves a `COMPOSITION` to another EHR. It names
//! the half that matters most: logical deletion is for "the situation where
//! information about a different patient has been incorrectly committed to a
//! record, and has to be removed" (RM Common IM, Logical Deletion). So the latest
//! version is committed as a new `COMPOSITION` in the other EHR, with everything
//! it holds, and then deleted here. Both are ordinary writes with every rule of
//! one, in that order: a move that stops half way leaves the document in both
//! records and never in neither, and the same decision takes it up again. Each
//! audit names the other version, which also finds a copy already made. The rest
//! is our own design.

use std::collections::{BTreeMap, BTreeSet};

use openehr_base::prelude::ObjectVersionId;
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData};
use serde::Serialize;
use uuid::Uuid;

use super::super::leaving::{gone, restricted_itself};
use super::super::operator::operator;
use super::super::plan;
use super::{Document, REGISTER, Review, Side, reasoned};
use crate::config::profile::SpecProfile;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr::scope::Unscoped;
use crate::service::version_update::{WriteRequest, change_type_coded, plain_text};
use crate::storage::access_delay::held_until;
use crate::storage::error::StorageError;
use crate::storage::left_behind::stays_behind;
use crate::storage::marked_after_move::hold_goes_along;
use crate::storage::moved_documents::MOVED_TO;
use crate::storage::record_doubt::carry_retention_hold;
use crate::storage::undone_merge::{
    Move, begin_move, described_version, keep_move, release_move, take_back_move,
};
use crate::system_log::event::EventActionCode;
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::change::precondition::ensure_content_writable_tx;
use crate::versioning::change::{Write, commit};
use crate::versioning::committer::request_committer;
use crate::versioning::lifecycle::state;
use crate::versioning::object_version_id::{TreeId, object_version_id};
use crate::versioning::released::only_released;

/// Why a document cannot be moved to the other record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "because", rename_all = "kebab-case")]
pub enum Barrier {
    /// It is no `COMPOSITION`: a directory, a status or access settings, which are
    /// put right by their own calls.
    NotAComposition,
    /// It also has a version from before or after the time the merge stood, so a
    /// part of it is right where it stands.
    Mixed,
    /// It stands deleted.
    Deleted,
    /// The two persons are one again.
    MergedAgain,
    /// The other person has no record here that this caller is shown.
    NoOtherRecord,
    /// Another RM release than the one this server writes defines its content, so it
    /// cannot be copied as it is (RM integration, SPECRM-18).
    OfAnotherRelease {
        /// The release that defines it and the one this server runs.
        why: String,
    },
    /// A connected system wrote it, which may still correct it and keeps its own
    /// link to it: the move belongs there. A person may order it all the same.
    WrittenByAConnectedSystem {
        /// The system, as the version's audit or its `FEEDER_AUDIT` names it.
        system: String,
    },
}

/// What a person can do about a move that stopped half way.
const FINISH: &str = "This move stopped half way, so the document may stand in both records. Send \
                      the same decision again: it finishes the move and makes no second copy.";

impl Barrier {
    /// What a person can do about the document all the same.
    pub(super) const fn what_to_do(&self) -> &'static str {
        match self {
            Self::NotAComposition => {
                "Look at this version and put it right with the calls of its own kind, then leave it \
                 here with that reason."
            }
            Self::Mixed => {
                "Part of this document belongs to this patient, so it is not moved as a whole. \
                 Commit a version of it here that holds what belongs to this patient. Write what \
                 belongs to the other patient into their record. Then leave the document here \
                 with that reason."
            }
            Self::Deleted => {
                "It is deleted already. Leave it here with that reason; if the other patient needs \
                 it, write it into their record from an earlier version."
            }
            Self::MergedAgain => {
                "The two patients are one again, so nothing has to move. Leave it here with that \
                 reason."
            }
            Self::NoOtherRecord => {
                "The other patient has no record here that you are shown. Open their record first, \
                 or leave the document here with a reason."
            }
            Self::OfAnotherRelease { .. } => {
                "Write what it says into the other patient's record in the form this server \
                 writes, then leave it here with that reason and delete it."
            }
            Self::WrittenByAConnectedSystem { .. } => {
                "Have it moved in the system that wrote it, then leave it here with that reason. \
                 `even_if_from_a_system` moves it here all the same; a later correction from that \
                 system then meets a deleted document."
            }
        }
    }

    /// The refusal of a move this stands in the way of.
    fn refusal(&self, object: Uuid) -> ServiceError {
        ServiceError::conflict(match self {
            Self::NotAComposition => {
                format!("not-a-composition: {object} is put right by the calls of its own kind")
            }
            Self::Mixed => format!(
                "mixed: {object} also has a version from before or after the merge. {}",
                self.what_to_do()
            ),
            Self::Deleted => format!("deleted: {object} holds nothing to move"),
            Self::MergedAgain => {
                "merged-again: the two patients are one again, so nothing is moved".to_owned()
            }
            Self::NoOtherRecord => {
                format!("no-other-record: there is no record to move {object} to")
            }
            Self::OfAnotherRelease { why } => format!(
                "of-another-release: {object} cannot be copied as it is: {why}. {}",
                self.what_to_do()
            ),
            Self::WrittenByAConnectedSystem { system } => format!(
                "written-by-a-connected-system: {system} wrote {object} and may still correct it, \
                 so the move belongs there; `even_if_from_a_system` moves it all the same"
            ),
        })
    }
}

/// What to know of a document `system` wrote and a person moved.
pub(super) fn meets_a_deleted_one(system: &str) -> String {
    format!(
        "{system} wrote this document and does not know that it was moved: a later correction \
         from it will meet a deleted document"
    )
}

/// An order to move documents.
#[derive(Debug, Clone, Copy)]
pub struct Order<'a> {
    /// The objects to move.
    pub objects: &'a [Uuid],
    /// The EHR they go to, where the other person has more than one.
    pub to: Option<Uuid>,
    /// Why.
    pub reason: &'a str,
    /// Whether to move one a connected system wrote all the same.
    pub even_if_from_a_system: bool,
}

/// One document of an order, checked.
struct Checked {
    from: EhrId,
    object: VoId,
    version: String,
    to: EhrId,
    despite: Option<String>,
    /// Whether a move of it stopped half way.
    begun: bool,
}

impl FerroEhrService {
    /// Moves documents of the undone merge `id` into the other person's record as
    /// `order` says: each is copied there first and then deleted here. Every
    /// document is checked before the first is moved.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for no document, an empty or overlong reason
    /// or outside a request naming its operator, [`ServiceError::NotFound`] for no
    /// such merge or document, [`ServiceError::Conflict`] for one that cannot be
    /// moved ([`Barrier`]) or was decided on, and the refusals of the two writes.
    /// A move that fails after its copy stands unfinished in the review.
    pub async fn undone_merge_move(
        &self,
        id: Uuid,
        order: Order<'_>,
    ) -> Result<Review, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(order.reason)?;
        if order.objects.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents to move in `objects`".to_owned(),
            ));
        }
        // The command of an operator holds no register yet, and the delay of a copy is in one.
        self.confirm_policy(true, false).await?;
        let review = self.review_of(id).await?;
        let checked = order
            .objects
            .iter()
            .map(|object| check(&review, *object, &order))
            .collect::<Result<Vec<Checked>, ServiceError>>()?;
        // One whose processing is restricted is refused here, before any move begins.
        for document in checked.iter().filter(|document| !document.begun) {
            self.read_composition_raw(document.from, document.object, None)
                .await?;
        }
        for document in &checked {
            self.move_document(id, document, (&operator, reason))
                .await?;
        }
        let review = self.review_of(id).await?;
        self.keep_review(&review).await?;
        self.undone_merge(id).await
    }

    /// Notes on each of `documents` that stands until when it is held from the patient:
    /// the end alone, never why.
    pub(in crate::service::demographic::identity_feed) async fn note_holds(
        &self,
        documents: &mut [Document],
    ) -> Result<(), ServiceError> {
        let standing = documents.iter().filter(|document| !document.deleted);
        let objects: Vec<Uuid> = standing.map(|document| document.object_id).collect();
        if objects.is_empty() {
            return Ok(());
        }
        let holds = held_until(&self.pool, &objects, &["category", "professional"]).await?;
        for document in documents {
            document.held_from_patient_until = holds.get(&document.object_id).copied();
        }
        Ok(())
    }

    /// Notes on each of `documents` what stands in the way of its move, of a merge
    /// of `merged` into `survivor` and the two persons' `records`.
    pub(super) async fn bar(
        &self,
        survivor: &str,
        merged: &str,
        records: &BTreeMap<EhrId, Side>,
        documents: &mut [Document],
    ) -> Result<(), ServiceError> {
        if documents.is_empty() {
            return Ok(());
        }
        let one_again = {
            let mut conn = acquire(&self.demographic_pool).await?;
            plan::stands_for(&mut conn, survivor).await?
                == plan::stands_for(&mut conn, merged).await?
        };
        let own = self.effective_system_id();
        for document in documents {
            let other = records.values().any(|side| *side != document.record_of);
            document.not_movable = if document.kind != Kind::Composition.as_str() {
                Some(Barrier::NotAComposition)
            } else if document.deleted {
                Some(Barrier::Deleted)
            } else if document.mixed {
                Some(Barrier::Mixed)
            } else if one_again {
                Some(Barrier::MergedAgain)
            } else if !other {
                Some(Barrier::NoOtherRecord)
            } else {
                document
                    .versions
                    .iter()
                    .rev()
                    .find_map(|version| version.connected_system(&own))
                    .map(|system| Barrier::WrittenByAConnectedSystem { system })
            };
            document.what_to_do = match &document.decided {
                Some(decided) if decided.unfinished => Some(FINISH),
                Some(_) => None,
                None => document.not_movable.as_ref().map(Barrier::what_to_do),
            };
        }
        Ok(())
    }

    /// Copies `document` into the other record and deletes it from this one,
    /// taking up a move that stopped where it stands.
    async fn move_document(
        &self,
        merge: Uuid,
        document: &Checked,
        by: (&str, &str),
    ) -> Result<(), ServiceError> {
        let begun = {
            let mut conn = acquire(&self.pool).await?;
            begin_move(
                &mut conn,
                merge,
                (document.from, document.object),
                (document.to, &document.version, document.despite.as_deref()),
                (by.0, None, by.1),
            )
            .await?
        };
        let Some(begun) = begun else {
            return Err(ServiceError::conflict(format!(
                "somebody is moving {} or has decided on it already, or the record it goes to \
                 is gone",
                document.object
            )));
        };
        let carried = self.carry_out(merge, document, &begun).await;
        if carried.is_err() {
            let made = described_version(&self.pool, begun.to_ehr_id, &description_of_copy(&begun))
                .await?;
            let mut conn = acquire(&self.pool).await?;
            if made.is_none() {
                take_back_move(&mut conn, (merge, document.object)).await?;
            }
            release_move(&mut conn, (merge, document.object)).await?;
        }
        carried
    }

    /// The two writes of the move `begun` of `document`, each made once.
    async fn carry_out(
        &self,
        merge: Uuid,
        document: &Checked,
        begun: &Move,
    ) -> Result<(), ServiceError> {
        let copied = match begun.to.clone() {
            Some(copied) => copied,
            None => self.copy(merge, document, begun).await?,
        };
        let deleted = format!("{MOVED_TO}{copied}.");
        if described_version(&self.pool, document.from, &deleted)
            .await?
            .is_none()
        {
            let version = begun.from.parse::<ObjectVersionId>().map_err(|error| {
                ServiceError::internal("read the id of the version that is moved", error)
            })?;
            let mut request = WriteRequest::new(());
            request.audit = Some(
                self.moving_audit(change_type::DELETED, &format!("{deleted} {}", begun.reason)),
            );
            Box::pin(self.delete_composition(document.from, &version, request, &Unscoped)).await?;
        }
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        if !keep_move(&mut tx, (merge, document.object), &copied, true).await? {
            return Err(erased_meanwhile(document.object));
        }
        let records = [document.from, begun.to_ehr_id]
            .map(|ehr_id| {
                self.mark_record(
                    EventActionCode::Update,
                    ehr_id,
                    Some(document.object),
                    REGISTER,
                )
            })
            .into();
        self.commit_act_recorded(tx, records).await?;
        tracing::info!("a document written while two patients were merged is moved");
        Ok(())
    }

    /// Has `document` stand in the EHR `begun` goes to, and keeps where: one transaction,
    /// which holds the document, so whoever marks it is there first or is told of the copy
    /// (#8907). It answers the version it became: the one a move that stopped made, or a new
    /// one with everything the latest version holds but its uid.
    ///
    /// A retention hold goes along. A document that is restricted itself, or that a
    /// professional holds back from the patient, stays.
    async fn copy(
        &self,
        merge: Uuid,
        document: &Checked,
        begun: &Move,
    ) -> Result<String, ServiceError> {
        let (from, to, object) = (document.from, begun.to_ehr_id, document.object);
        let described = description_of_copy(begun);
        // A move that stopped may have deleted the document already.
        let (made, leaving) = match described_version(&self.pool, to, &described).await? {
            Some(made) => (Some(made), None),
            None => (None, Some(self.leaving(from, object).await?)),
        };
        if let Some(leaving) = &leaving
            && leaving.version != begun.from
        {
            return Err(ServiceError::conflict(format!(
                "{object} was changed to {} since its move began",
                leaving.version
            )));
        }
        let audit = self.moving_audit(
            change_type::CREATION,
            &format!("{described} {}", begun.reason),
        );
        let audit = self.commit_audit(Some(&audit), change_type::CREATION, "a move")?;
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        for ehr_id in BTreeSet::from([from, to]) {
            ensure_content_writable_tx(&mut tx, ehr_id, true).await?;
        }
        let stays = stays_behind(&mut tx, (from, object))
            .await?
            .ok_or_else(|| gone(object.0))?;
        if stays.restricted {
            return Err(restricted_itself(object.0));
        }
        let (copy, became, copied) = match (made, leaving) {
            (Some((vo_id, (trunk, number, version), system)), _) => {
                let tree = TreeId::from_columns(trunk, number, version);
                (vo_id, object_version_id(vo_id, &system, tree), None)
            }
            (None, Some(leaving)) => {
                let write = Write::new(Some(to), leaving.create, audit);
                let copied = commit(&mut tx, write, &leaving.signing).await?;
                (copied.vo_id, copied.version_uid(), Some(copied))
            }
            (None, None) => return Err(gone(object.0)),
        };
        carry_retention_hold(&mut tx, object, copy).await?;
        if !keep_move(&mut tx, (merge, object), &became, false).await? {
            return Err(erased_meanwhile(object));
        }
        let mut records = vec![self.mark_record(EventActionCode::Create, to, Some(copy), REGISTER)];
        let hours = self.access_delay_hours();
        if hold_goes_along(&mut tx, (object, None), (to, copy), hours).await? {
            records.push(self.hold_record(EventActionCode::Create, (to, copy)));
        }
        self.commit_act_recorded(tx, records).await?;
        drop(conn);
        if let Some(copied) = copied {
            self.counted(Some(to), copied).await?;
        }
        Ok(became)
    }

    /// Notes on each of `documents` that waits and could be moved that another RM
    /// release defines its content, which a commit here would refuse. A move that
    /// began has its copy to finish and is not asked again.
    pub(in crate::service::demographic::identity_feed) async fn bar_another_release(
        &self,
        documents: &mut [Document],
    ) -> Result<(), ServiceError> {
        let other = match self.spec_profile {
            SpecProfile::Stable => SpecProfile::Development,
            SpecProfile::Development => SpecProfile::Stable,
        };
        let movable = |document: &&mut Document| {
            document.decided.is_none()
                && matches!(
                    document.not_movable,
                    None | Some(Barrier::WrittenByAConnectedSystem { .. })
                )
        };
        for document in documents.iter_mut().filter(movable) {
            let read = self
                .read_composition_raw(EhrId(document.ehr_id), VoId(document.object_id), None)
                .await;
            let of_another = match read {
                // Under `stable` the read itself refuses what RM 1.1.0 does not define.
                Err(ServiceError::Conflict(_)) if self.spec_profile == SpecProfile::Stable => true,
                // Its processing is restricted (GDPR Art. 18): the review names it still, and
                // an order to move it is refused.
                Err(ServiceError::Restricted(_)) => false,
                Err(error) => return Err(error),
                Ok(_) if self.spec_profile == SpecProfile::Stable => false,
                Ok(held) => {
                    let incomplete = document
                        .versions
                        .last()
                        .is_some_and(|last| state::may_lack_values(&last.lifecycle_state));
                    only_released(&held.into_value_response()?.body, incomplete).is_some()
                }
            };
            if of_another {
                let barrier = Barrier::OfAnotherRelease {
                    why: self.spec_profile.refuses_release(other.rm()),
                };
                document.what_to_do = Some(barrier.what_to_do());
                document.not_movable = Some(barrier);
            }
        }
        Ok(())
    }

    /// The audit of one of the two writes of a move: the person who ordered it,
    /// and `description`.
    pub(in crate::service::demographic::identity_feed) fn moving_audit(
        &self,
        change_type: &str,
        description: &str,
    ) -> UpdateAudit {
        UpdateAudit::UpdateAudit(UpdateAuditData {
            _type: None,
            system_id: None,
            change_type: change_type_coded(change_type),
            description: Some(plain_text(description)),
            committer: request_committer(&self.effective_system_id()),
            additional_properties: BTreeMap::new(),
        })
    }
}

/// What the commit audit of the copy `begun` makes begins with, which finds it again.
fn description_of_copy(begun: &Move) -> String {
    format!("Moved after an undone merge from {}.", begun.from)
}

/// The refusal of a move whose target was erased while it was under way (#8711).
fn erased_meanwhile(object: VoId) -> ServiceError {
    ServiceError::conflict(format!(
        "the record {object} was to go to was erased meanwhile, and the document with it"
    ))
}

/// The document `object` of `review` as `order` may move it.
///
/// # Errors
/// As [`FerroEhrService::undone_merge_move`] refuses one.
fn check(review: &Review, object: Uuid, order: &Order<'_>) -> Result<Checked, ServiceError> {
    let document = review.document(object)?;
    let unfinished = document.decided.as_ref().map(|decided| decided.unfinished);
    if unfinished == Some(false) {
        return Err(ServiceError::conflict(format!(
            "somebody has decided on {object} already"
        )));
    }
    let mut despite = None;
    // A move that stopped was checked when it began, and its own writes may be what
    // stands in the way now.
    if unfinished.is_none()
        && let Some(barrier) = &document.not_movable
    {
        match barrier {
            Barrier::WrittenByAConnectedSystem { system } if order.even_if_from_a_system => {
                despite = Some(system.clone());
            }
            other => return Err(other.refusal(object)),
        }
    }
    let others: Vec<Uuid> = review
        .records
        .iter()
        .filter(|record| record.record_of != document.record_of)
        .map(|record| record.ehr_id)
        .collect();
    let to = match (order.to, others.as_slice()) {
        (Some(to), others) if others.contains(&to) => to,
        (Some(to), _) => {
            return Err(ServiceError::precondition(format!(
                "{to} is no record of the other patient"
            )));
        }
        (None, [one]) => *one,
        (None, []) => return Err(Barrier::NoOtherRecord.refusal(object)),
        (None, _) => {
            return Err(ServiceError::precondition(
                "the other patient has more than one record: name the one it goes to in `to`"
                    .to_owned(),
            ));
        }
    };
    let last = document
        .versions
        .last()
        .ok_or_else(|| Barrier::Deleted.refusal(object))?;
    Ok(Checked {
        from: EhrId(document.ehr_id),
        object: VoId(object),
        version: last.version_uid.clone(),
        to: EhrId(to),
        despite,
        begun: unfinished.is_some(),
    })
}
