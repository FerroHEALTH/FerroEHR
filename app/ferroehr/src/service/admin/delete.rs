// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Physical deletion (`physical_ehr_delete` / `physical_party_delete` + the
//! `admin_ehr_delete_all` bulk extension).
//!
//! Spec: ITS-REST `operations/admin_ehr_delete.yaml`; an unknown EHR is
//! `ehr_id_does_not_exist`, and a party goes with its relationships, an unknown
//! one `party_id_does_not_exist`. Behaviour is anchored by the CNF Robot prior art
//! (`I_ADMIN_SERVICE/001-EHR.robot` + `admin_keywords.robot`): a physical,
//! cascading delete after which every backing table returns to its pre-EHR
//! baseline count. No openEHR spec governs the cascade SQL / FK graph — our own
//! design over the greenfield schema.

#![cfg_attr(
    feature = "multimedia",
    expect(
        clippy::disallowed_types,
        reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose \
                  over verbatim stored content (RM common master06 §Copying); the Value sites \
                  are multimedia-gated, so the expectation exists only where it is fulfilled"
    )
)]

#[cfg(feature = "multimedia")]
use ferroehr_ext::multimedia::blob::BlobKey;
use sqlx::PgConnection;
#[cfg(feature = "multimedia")]
use tracing::Instrument as _;

use crate::error::ServiceError;
use crate::error::refusal::{Clash, Missing, Refusal};
#[cfg(feature = "multimedia")]
use crate::extensions::multimedia::sweep;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::demographic::identity_feed::apply::APPLY_LOCK;
#[cfg(feature = "multimedia")]
use crate::storage::blob_ref;
use crate::storage::error::StorageError;
use crate::storage::moved_documents::{self, Moved};
use crate::storage::version_repo::commit::advisory_lock;
use crate::storage::{erasure, template_repo, version_repo};
use crate::system_log::event::{AuditEvent, EventActionCode};

/// The register the access record of a document names whose content was erased in the
/// record it was moved from (#8711).
const MOVED: &str = "moved-document-erase";
/// The same where that record is not modifiable: RM ehr master04 §EHR Active Status closes
/// the contents of such an EHR to changes, and an administrator's physical deletion, which
/// no openEHR spec governs, is none.
const MOVED_FROM_INACTIVE: &str = "moved-document-erase-in-inactive-ehr";

/// What an erasure the database cancelled answers. It is one transaction, so sent again it
/// takes as long again.
const CANCELLED: &str = "the database cancelled the erasure, whose transaction was rolled back; \
     where it ran longer than database.statement_timeout, raise that and server.request_timeout \
     before it is sent again";

/// What an erasure `error` stopped answers: where a stored row still names what
/// was to go, which one, by its table alone. The erasure is one transaction, so
/// nothing of the record went.
///
/// NOTE: our own design; GDPR Art. 12(4) has the controller say why a request is not
/// acted on, so the operator is told, and a constraint stays in the log.
fn held_back(error: StorageError) -> ServiceError {
    if let StorageError::Database(sqlx::Error::Database(refused)) = &error
        && refused.code().as_deref() == Some("57014")
    {
        tracing::error!("the database cancelled an erasure");
        return ServiceError::overloaded(CANCELLED, error);
    }
    let holder = match &error {
        StorageError::Database(sqlx::Error::Database(refused))
            if matches!(refused.code().as_deref(), Some("23503" | "23001")) =>
        {
            tracing::error!(
                constraint = ?refused.constraint(),
                table = ?refused.table(),
                "a stored row holds an erasure back"
            );
            refused
                .table()
                .map(|table| format!("a row of the table {table}"))
        }
        StorageError::DanglingReference(what) => {
            tracing::error!(what, "a stored row holds an erasure back");
            Some(format!(
                "a version or CONTRIBUTION that stays and names the same {what}"
            ))
        }
        _ => None,
    };
    let Some(holder) = holder else {
        return error.into();
    };
    let message = format!(
        "the erasure was rolled back and removed nothing: {holder} still refers to what it was to \
         remove; this is a fault of the server, so report it with this message"
    );
    ServiceError::Conflict(Refusal::new(Clash::State, message).with_source(error))
}

