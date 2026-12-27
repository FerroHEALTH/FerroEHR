// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The directory (FOLDER) writes, each judged on one gate read and committed
//! in one guarded statement after its access record (#6257), as a
//! COMPOSITION write is (#6256).
//!
//! The gate read returns the EHR's state, the directory slot's tip and which
//! of the FOLDER's local `items` exist; a new hierarchy's `ehr_folder` row is
//! written by the statement itself. Spec: RM ehr `master04-ehr_package.adoc`
//! §Folders and §EHR Active Status, and the EHR class invariant
//! `Directory_in_folders`. No openEHR spec governs how a commit is run
//! against the database: our own design.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::response::ServiceResponse;
use crate::service::version_update::{HeaderTags, WriteRequest};
use crate::service::write::{Materials, Resolved, first_attempt};
use crate::storage::version_repo::gate::{self, Ask, Gate, Shape, Target};
use crate::storage::version_repo::guarded::{DirectorySlot, Guard};
use crate::system_log::event::EventActionCode;
use crate::system_log::recorder::{WriteRecorder, current};
use crate::validation::versioned::{item_ref_roots, judge_folder_item_refs, local_item_refs};
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::Body;
use crate::versioning::change::precondition::{
    ensure_preceding, not_modifiable_error, take_target,
};
use crate::versioning::change::{Change, Write};
use crate::versioning::lifecycle::state::DELETED;
use openehr_rm::prelude::Folder;

use super::composition::guard_of;
use super::folder_refs::{Kept, UNSIGNED};

impl FerroEhrService {
    /// Create the EHR's directory (its root FOLDER).
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the EHR does not exist;
    /// [`ServiceError::Unprocessable`] when the FOLDER tree is invalid;
    /// [`ServiceError::Conflict`] when the EHR is not modifiable or already
    /// has a directory; [`ServiceError::Database`] on a storage failure.
    pub(in crate::service) async fn commit_new_directory(
        &self,
        ehr_id: EhrId,
        mut request: WriteRequest<Folder>,
    ) -> Result<ServiceResponse, ServiceError> {
        let tags = std::mem::take(&mut request.tags);
        // 553|incomplete| relaxes the existence/cardinality lower bounds (RM
        // common master06 §Incomplete Content).
        let Resolved {
            audit,
            envelope,
            incomplete,
        } = self.resolve_write(&request, change_type::CREATION, "DIRECTORY creation")?;
        let mut folder = Body::from(request.data);
        // Validation runs before a connection is held, and its refusal surfaces
        // after the EHR's 404, in pre-check order; a valid body's large media go
        // to the blob store first.
        let validated = self
            .accept_body(Kind::Folder, &mut folder, incomplete)
            .await?;
        let refs = local_item_refs(&folder, &self.effective_system_id());
        let items = item_ref_roots(&refs);
        let by_object = self.judged_by_object(ehr_id).await?;
        // A create judged again follows a concurrent one that took the slot, so
        // it can only refuse and keeps no copy of its content.
        let materials = Materials::new((folder, audit, envelope), false);
        let validated = std::sync::Mutex::new(Some(validated));
        let (refs, items, materials, validated) = (&refs, &items, &materials, &validated);
        let committed = self
            .commit_gated(&self.pool, tags, move || {
                async move |conn| {
                    let mut gate = gate::read(conn, directory_ask(ehr_id, items)).await?;
                    self.ensure_gate_policy_held().await?;
                    if gate.is_modifiable.is_none() {
                        return Err(ServiceError::not_found(
                            Missing::Ehr,
                            format!("EHR {ehr_id}"),
                        ));
                    }
                    if let Some(validated) = first_attempt(validated) {
                        validated?;
                    }
                    let kept = if by_object {
                        self.kept_of_folder(conn, None, items).await?
                    } else {
                        Kept::default()
                    };
                    judge_folder_item_refs(
                        ehr_id,
                        refs,
                        &kept.known(std::mem::take(&mut gate.known_items)),
                    )?;
                    ensure_modifiable(&gate, ehr_id)?;
                    // `POST /directory` manages the single directory slot = EHR.directory
                    // (= folders[1], RM ehr §EHR Class Directory_in_folders), conflicting
                    // only when a LIVE hierarchy occupies it.
                    // NOTE: no released sentence says whether a logically DELETED directory
                    // still occupies the slot — our choice is that it does not block a
                    // re-create, and 409 is likewise ours.
                    if gate.targets.first().is_some_and(is_live) {
                        return Err(ServiceError::conflict(format!(
                            "EHR {ehr_id} already has a directory"
                        )));
                    }
                    // NOTE: our own design (#6318, #6337), the hierarchy takes the rank after the
                    // gate read's highest and requires the slot unchanged, so one committed since
                    // or a directory brought back refuses it.
                    if gate.folder_rank == i32::MAX {
                        return Err(ServiceError::exception(
                            "the EHR's folder ranks are exhausted",
                        ));
                    }
                    let slot = slot_of(&gate, gate.targets.first(), true);
                    let (folder, audit, envelope) = materials.take()?;
                    Ok(Write::new(
                        Some(ehr_id),
                        Change::create(Kind::Folder, folder, None, envelope),
                        audit,
                    )
                    .at(gate.now)
                    .gated(gate.restriction.clone())
                    .guarded(Guard {
                        directory: Some(slot),
                        ..guard_of(&gate, None)
                    }))
                }
            })
            .await?;
        // The write response is metadata-only: `Committed` already carries the
        // version identity and commit instant (RM common master06 §Committal and
        // Audits), so a representation response re-reads at the protocol layer instead.
        Ok(self.committed_response(ehr_id, &committed))
    }

