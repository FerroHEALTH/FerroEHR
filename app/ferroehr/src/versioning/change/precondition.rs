// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The preconditions of a single-object write: the EHR's `is_modifiable`
//! gate (RM ehr master04 §EHR Active Status), judged inside its transaction,
//! and the `If-Match` precondition against the tip the write holds (ITS-REST
//! overview `Requests_and_responses.md` §"If-Match and accidental
//! overwrites").

use openehr_base::prelude::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::lexical::composite_ids_equal;
use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::storage::version_repo::gate::{Closed, Gate, Target};
use crate::versioning::object_version_id::{TreeId, VersionIdError, components, object_version_id};

/// The `409 Conflict` for a content write to a deactivated EHR
/// (`EHR_STATUS.is_modifiable = false`) — RM ehr master04 §EHR Active Status
/// forbids writes to everything except the `EHR_STATUS` object. ITS-REST
/// 1.1.0 enumerates no status code for this outcome; `409` is the closest
/// HTTP semantics (RFC 9110 §15.5.10 — the write conflicts with the current
/// state of the target resource).
pub(crate) fn not_modifiable_error(ehr_id: EhrId) -> ServiceError {
    ServiceError::conflict(format!(
        "EHR {ehr_id} is not modifiable (EHR_STATUS.is_modifiable = false); its \
         contents cannot be created, updated or deleted (RM ehr master04 §EHR Active \
         Status). Set EHR_STATUS.is_modifiable = true to reactivate it."
    ))
}

/// The `409 Conflict` for a new document in a record of which nobody knows yet whose it
/// is, or nobody can tell any more (#8840). A document that stands there is still changed and
/// deleted.
///
/// No openEHR spec governs it: our own design.
pub(crate) fn closed_error(ehr_id: EhrId, closed: Closed) -> ServiceError {
    let why = match closed {
        Closed::InDoubt => {
            "it opens for no patient, because nobody knows yet which of two patients it is of, or \
             because the answer of the Patient Identity Registry is not applied yet; it takes new \
             documents again once that is done"
        }
        Closed::Nobodys => "nobody can tell whose it is, so have somebody move its documents",
    };
    ServiceError::conflict(format!(
        "EHR {ehr_id} takes no new document: {why}. Write the document to the record of the \
         patient it is about, which the patient's own number opens. If they have none yet, \
         create it."
    ))
}

/// The content-write gate, evaluated INSIDE the commit transaction.
///
/// Reads the promoted `ehr.is_modifiable` under a row lock
/// ([`crate::storage::ehr_repo::ehr_is_modifiable_locked`]), so a concurrent
/// `EHR_STATUS` flip either commits first and is seen or waits for this commit.
/// A missing EHR row reads as modifiable; the existence gate answers 404 on its
/// own.
///
/// NOTE: RM ehr master04 §EHR Active Status defines what the flag forbids and no
/// released text states when it is evaluated relative to a commit, so the
/// in-transaction snapshot is our own recorded semantics.
///
/// # Errors
/// [`ServiceError::Conflict`] when the EHR is not modifiable;
/// [`ServiceError::Database`] if the locked read fails.
pub(crate) async fn ensure_content_writable_tx(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    exclusive: bool,
) -> Result<(), ServiceError> {
    let modifiable = crate::storage::ehr_repo::ehr_is_modifiable_locked(tx, ehr_id, exclusive)
        .await?
        .unwrap_or(true);
    if modifiable {
        Ok(())
    } else {
        Err(not_modifiable_error(ehr_id))
    }
}

/// The full `OBJECT_VERSION_ID` of the tip a placement holds.
pub(crate) fn tip_uid(
    vo_id: VoId,
    tip: &crate::storage::version_repo::placement::TipRow,
) -> String {
    object_version_id(
        vo_id,
        &tip.creating_system_id,
        TreeId::from_columns(tip.trunk_version, tip.branch_number, tip.branch_version),
    )
}

/// Takes the last target of `gate` with the uid of its tip; `None` when the
/// gate read found no tip, or one that belongs to another EHR than `ehr_id`.
pub(crate) fn take_target(gate: &mut Gate, ehr_id: EhrId) -> Option<(Target, String)> {
    let target = gate.targets.pop()?;
    let latest = target
        .placement
        .tip
        .as_ref()
        .filter(|tip| tip.ehr_id == Some(ehr_id))
        .map(|tip| tip_uid(target.vo_id, tip))?;
    Some((target, latest))
}

/// The version a change continues or attests.
///
/// A caller names it by its `OBJECT_VERSION_ID`, all three parts of it: the
/// tuple of object id, creating system id and version tree id identifies a
/// VERSION (RM common master06 §Distributed Versioning), so the same object
/// and tree under another system name no version here.
#[derive(Debug, Clone)]
pub(crate) struct Expected {
    /// The version's place in its tree.
    pub(crate) tree: TreeId,
    /// The identifier as the caller wrote it; `None` for a version this server
    /// read itself.
    uid: Option<ObjectVersionId>,
}

impl From<TreeId> for Expected {
    fn from(tree: TreeId) -> Self {
        Self { tree, uid: None }
    }
}

impl Expected {
    /// Reads the version `uid` names, with the object it is a version of.
    ///
    /// # Errors
    /// [`VersionIdError`] when its object id is no UUID, or its tree id is out
    /// of range.
    pub(crate) fn named(uid: ObjectVersionId) -> Result<(VoId, Self), VersionIdError> {
        let (vo_id, tree) = components(&uid)?;
        let uid = Some(uid);
        Ok((vo_id, Self { tree, uid }))
    }

    /// The creating system the caller named; `None` for a version this server read
    /// itself.
    pub(crate) fn creating_system(&self) -> Option<&str> {
        self.uid
            .as_ref()
            .map(ObjectVersionId::creating_system_id_str)
    }

    /// Whether a version `creating_system_id` created can be the one named,
    /// compared without regard to case (BASE `base_types` master05 §"Composite
    /// Identifiers and Case").
    pub(crate) fn is_of(&self, creating_system_id: &str) -> bool {
        self.uid
            .as_ref()
            .is_none_or(|uid| composite_ids_equal(uid.creating_system_id_str(), creating_system_id))
    }
}

/// The `If-Match` precondition of a single-object write, judged once against
/// the tip the write locked: `preceding` must name that version in full,
/// compared case-insensitively (ITS-REST overview `Requests_and_responses.md`
/// §"If-Match and accidental overwrites"; BASE `base_types` master05
/// §"Composite Identifiers and Case").
///
/// # Errors
/// [`ServiceError::VersionConflict`] (`412`) when `preceding` names another
/// version.
pub(crate) fn ensure_preceding(
    tip_uid: &str,
    preceding: Option<&ObjectVersionId>,
) -> Result<(), ServiceError> {
    match preceding {
        Some(pre) if !composite_ids_equal(tip_uid, pre.value()) => {
            Err(ServiceError::version_conflict(format!(
                "If-Match {:?} does not match the current latest version {tip_uid:?}",
                pre.value()
            )))
        }
        _ => Ok(()),
    }
}