/// What was known of an erased EHR.
#[derive(Debug, Clone, Copy)]
pub(super) struct Erased {
    /// Since when it, or another record of its patient, was in doubt.
    pub(super) in_doubt_since: Option<jiff::Timestamp>,
}

/// What an erasure does with a restriction of processing that is in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Restrictions {
    /// It holds the erasure back until somebody lifts it: who asked for it wants the data
    /// kept as they stand (GDPR Art. 18(1)(b) and (c), 18(2)).
    HoldBack,
    /// It was weighed when the EHR was erased, which a replay does again.
    Weighed,
}

/// The `409` of an erasure of `ehr_ids`, one of which is under a restriction of processing.
fn held_in(ehr_ids: &[EhrId]) -> ServiceError {
    let of = match ehr_ids {
        [ehr] => format!("the EHR {ehr}"),
        _ => "one of these EHRs".to_owned(),
    };
    ServiceError::conflict(format!(
        "the erasure removed nothing: the processing of {of}, or of an object in it, is \
         restricted. {LIFT}"
    ))
}

/// `error`, which stopped an erasure of many once `deleted` EHRs were erased.
fn stopped_after(deleted: u64, error: ServiceError) -> ServiceError {
    match error {
        ServiceError::Conflict(mut refusal) if deleted > 0 => {
            let were = if deleted == 1 { "EHR was" } else { "EHRs were" };
            refusal.message = format!(
                "{deleted} {were} erased before one stopped the erasure. Of the batch it is in: {}",
                refusal.message
            );
            ServiceError::Conflict(refusal)
        }
        error => error,
    }
}

/// What the administrator does about a restriction that holds an erasure back.
const LIFT: &str = "Decide with the person who asked for the restriction, lift it with POST \
     admin/restriction/lift, and send the erasure again";

/// The `409` of an erasure whose reach has the document `held`, which was moved from another
/// EHR, or was to be, and is there under a restriction of processing.
///
/// NOTE: GDPR Art. 18(1)(b) and (c), who asked for the restriction may need the data kept,
/// so the controller decides with them first.
fn held_by_a_restriction(held: &Moved) -> ServiceError {
    ServiceError::conflict(format!(
        "the erasure removed nothing: it takes the content of the COMPOSITION {} out of the EHR \
         {} too, {}, and its processing is restricted there. {LIFT}",
        held.vo_id,
        held.ehr_id,
        if held.stands {
            "where it still stands because its move into this EHR stopped half way"
        } else {
            "from which it was moved into this one"
        }
    ))
}