    /// Update the EHR's directory; the request's `preceding` (`If-Match`) is
    /// checked against the tip its gate read finds.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the EHR has no directory;
    /// [`ServiceError::VersionConflict`] when `If-Match` names another
    /// version; [`ServiceError::Unprocessable`] when the FOLDER tree is
    /// invalid; [`ServiceError::Conflict`] when the EHR is not modifiable;
    /// [`ServiceError::Database`] on a storage failure.
    pub(in crate::service) async fn commit_directory_update(
        &self,
        ehr_id: EhrId,
        mut request: WriteRequest<Folder>,
    ) -> Result<ServiceResponse, ServiceError> {
        let tags = std::mem::take(&mut request.tags);
        // Every content check runs before a connection is held, and its refusal
        // surfaces after the `If-Match` check, in pre-check order.
        let resolved = self.resolve_write(&request, change_type::MODIFICATION, "DIRECTORY update");
        let preceding = request.preceding;
        let mut folder = Body::from(request.data);
        let validated = match &resolved {
            Ok(parts) => Some(
                self.accept_body(Kind::Folder, &mut folder, parts.incomplete)
                    .await?,
            ),
            Err(_) => None,
        };
        let refs = local_item_refs(&folder, &self.effective_system_id());
        let items = item_ref_roots(&refs);
        let by_object = self.judged_by_object(ehr_id).await?;
        let (resolved, unresolved) = resolved.map_or_else(
            |error| (None, Some(error)),
            |resolved| (Some(resolved), None),
        );
        // An update a later attempt judges again commits on the new tip only when
        // it names no preceding version, so only such a one keeps a copy.
        let materials = Materials::new((folder, resolved), preceding.is_none());
        let unresolved = std::sync::Mutex::new(unresolved);
        let validated = std::sync::Mutex::new(validated);
        let (refs, items, preceding) = (&refs, &items, &preceding);
        let (materials, unresolved, validated) = (&materials, &unresolved, &validated);
        let unsigned = &AtomicBool::new(false);
        let recorder = &current().filter(|_| self.records_writes());
        let committed = self
            .commit_gated(&self.pool, tags, move || {
                async move |conn| {
                    let mut gate = gate::read(conn, directory_ask(ehr_id, items)).await?;
                    self.ensure_gate_policy_held().await?;
                    let (target, latest) = directory_target(&mut gate, ehr_id)?;
                    ensure_preceding(&latest, preceding.as_ref())?;
                    if let Some(error) = first_attempt(unresolved) {
                        return Err(error);
                    }
                    if let Some(validation) = first_attempt(validated) {
                        validation?;
                    }
                    let kept = if by_object {
                        self.kept_of_folder(conn, Some(target.vo_id), items).await?
                    } else {
                        Kept::default()
                    };
                    judge_folder_item_refs(
                        ehr_id,
                        refs,
                        &kept.known(std::mem::take(&mut gate.known_items)),
                    )?;
                    // is_modifiable = False forbids content writes to the directory (RM
                    // ehr master04 §EHR Active Status), after the FOLDER's 422.
                    ensure_modifiable(&gate, ehr_id)?;
                    let (
                        folder,
                        Some(Resolved {
                            audit,
                            mut envelope,
                            ..
                        }),
                    ) = materials.take()?
                    else {
                        return Err(ServiceError::exception(
                            "an unresolved DIRECTORY update reached its write",
                        ));
                    };
                    let (folder, not_stored) = kept.put_into(folder, &mut envelope.signature)?;
                    if not_stored {
                        self.note_unsigned((ehr_id, target.vo_id), recorder.as_ref(), unsigned);
                    }
                    Ok(Write::new(
                        Some(ehr_id),
                        Change::modify(target.vo_id, Kind::Folder, folder, None, None, envelope),
                        audit,
                    )
                    .guarded(Guard {
                        // The target is the slot, whose head the tip requirement holds.
                        directory: Some(slot_of(&gate, None, false)),
                        ..guard_of(&gate, target.head)
                    })
                    .placed(target.placement)
                    .gated(gate.restriction.clone())
                    .object_marked(target.restricted))
                }
            })
            .await;
        if let Some(recorder) = recorder {
            drop(recorder.take_deferred());
        }
        let committed = committed?;
        if recorder.is_none() && unsigned.load(Ordering::Relaxed) {
            self.emit_mark_access(
                EventActionCode::Update,
                ehr_id,
                Some(committed.vo_id),
                UNSIGNED,
            )
            .await?;
        }
        Ok(self.committed_response(ehr_id, &committed))
    }