impl FerroEhrService {
    /// Physically delete
    /// one operational template by its wire `template_id` (case-insensitive,
    /// §Composite Identifiers and Case), dropping the `WebTemplate`s built before it.
    ///
    /// NOTE: no openEHR spec governs this operation, the ITS-REST Admin API
    /// defining only EHR deletes — our own design/extension, addressed by the
    /// wire id.
    ///
    /// # Errors
    /// - `versioned_object_does_not_exist` (`404`) — no template with that id.
    /// - `409` (`ServiceError::Conflict`) — the party mapping names the
    ///   template, or a `version` row still references the template (`version.template_id` FK, `clinical/0002_baseline_definitions.sql`);
    ///   a physical delete must never orphan the compositions built on it.
    /// - `exception` — a database fault.
    pub async fn admin_template_delete(&self, template_id: &str) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        // Resolve the stored (case-preserved) id; absent → 404 (§Composite
        // Identifiers and Case: compare case-insensitively).
        let Some(stored) = template_repo::stored_template_id(&mut tx, template_id).await? else {
            return Err(ServiceError::not_found(
                Missing::Template,
                format!("template {template_id}"),
            ));
        };
        // Counted over BOTH storage tiers: `version` is one relation
        // partitioned by tier, so this reaches an archived composition's
        // reference as well as a live one.
        if self.binding.names_template(&stored) {
            return Err(ServiceError::conflict(format!(
                "template '{stored}' is named by [authz.party_binding]; remove it from the party \
                 mapping before deleting it"
            )));
        }
        let refs = template_repo::template_use_count(&mut tx, &stored).await?;
        if refs > 0 {
            return Err(ServiceError::conflict(format!(
                "template '{stored}' is still referenced by {refs} committed version(s); \
                 delete those compositions before deleting the template"
            )));
        }
        template_repo::delete_template(&mut tx, &stored).await?;
        // Deregister the wire address unless a template-kind ADL2 artefact
        // also claims it (`template_ref` is the union of both dialects'
        // addresses; the FK blocks the deregistration if a concurrent commit
        // referenced it after the count above).
        template_repo::release_template_ref(&mut tx, &stored).await?;
        let revision = template_repo::definition_revision(&mut tx).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        self.registered_templates.changed();
        // The delete moved the definition revision, so this replica drops the
        // Web Templates built before it, and every other replica does at its
        // next request (#5948). No openEHR spec governs the cache.
        self.definitions.confirm(revision);
        Ok(())
    }

    /// Physically deletes one EHR and every trace of it.
    ///
    /// The `ehr` row's delete cascades through its versions, nodes and every
    /// table that references it; the `commit_audit` rows, which reference no
    /// `ehr`, are read first and deleted after. An erasure tombstone goes into
    /// the outbox in the same transaction (GDPR Art. 19), and the blobs no
    /// surviving version references are removed from the object store. The
    /// access records naming the EHR stay: the logging periods are a legal
    /// obligation (Art. 17(3)(b)). The deletion register keeps the EHR's id,
    /// the instant and the request id, for the existence check.
    ///
    /// It answers since when nobody knows whose a record is that can be of the same patient:
    /// documents of theirs can stand in that one, which this erasure does not reach (#8847).
    ///
    /// NOTE: ITS-REST `operations/admin_ehr_delete.yaml` answers `404` for an
    /// unknown id, so `ehr_id_does_not_exist` maps to `NotFound`.
    ///
    /// # Errors
    /// - `versioned_object_does_not_exist` (`404`) — no EHR with that id
    ///   (`ehr_id_does_not_exist`).
    /// - `conflict` (`409`) — the EHR or an object in it is under a restriction of
    ///   processing, or a document that was moved into this EHR, or was to be, is in the one
    ///   it was moved from.
    /// - `exception` — a database fault mid-transaction (rolled back).
    pub async fn admin_ehr_delete(
        &self,
        ehr_id: EhrId,
    ) -> Result<Option<jiff::Timestamp>, ServiceError> {
        match self.erase_ehr(ehr_id, Restrictions::HoldBack).await? {
            Some(erased) => Ok(erased.in_doubt_since),
            None => Err(ServiceError::not_found(
                Missing::Ehr,
                format!("EHR {ehr_id}"),
            )),
        }
    }

    /// Erases one EHR and answers what was known of it; `None` when the store had none.
    ///
    /// # Errors
    /// - `conflict` (`409`) — as [`Self::admin_ehr_delete`], a restriction only for
    ///   [`Restrictions::HoldBack`].
    /// - `exception` — a database fault mid-transaction (rolled back).
    pub(super) async fn erase_ehr(
        &self,
        ehr_id: EhrId,
        restrictions: Restrictions,
    ) -> Result<Option<Erased>, ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        let (removed, candidate_blobs, records, erased) =
            self.erase_ehrs(&mut tx, &[ehr_id], restrictions).await?;
        if removed.is_empty() {
            // Rolls back: nothing was written, so the audit capture is discarded.
            return Ok(None);
        }
        self.commit_act_recorded(tx, records).await?;
        drop(conn);

        // The EHR and its versions are gone; GC any blob this EHR referenced
        // that no *surviving* version still references (content-addressed dedup
        // means a blob shared with another EHR or a party must be kept).
        self.gc_unreferenced_blobs(candidate_blobs).await;
        Ok(Some(erased))
    }

    /// Erases the content of the document `vo_id` in the record it was moved from, whose
    /// EHR it went to was erased: the journal of withdrawals says so after a restore
    /// (#8711). It was decided when that EHR was erased, so no restriction that stands on
    /// the document in the backup holds it back.
    ///
    /// # Errors
    /// A failure of the store, and [`ServiceError::Unrecorded`].
    pub(super) async fn erase_moved_document(&self, vo_id: VoId) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        let Some(moved) = moved_documents::lock_document(&mut tx, vo_id).await? else {
            return Ok(());
        };
        #[cfg(feature = "multimedia")]
        let blobs = self.party_blob_uris(&mut tx, &[vo_id]).await?;
        #[cfg(feature = "multimedia")]
        let blobs = self.want_blobs(&mut tx, &blobs).await?;
        #[cfg(not(feature = "multimedia"))]
        let blobs: Vec<String> = Vec::new();
        moved_documents::empty_document(&mut tx, &moved).await?;
        let records = self.moved_documents_erased(&mut tx, &[moved]).await?;
        self.commit_act_recorded(tx, records).await?;
        drop(conn);
        self.gc_unreferenced_blobs(blobs).await;
        Ok(())
    }

    /// Tells the change feed of those of `erased` that still stood where they were moved
    /// from, and answers the access record of each.
    ///
    /// The tombstone names the document alone, since one with the `ehr_id` says that the
    /// whole EHR is gone.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the insert fails.
    async fn moved_documents_erased(
        &self,
        tx: &mut PgConnection,
        erased: &[Moved],
    ) -> Result<Vec<AuditEvent>, ServiceError> {
        if self.outbox_written() {
            for document in erased.iter().filter(|document| document.stands) {
                let envelope = serde_json::json!({
                    "event": "erase",
                    "ehr_id": serde_json::Value::Null,
                    "vo_id": document.vo_id.0,
                    "versions": [{
                        "vo_id": document.vo_id.0,
                        "kind": "COMPOSITION",
                        "change_type": "erase",
                    }],
                });
                erasure::write_erase_tombstone(&mut *tx, None, &envelope).await?;
            }
        }
        Ok(erased
            .iter()
            .map(|document| {
                let register = if document.is_modifiable {
                    MOVED
                } else {
                    MOVED_FROM_INACTIVE
                };
                let (ehr_id, vo_id) = (document.ehr_id, Some(document.vo_id));
                self.mark_record(EventActionCode::Delete, ehr_id, vo_id, register)
            })
            .collect())
    }

    /// Physically delete the EHRs `ehr_ids` names, or every EHR for `None`, each with the full erasure reach of
    /// [`Self::admin_ehr_delete`]. Missing ids are skipped (idempotent bulk delete);
    /// the count of EHRs actually deleted is returned.
    ///
    /// NOTE: the idempotent skip-missing semantics + returned count are
    /// our own design (no openEHR spec governs bulk-delete internals); a
    /// partial success is observable at the REST edge.
    ///
    /// Each EHR removed is recorded as its own access, so the deletion shows
    /// in that EHR's access log beside the operation's own record.
    ///
    /// # Errors
    /// - `conflict` (`409`) — restrictions of processing are in force, which are counted over
    ///   all the EHRs first; or as [`Self::admin_ehr_delete`] once it runs, and the message
    ///   says how many EHRs were erased before.
    /// - `exception` — a database fault while deleting.
    /// - `service_overloaded` — the record of a removed EHR could not be written; its chunk is already committed.
    pub async fn admin_ehr_delete_all(
        &self,
        ehr_ids: Option<&[EhrId]>,
    ) -> Result<u64, ServiceError> {
        // Chunking bounds each transaction's lock/WAL footprint on a
        // full-store wipe.
        const CHUNK: usize = 128;
        let targets: Vec<EhrId> = match ehr_ids {
            Some(named) => named.to_vec(),
            None => erasure::all_ehr_ids(&self.pool).await?,
        };
        if let (count, Some(first)) = erasure::restrictions_over(&self.pool, &targets).await? {
            let are = if count == 1 {
                "restriction"
            } else {
                "restrictions"
            };
            return Err(ServiceError::conflict(format!(
                "the erasure removed nothing: {count} {are} of processing in force on these \
                 EHRs, on objects in them or on documents that were moved into them, one in the \
                 EHR {first}. {LIFT}"
            )));
        }
        // Set statements per chunk, not a per-EHR transaction loop; a missing
        // id deletes zero rows, and `DELETE … RETURNING id` counts the EHRs
        // actually removed.
        let mut deleted = 0u64;
        for chunk in targets.chunks(CHUNK) {
            let mut conn = self.recorded_conn(&self.pool).await?;
            let mut tx = conn.begin().await?;
            let erased = self
                .erase_ehrs(&mut tx, chunk, Restrictions::HoldBack)
                .await;
            let (removed, candidate_blobs, mut records, _) =
                erased.map_err(|error| stopped_after(deleted, error))?;
            records.extend(removed.iter().map(|&ehr_id| {
                self.mark_record(EventActionCode::Delete, ehr_id, None, "ehr-delete")
            }));
            self.commit_act_recorded(tx, records).await?;
            drop(conn);
            #[expect(
                clippy::as_conversions,
                reason = "the removed-row count widens exactly: usize is at most 64 bits \
                          on every supported target"
            )]
            let removed_rows = removed.len() as u64;
            deleted += removed_rows;
            self.gc_unreferenced_blobs(candidate_blobs).await;
        }
        Ok(deleted)
    }

    /// Erase `ehr_ids` on `tx`, record the ones that existed in the deletion
    /// register under the request's id, and return them with the URIs of the
    /// blobs of this store their versions referenced, read once no commit on them is
    /// under way and written as wanted, and with the access records of the documents that
    /// were moved into them from an EHR that stays.
    ///
    /// # Errors
    /// [`ServiceError::Conflict`] naming what holds the EHR back, or for a restriction in
    /// one of them or on a document that was moved into it, where it came from, and
    /// [`ServiceError::Storage`] when a statement fails.
    async fn erase_ehrs(
        &self,
        tx: &mut PgConnection,
        ehr_ids: &[EhrId],
        restrictions: Restrictions,
    ) -> Result<(Vec<EhrId>, Vec<String>, Vec<AuditEvent>, Erased), ServiceError> {
        let moved = moved_documents::lock_ehrs(&mut *tx, ehr_ids).await?;
        let none_moved = moved.is_none();
        let moved = moved.unwrap_or_default();
        if restrictions == Restrictions::HoldBack
            && let Some(held) = moved.iter().find(|document| document.restricted)
        {
            return Err(held_by_a_restriction(held));
        }
        let standing = moved.iter().filter(|document| document.stands);
        let standing: Vec<VoId> = standing.map(|document| document.vo_id).collect();
        moved_documents::whole_documents(&mut *tx, &standing).await?;
        #[cfg(feature = "multimedia")]
        let blobs = self.referenced_blob_uris(&mut *tx, ehr_ids).await?;
        // Externalization is compiled out of this build, so no stored version
        // references a blob and there is nothing to collect.
        #[cfg(not(feature = "multimedia"))]
        let blobs: Vec<String> = Vec::new();
        let origin = crate::system_log::access_context::current_origin();
        let deleted = erasure::delete_ehrs(&mut *tx, ehr_ids, origin.request_id.as_deref())
            .await
            .map_err(held_back)?;
        if deleted.restricted && restrictions == Restrictions::HoldBack {
            return Err(held_in(ehr_ids));
        }
        if deleted.moved && none_moved {
            return Err(ServiceError::conflict(
                "the erasure removed nothing: a document was moved into the EHR while it began; \
                 send it again",
            ));
        }
        let erased = Erased {
            in_doubt_since: deleted.in_doubt_since,
        };
        let removed = deleted.ehr_ids;
        erasure::delete_commit_audits(&mut *tx, &deleted.commit_audits)
            .await
            .map_err(held_back)?;
        #[cfg(feature = "multimedia")]
        let blobs = self.want_blobs(&mut *tx, &blobs).await?;
        self.write_erase_tombstones(&mut *tx, &removed).await?;
        let records = self.moved_documents_erased(tx, &moved).await?;
        Ok((removed, blobs, records, erased))
    }

    /// The externalized blob URIs the given EHRs' versions reference, read
    /// from `blob_ref` before the delete removes those rows.
    ///
    /// Read from the `blob_ref` index the write path maintains. Empty when no
    /// object store is reachable, since nothing could then be collected. Our
    /// own extension: no openEHR spec governs multimedia offload.
    ///
    /// NOTE: reachability, not `multimedia.enabled` — a deployment that stopped
    /// externalizing still has blobs to collect, and skipping them here would
    /// orphan every one of them in the bucket.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the read fails.
    #[cfg(feature = "multimedia")]
    async fn referenced_blob_uris(
        &self,
        tx: &mut PgConnection,
        ehr_ids: &[EhrId],
    ) -> Result<Vec<String>, ServiceError> {
        if self.multimedia.is_none() || ehr_ids.is_empty() {
            return Ok(Vec::new());
        }
        Ok(erasure::ehr_blob_uris(tx, ehr_ids).await?)
    }

    /// The externalized blob URIs the given demographic versioned objects
    /// reference.
    ///
    /// Reads inside the caller's transaction, because the rows are about to be
    /// deleted by it: a read on the pool could miss a row the transaction has
    /// already removed, and a blob whose last reference vanished unseen is a
    /// blob nothing will ever collect.
    ///
    /// Our own extension — no openEHR spec governs multimedia offload.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the read fails.
    #[cfg(feature = "multimedia")]
    async fn party_blob_uris(
        &self,
        tx: &mut PgConnection,
        vo_ids: &[VoId],
    ) -> Result<Vec<String>, ServiceError> {
        if self.multimedia.is_none() || vo_ids.is_empty() {
            return Ok(Vec::new());
        }
        Ok(erasure::object_blob_uris(tx, vo_ids).await?)
    }

    /// Those of `candidates` this store minted, which `tx` writes as wanted: once it
    /// is committed they go, by [`Self::gc_unreferenced_blobs`] or a later round.
    ///
    /// A URI another store minted names someone else's bytes, which stay. Our own
    /// extension: no openEHR spec governs multimedia offload.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the write fails.
    #[cfg(feature = "multimedia")]
    pub(super) async fn want_blobs(
        &self,
        tx: &mut PgConnection,
        candidates: &[String],
    ) -> Result<Vec<String>, ServiceError> {
        let Some(engine) = &self.multimedia else {
            return Ok(Vec::new());
        };
        let store = engine.store();
        let uris: Vec<String> = candidates
            .iter()
            .filter(|uri| store.key_from_uri(uri).is_some())
            .cloned()
            .collect();
        blob_ref::want(tx, &uris).await?;
        Ok(uris)
    }

    /// Deletes the blob of each of `uris` no surviving version of either domain references.
    ///
    /// A task of its own does it, which goes on when the request is cut. A failure is
    /// logged and not fatal: the erasure is committed, and the blobs stay wanted until
    /// a later round has them. Our own extension: no openEHR spec governs multimedia
    /// offload.
    #[cfg(feature = "multimedia")]
    pub(super) async fn gc_unreferenced_blobs(&self, uris: Vec<String>) {
        let Some(engine) = &self.multimedia else {
            return;
        };
        let store = engine.store().clone();
        let keys: Vec<BlobKey> = uris
            .iter()
            .filter_map(|uri| store.key_from_uri(uri))
            .collect();
        if keys.is_empty() {
            return;
        }
        let (clinical, party) = (self.pool.clone(), self.demographic_pool.clone());
        let collection = async move {
            if let Err(error) = sweep::delete_unreferenced(&store, (&clinical, &party), &keys).await
            {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "images of an erased record are still in the object store; tried again later"
                );
            }
        };
        let collection = tokio::spawn(collection.in_current_span());
        if let Err(error) = crate::db::acquire::awaiting(collection).await {
            let error: &(dyn std::error::Error + 'static) = &error;
            tracing::error!(
                error,
                "the collection of an erased record's images ended early"
            );
        }
    }

    /// The slim twin: externalization is compiled out, so no blob can exist to
    /// collect.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        reason = "the multimedia twin awaits; callers await unconditionally"
    )]
    pub(super) async fn gc_unreferenced_blobs(&self, _candidates: Vec<String>) {}

    /// Physically delete a
    /// PARTY "along with related Party relationships", in one transaction —
    /// mirroring [`Self::admin_ehr_delete`]'s capture-then-cascade approach.
    ///
    /// The target must be a demographic PARTY root. Every `PARTY_RELATIONSHIP`
    /// whose `source` or `target` references it is deleted with it, with the
    /// contributions and audit rows they orphan; a row shared with a survivor
    /// is kept.
    ///
    /// # Errors
    /// - `versioned_object_does_not_exist` (`404`) — the id names no
    ///   demographic PARTY root (`party_id_does_not_exist`; a
    ///   `PARTY_RELATIONSHIP` or unknown id is also this failure).
    /// - `exception` — a database fault mid-transaction (rolled back).
    pub async fn physical_party_delete(&self, party_id: VoId) -> Result<bool, ServiceError> {
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await?;

        // The locks a commit takes, in its order: that of an applied message of the
        // identity feed, that of each object, and its head.
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await?;
        advisory_lock(&mut tx, party_id).await?;
        erasure::lock_objects(&mut tx, &[party_id]).await?;
        // The target must be a demographic PARTY (ehr-less; any version exists),
        // in either storage tier — an archived party is still deletable.
        let kind = version_repo::tier::demographic_kind(&mut tx, party_id).await?;
        if !kind.as_deref().is_some_and(super::is_party_kind) {
            // `party_id_does_not_exist` → NotFound (→ 404). Rolls back cleanly.
            return Err(ServiceError::not_found(
                Missing::Party,
                format!("party {party_id}"),
            ));
        }

        // Every PARTY_RELATIONSHIP VO referencing the party as source/target, in
        // ANY version, goes with it.
        let mut vo_ids = erasure::relationships_naming(&mut tx, party_id).await?;
        vo_ids.sort_unstable();
        for relationship in &vo_ids {
            advisory_lock(&mut tx, *relationship).await?;
        }
        erasure::lock_objects(&mut tx, &vo_ids).await?;
        vo_ids.push(party_id);

        // Capture the CONTRIBUTION + audit ids these VOs reference before the
        // version delete cascades their node/attestation rows away.
        let contribution_ids = erasure::object_contribution_ids(&mut tx, &vo_ids).await?;
        let commit_audit_ids =
            erasure::object_commit_audit_ids(&mut tx, &vo_ids, &contribution_ids).await?;

        // The blob keys these rows reference, before the delete removes the
        // rows that name them (#3180). `admin_ehr_delete` has always done this; a
        // party physically deleted without it left its blobs in the object
        // store forever, which is both a leak and a delete that did not
        // delete — a blob is content.
        #[cfg(feature = "multimedia")]
        let candidate_blobs = self.party_blob_uris(&mut tx, &vo_ids).await?;
        #[cfg(feature = "multimedia")]
        let candidate_blobs = self.want_blobs(&mut tx, &candidate_blobs).await?;
        // Externalization is compiled out of this build, so no stored node
        // references a blob and there is nothing to collect.
        #[cfg(not(feature = "multimedia"))]
        let candidate_blobs: Vec<String> = Vec::new();

        // Delete the versioned objects — cascades node + vo_attestation, over
        // both tier partitions of the one `version` relation.
        erasure::delete_object_versions(&mut tx, &vo_ids)
            .await
            .map_err(held_back)?;

        // Orphaned CONTRIBUTIONs and audit rows (guarded: keep any still
        // referenced by a surviving version, attestation or contribution).
        erasure::delete_orphan_contributions(&mut tx, &contribution_ids)
            .await
            .map_err(held_back)?;
        erasure::delete_orphan_commit_audits(&mut tx, &commit_audit_ids).await?;

        // The reverse-relationship index rows that name the erased objects, at
        // either end (an erased party is neither a source nor a target), the
        // item tags on them, and their head rows, which carry the archive marker.
        erasure::delete_object_index_rows(&mut tx, &vo_ids)
            .await
            .map_err(held_back)?;
        // Before the binding rows go, which say whose an identifier was.
        let in_doubt: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pmir_question q JOIN pmir_identity i ON i.pix_id = ANY (q.patients) \
                    WHERE i.person_id = ANY ($1) AND q.emptied_at IS NULL \
                      AND (q.state <> 'decided' OR q.holder_pix IS NULL)) AS in_doubt, \
                    pmir_forget($1)",
        )
        .bind(&vo_ids)
        .fetch_one(&mut *tx)
        .await?;
        crate::party_binding::store::erase(&mut tx, &vo_ids).await?;

        self.write_party_erase_tombstone(&mut tx, party_id, kind.as_deref(), &vo_ids)
            .await?;

        self.commit_act_recorded(tx, Vec::new()).await?;
        drop(conn);
        self.erase_fences(&vo_ids).await;

        // The erased PERSON's care goes from the clinical care projection in
        // this flow; should the delete fail, the stamp the erasure wrote keeps
        // every query off the projection until the projector applies it.
        // No openEHR spec governs the projection: our own design (#5699).
        if let Err(error) = self.forget_care(&[party_id.0]).await {
            let cause: &(dyn std::error::Error + 'static) = &error;
            tracing::warn!(
                error = cause,
                "the erased party's care rows were not removed yet"
            );
        }

        // After the commit, so a blob is only collected once nothing can
        // reference it again. The scan covers both domains, so a blob this
        // party shared with a clinical record survives.
        self.gc_unreferenced_blobs(candidate_blobs).await;
        self.settle_doubt_after().await;
        Ok(in_doubt)
    }

    /// Appends one erasure tombstone per erased EHR, inside the transaction that
    /// erased it.
    ///
    /// GDPR Art. 19 (`docs/law/eu/gdpr/text.html`) makes the controller
    /// communicate an erasure "to each recipient to whom the personal data have
    /// been disclosed", and a change-event consumer is one. The row carries the
    /// erased `ehr_id` alone, on the same gate as the commit events, and holds
    /// the outbox lock shared to the commit's end ([`crate::extensions::outbox`]).
    /// No openEHR spec governs eventing: our own extension.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the insert fails.
    async fn write_erase_tombstones(
        &self,
        tx: &mut PgConnection,
        erased: &[EhrId],
    ) -> Result<(), ServiceError> {
        if !self.outbox_written() {
            return Ok(());
        }
        for &ehr_id in erased {
            let envelope = serde_json::json!({
                "event": "erase",
                "ehr_id": ehr_id.0,
                "versions": [{"kind": "EHR", "change_type": "erase"}],
            });
            erasure::write_erase_tombstone(&mut *tx, Some(ehr_id), &envelope).await?;
        }
        Ok(())
    }

    /// Appends the erasure tombstone for one physically deleted party, inside the
    /// transaction that erased it.
    ///
    /// As for [`Self::write_erase_tombstones`], GDPR Art. 19
    /// (`docs/law/eu/gdpr/text.html`) makes the controller tell each recipient,
    /// and a party change-event consumer is one. One row names the party and
    /// every `PARTY_RELATIONSHIP` erased with it, each under its own RM type, and
    /// carries no contribution. No openEHR spec governs eventing: our own
    /// extension.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the insert fails.
    async fn write_party_erase_tombstone(
        &self,
        tx: &mut PgConnection,
        party_id: VoId,
        party_kind: Option<&str>,
        erased: &[VoId],
    ) -> Result<(), ServiceError> {
        if !self.outbox_written() {
            return Ok(());
        }
        let versions: Vec<serde_json::Value> = erased
            .iter()
            .map(|vo_id| {
                let kind = if *vo_id == party_id {
                    party_kind.unwrap_or("PARTY")
                } else {
                    "PARTY_RELATIONSHIP"
                };
                serde_json::json!({
                    "vo_id": vo_id.0,
                    "kind": kind,
                    "change_type": "erase",
                })
            })
            .collect();
        let envelope = serde_json::json!({
            "event": "erase",
            "ehr_id": serde_json::Value::Null,
            "vo_id": party_id.0,
            "versions": versions,
        });
        erasure::write_erase_tombstone(tx, None, &envelope).await?;
        Ok(())
    }
}