    /// Notes in `noted` that the update of the directory `vo_id` leaves out its
    /// client signature, and the first time hands the record of it to
    /// `recorder`, so it joins the commit and a stored directory always has it.
    fn note_unsigned(
        &self,
        (ehr_id, vo_id): (EhrId, VoId),
        recorder: Option<&WriteRecorder>,
        noted: &AtomicBool,
    ) {
        if !noted.swap(true, Ordering::Relaxed)
            && let Some(recorder) = recorder
        {
            let action = EventActionCode::Update;
            recorder.defer(vec![self.mark_record(
                action,
                ehr_id,
                Some(vo_id),
                UNSIGNED,
            )]);
        }
    }

    /// Logically delete the EHR's directory (a new `523|deleted|` version, RM
    /// common master06 §Logical Deletion); the request's `preceding`
    /// (`If-Match`) is checked against the tip its gate read finds. Returns
    /// the committed deleted version's metadata (uid + commit instant) so the
    /// wire 204 carries the weak `ETag`/`Last-Modified` the overview §"`ETag`
    /// and Last-Modified" SHOULDs on versioned resources.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the EHR has no directory;
    /// [`ServiceError::VersionConflict`] when `If-Match` names another
    /// version; [`ServiceError::Conflict`] when the EHR is not modifiable;
    /// [`ServiceError::Database`] on a storage failure.
    pub async fn delete_directory(
        &self,
        ehr_id: EhrId,
        request: WriteRequest,
    ) -> Result<ServiceResponse, ServiceError> {
        let request = &request;
        let committed = self
            .commit_gated(&self.pool, HeaderTags::default(), move || {
                async move |conn| {
                    let mut gate = gate::read(conn, directory_ask(ehr_id, &[])).await?;
                    self.ensure_gate_policy_held().await?;
                    let (target, latest) = directory_target(&mut gate, ehr_id)?;
                    ensure_preceding(&latest, request.preceding.as_ref())?;
                    // is_modifiable = False forbids content writes (RM ehr master04
                    // §EHR Active Status).
                    ensure_modifiable(&gate, ehr_id)?;
                    // The committal request headers merge into the delete audit too
                    // (ITS-REST overview §"openehr-version and openehr-audit-details":
                    // accepted on PUT, POST and DELETE).
                    let audit = self.commit_audit(
                        request.audit.as_ref(),
                        change_type::DELETED,
                        "DIRECTORY delete",
                    )?;
                    // NOTE: our own design (#6354), a delete takes the slot lock as every
                    // directory write does; its own target is the slot, so it binds no slot head.
                    let slot = slot_of(&gate, None, false);
                    Ok(Write::new(
                        Some(ehr_id),
                        Change::delete(target.vo_id, Kind::Folder, None),
                        audit,
                    )
                    .guarded(Guard {
                        directory: Some(slot),
                        ..guard_of(&gate, target.head)
                    })
                    .placed(target.placement)
                    .gated(gate.restriction.clone())
                    .object_marked(target.restricted))
                }
            })
            .await?;
        // The 204's identity: the NEW 523|deleted| version the delete
        // committed (RM common master06 §Logical Deletion), carried so the wire
        // serves the weak ETag + Last-Modified the overview §"ETag and
        // Last-Modified" SHOULDs on versioned resources.
        Ok(self.committed_response(ehr_id, &committed))
    }
}

/// The gate read of a directory write in `ehr_id`, reading which of `items`
/// exist.
fn directory_ask(ehr_id: EhrId, items: &[uuid::Uuid]) -> Ask<'_> {
    Ask {
        ehr_id,
        targets: &[],
        shape: Shape::Directory,
        persistent: None,
        addressed: None,
        items,
    }
}

/// The EHR's directory as its gate read found it, with the uid of its tip.
///
/// # Errors
/// [`ServiceError::NotFound`] when the EHR has no directory.
fn directory_target(gate: &mut Gate, ehr_id: EhrId) -> Result<(Target, String), ServiceError> {
    take_target(gate, ehr_id).ok_or_else(|| {
        ServiceError::not_found(
            Missing::VersionedObject,
            format!("directory for EHR {ehr_id}"),
        )
    })
}

/// What a directory write's statement requires of the slot its gate read
/// found at `slot` (`None` when the EHR has none, or when the write's own
/// target is the slot), and whether it adds a hierarchy (`new`): the slot is
/// whichever hierarchy is the lowest-rank live one, so a hierarchy added
/// since or a deleted one brought back moves it, and the write is judged
/// again (#6337). No openEHR spec governs how a commit runs against the
/// database: our own design.
fn slot_of(gate: &Gate, slot: Option<&Target>, new: bool) -> DirectorySlot {
    DirectorySlot {
        highest: gate.folder_rank,
        tip: slot.map(|target| (target.vo_id.0, target.head)),
        new,
    }
}

/// Whether `target`'s tip is a live hierarchy, which occupies the directory
/// slot.
fn is_live(target: &Target) -> bool {
    target
        .placement
        .tip
        .as_ref()
        .is_some_and(|tip| tip.lifecycle_state != DELETED)
}

/// The content-writability pre-check of a directory write, judged on its gate
/// read (RM ehr master04 §EHR Active Status: everything other than the
/// `EHR_STATUS` is read-only while `is_modifiable` is false).
///
/// NOTE: ITS-REST 1.1.0 enumerates no status code for a write to a
/// non-modifiable EHR, so `409 Conflict` is used (RFC 9110 §15.5.10).
///
/// # Errors
/// [`ServiceError::Conflict`] when the EHR is not modifiable.
fn ensure_modifiable(gate: &Gate, ehr_id: EhrId) -> Result<(), ServiceError> {
    if gate.is_modifiable == Some(false) {
        return Err(not_modifiable_error(ehr_id));
    }
    Ok(())
}
