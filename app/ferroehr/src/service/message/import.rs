// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! EHR-Extract import (`import_ehr` / `import_ehr_extract`), the inverse of export:
//! each received `X_VERSIONED_*`'s `ORIGINAL_VERSION`s are replayed into the local
//! store as `IMPORTED_VERSION`s.
//!
//! Spec: RM common
//! `master06-change_control_package.adoc` §Copying / §Distributed Versioning
//! (`IMPORTED_VERSION`, Cases 1/2/3, `creating_system_id`, local commit-time
//! rule) and its `org.openehr.rm.common.imported_version.adoc` class table; the
//! demographics-chapter routing follows
//! `docs/specs/openehr/RM/docs/ehr_extract/master09-semantics.adoc` §Creation
//! Semantics.
//!
//! This module owns the parse and dispatch: turning a received `EXTRACT` into
//! the [`ImportContainer`] sets and choosing clone against append. The
//! `IMPORTED_VERSION` replay lives in the change-control engine
//! ([`crate::versioning::import::commit_import`] /
//! [`crate::versioning::import_parties::commit_demographic_import`]), which records the
//! local act of committal at `249|creation|` while preserving each wrapped
//! original's identity, `commit_audit`, lifecycle, data, signature and
//! attestations verbatim (master06 §Copying: "the `ORIGINAL_VERSION` instance is
//! never modified").
//!
//! `import_ehr` clones a whole EHR into an empty target (a caller-fixed id, else
//! the source EHR id reused — master06 §Copying Case 1; RM ehr §"EHR Identifier
//! Allocation"); `import_ehr_extract` lands versioned objects into an existing
//! EHR (Cases 2 and 3).
//!
//! NOTE: imported COMPOSITION content is stored verbatim without re-linking its
//! operational template (`version.template_id` stays NULL) or re-running
//! WebTemplate and RM validation, so the OPT must already be provisioned in the
//! target through the DEFINITION API (master06 §Copying, the rule the admin
//! dump/load path follows too).
//!
//! What a commit would have refused or could not check is found beside the
//! replay and kept with the version as a notice, and the answer counts it
//! (`import_beside`, #8335). It never refuses the import.
//!
//! Re-validation on import is nowhere required (adjudicated on #2988):
//! master06 §The Copy Operation keeps the wrapped original "a faithful copy of
//! its original", `commit_imported_version` is the only `VERSIONED_OBJECT`
//! commit function with no `Pre` clause, and BASE
//! `master10-archetypes.adoc` §Validation during Data Capture makes archetype
//! validation in an import service a "can", never a must.
//!
//! An imported EHR is a full local EHR: the promoted `ehr` columns are re-derived
//! from the landed `EHR_STATUS`
//! ([`crate::service::FerroEhrService::resync_promoted_columns`]), so the clone
//! is found by the subject lookup (`get_ehrs_for_subject`) and
//! bound by the one-EHR-per-subject rule (RM ehr master04 §EHR Status) exactly
//! like a created EHR, which makes importing a clone of an already-held subject a
//! conflict. Where the extract carries no `EHR_ACCESS`, the whole-EHR clone
//! completes the mandatory 1..1 `EHR.ehr_access` (RM ehr `ehr.adoc`
//! `Ehr_access_valid`; master04 §EHR Creation) with the local default
//! ([`crate::service::FerroEhrService::commit_default_ehr_access`]).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::party_binding::grants::operation::Operation;
use crate::service::FerroEhrService;
use crate::service::ehr::access_settings::check_written_settings;
use crate::service::ehr::create_commit::id_taken;
use crate::service::ehr::scope::ScopeJudge;
use crate::service::message::import_check::Imported;
use crate::service::message::import_containers::push_version;
use crate::service::message::received::Received;
use crate::storage::ehr_repo;
use crate::versioning::Kind;
use crate::versioning::audit::{change_type, change_type_code};
use crate::versioning::coded::{CHANGE_TYPE, Coded, LIFECYCLE_STATE, unwritable};
use crate::versioning::import::{ImportContainer, ImportVersion, commit_import};
use crate::versioning::import_parties::commit_demographic_import;
use crate::versioning::lifecycle;
use crate::versioning::lifecycle::lifecycle_state_code;
use crate::versioning::notice::ImportNotices;
use crate::versioning::object_version_id::{
    VersionIdError, parse_merge_inputs, parse_object_version_id,
};
use openehr_base::prelude::ObjectRef;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use openehr_rm::v1_2::ehr_extract::common::extract_chapter::ExtractChapter;

impl FerroEhrService {
    /// `import_ehr(an_ehr_id[0..1], an_extract)` — clone a whole EHR into an
    /// empty target (master06 §Copying Case 1). The target id is the caller's
    /// fixed id (the same patient in another EHR system), else the
    /// source EHR id reused (master06 §Copying Case 1: the newly created EHR
    /// re-uses the source EHR identifier; RM ehr §"EHR Identifier Allocation").
    /// A completed import is audited for non-repudiation (inbound →
    /// `EventActionCode::Create`).
    ///
    /// Returns the id of the EHR the clone landed under, the caller's fixed id
    /// or the source id the extract carried, and the count of what no template
    /// checked.
    ///
    /// # Errors
    /// - `precondition_violation` (`400`) — the extract carries no `EHR_STATUS`
    ///   versioned object, carries duplicate singleton containers, names no
    ///   source EHR id when `an_ehr_id` is absent, or any content item /
    ///   `ORIGINAL_VERSION` is malformed (see the parse errors in this module).
    /// - `ehr_create_fail_duplicate_id` — an EHR with the target id already
    ///   exists (`import_ehr` requires an empty target), or was erased here.
    /// - `Conflict` (`409`) — the imported `EHR_STATUS` names a subject another
    ///   EHR in this repository already holds (one EHR per subject — RM ehr
    ///   master04 §EHR Status).
    /// - [`ServiceError::ScopeRefused`] (`403`) — the extract carries parties and
    ///   `scope` does not reach the demographic store.
    /// - The refusal of a party the store does not hold, as its own route
    ///   answers it (`commit_demographic_import`).
    /// - `exception` — a database/replay fault mid-transaction (rolled back).
    pub async fn import_ehr(
        &self,
        an_ehr_id: Option<EhrId>,
        an_extract: impl Into<Received> + Send,
        scope: &dyn ScopeJudge,
    ) -> Result<Imported, ServiceError> {
        let an_extract: Received = an_extract.into();
        let named = an_ehr_id.or_else(|| source_ehr_id(an_extract.extract()).ok());
        match (
            Box::pin(self.cloned_ehr(an_ehr_id, &an_extract, scope)).await,
            named,
        ) {
            (Err(refused), Some(ehr_id)) => Err(self.id_refused(ehr_id, refused).await),
            (answered, _) => answered,
        }
    }

    /// Imports the EHR of `an_extract` for [`Self::import_ehr`].
    ///
    /// # Errors
    /// As [`Self::import_ehr`].
    async fn cloned_ehr(
        &self,
        an_ehr_id: Option<EhrId>,
        an_extract: &Received,
        scope: &dyn ScopeJudge,
    ) -> Result<Imported, ServiceError> {
        let (containers, parties) = self
            .admitted(an_extract, Operation::ImportEhr, scope)
            .await?;
        self.check_imported_episodes(&containers, &parties, None)
            .await?;
        super::import_policy::require_ehr_status(&containers)?;

        let ehr_id = match an_ehr_id {
            Some(id) => id,
            None => source_ehr_id(an_extract.extract())?,
        };
        let checking = self.check_beside(&containers).await?;

        let audit = self.audit(change_type::CREATION, "EHR Extract import");
        let signing = self.signing_ctx();
        if !parties.is_empty() {
            // The parties commit on their own, so a refusal by the id leaves none behind.
            super::import_policy::free_target(&mut *acquire(&self.pool).await?, ehr_id).await?;
            self.import_parties(&signing, &audit, parties)
                .await
                .map_err(ServiceError::flattened)?;
        }

        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(ServiceError::from)?;
        // Into an *empty* target: a duplicate EHR id is
        // `ehr_create_fail_duplicate_id`. The EHR is created locally, so its
        // immutable `system_id` is ours (master06 §Distributed Versioning — the
        // committing system is the local one).
        // NOTE: no openEHR spec governs the storage SQL — our own design: the
        // clone-target EHR row is inserted here (master06 §Copying Case-1)
        // rather than through the EHR create, which would mint a fresh EHR_STATUS.
        if !ehr_repo::insert_bare_ehr(&mut tx, ehr_id, &self.effective_system_id()).await? {
            return Err(id_taken(ehr_id));
        }
        super::import_policy::never_erased(&mut tx, ehr_id).await?;
        let touches_ehr_access = containers.iter().any(|c| c.kind == Kind::EhrAccess);
        let landed: Vec<VoId> = containers.iter().map(|c| c.vo_id).collect();
        commit_import(&mut tx, &signing, &self.privacy, ehr_id, &audit, containers)
            .await
            .map_err(ServiceError::flattened)?;
        // An EHR is created as "a root EHR object, an EHR Status object, and an
        // EHR Access object" (RM ehr master04 §EHR Creation) and `EHR.ehr_access`
        // is 1..1 (`ehr.adoc` invariant `Ehr_access_valid`). An extract that
        // carried no EHR_ACCESS therefore leaves the clone incomplete — commit
        // the local default in this same transaction.
        if !touches_ehr_access {
            self.commit_default_ehr_access(&mut tx, ehr_id, "EHR Extract import: default access")
                .await
                .map_err(ServiceError::flattened)?;
        }
        // The clone landed the EHR_STATUS directly, bypassing the service's
        // sync hook, so the promoted `ehr` columns — subject, `is_queryable`,
        // `is_modifiable` — are re-derived from the stored current status (RM
        // ehr master04 §EHR Status / §EHR Active Status).
        self.resync_promoted_columns(&mut tx, ehr_id).await?;
        // An imported EHR_ACCESS version changes the EHR's access policy (RM ehr
        // master04 §EHR Access), so its settings are projected and every copy dropped.
        if touches_ehr_access {
            crate::service::ehr::access_projection::project_current(&mut tx, ehr_id).await?;
        }
        let notices = checking.recorded(&mut tx).await?;
        let records = self.import_record(&mut tx, ehr_id, &landed).await;
        self.commit_act_recorded(tx, records).await?;
        // NOTE: our own design (#5879), the connection goes back before the next read, which
        // would otherwise wait for a second one while every connection is held so.
        drop(conn);
        self.invalidate_ehr_access(ehr_id).await;
        Ok(Imported { ehr_id, notices })
    }

    /// `import_ehr_extract(an_ehr_id, an_extract)` — land versioned objects
    /// into an existing EHR (master06 §Copying Cases 2/3). A completed import
    /// is audited for non-repudiation (inbound → `EventActionCode::Create`).
    ///
    /// The import transaction locks the EHR row before it checks the singleton
    /// containers and holds it to commit, so a concurrent import into the same
    /// EHR waits and is then judged against what this one landed. An import that
    /// carries parties is judged before they land too, so a refusal leaves none
    /// behind. The row lock
    /// comes before the per-object locks, the order the CONTRIBUTION path takes
    /// them in.
    ///
    /// # Errors
    /// - `ehr_id_does_not_exist` — no EHR with `an_ehr_id`.
    /// - `precondition_violation` (`400`) — duplicate singleton containers, or
    ///   any malformed content item / `ORIGINAL_VERSION` (see the parse errors
    ///   in this module).
    /// - `Forbidden` (`403`) — the import would change the settings of the
    ///   EHR's `EHR_ACCESS`, or its subject while they hold exclusions or a
    ///   marking, for a caller who may not (`access_controller`).
    /// - `Conflict` (`409`) — the EHR already holds an `EHR_STATUS`/`EHR_ACCESS`
    ///   under a different object id (an EHR holds at most one of each; RM ehr,
    ///   EHR class 1..1), or an imported `EHR_STATUS` names a subject another
    ///   EHR already holds (one EHR per subject — RM ehr master04 §EHR Status).
    /// - [`ServiceError::ScopeRefused`] (`403`) — `scope` does not cover what a
    ///   container does to the EHR, or the extract carries parties and it does not
    ///   reach the demographic store.
    /// - The refusal a commit of one of the versions into the EHR would meet
    ///   (`import_commit_rules::judge_into`).
    /// - The refusal of a party the store does not hold, as its own route
    ///   answers it (`commit_demographic_import`).
    /// - `exception` — a database/replay fault mid-transaction (rolled back).
    pub async fn import_ehr_extract(
        &self,
        an_ehr_id: EhrId,
        an_extract: impl Into<Received> + Send,
        scope: &dyn ScopeJudge,
    ) -> Result<ImportNotices, ServiceError> {
        let an_extract: Received = an_extract.into();
        self.admit_import_target(an_ehr_id).await?;
        let (containers, parties) = self
            .admitted(&an_extract, Operation::ImportEhrExtract, scope)
            .await?;
        self.check_imported_episodes(&containers, &parties, Some(an_ehr_id))
            .await?;
        let checking = self.check_beside(&containers).await?;

        let audit = self.audit(change_type::CREATION, "EHR Extract import");
        let signing = self.signing_ctx();
        if !parties.is_empty() {
            // NOTE: our own design (#5879), the parties commit on their own, so the import is
            // judged once before them and gives its connection back, and again as it lands.
            let mut conn = acquire(&self.pool).await?;
            let mut tx = sqlx::Connection::begin(&mut *conn)
                .await
                .map_err(ServiceError::from)?;
            super::import_commit_rules::judge_into(&mut tx, an_ehr_id, &containers, scope).await?;
            tx.rollback().await.map_err(ServiceError::from)?;
            drop(conn);
            self.import_parties(&signing, &audit, parties)
                .await
                .map_err(ServiceError::flattened)?;
        }

        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(ServiceError::from)?;
        super::import_commit_rules::judge_into(&mut tx, an_ehr_id, &containers, scope).await?;

        let touches_ehr_access = containers.iter().any(|c| c.kind == Kind::EhrAccess);
        let landed: Vec<VoId> = containers.iter().map(|c| c.vo_id).collect();
        let kept = if touches_ehr_access {
            self.kept_settings(&mut tx, an_ehr_id, &landed).await?
        } else {
            None
        };
        let named = if containers.iter().any(|c| c.kind == Kind::EhrStatus) {
            Some(self.named_subject(&mut tx, an_ehr_id).await?)
        } else {
            None
        };
        commit_import(
            &mut tx,
            &signing,
            &self.privacy,
            an_ehr_id,
            &audit,
            containers,
        )
        .await
        .map_err(ServiceError::flattened)?;
        // An imported EHR_STATUS version can change the current status, subject
        // included (Copying Case 3 append), so the promoted `ehr` columns are
        // re-derived from it (RM ehr master04 §EHR Status / §EHR Active Status).
        let subject = self.resync_promoted_columns(&mut tx, an_ehr_id).await?;
        if let Some(named) = named {
            self.check_subject_writer(&mut tx, an_ehr_id, named.as_ref(), subject.as_ref())
                .await?;
        }
        // An imported EHR_ACCESS version changes the EHR's access policy (RM ehr
        // master04 §EHR Access), so its settings are projected and every copy dropped.
        if touches_ehr_access {
            let current =
                crate::service::ehr::access_projection::project_current(&mut tx, an_ehr_id).await?;
            // NOTE: draft access control, Exchange, an extract changes the exclusions and the
            // marking an EHR holds only for the controller, the rest for who may write it.
            if let Some(kept) = kept {
                kept.unchanged_by(current.as_ref())?;
            }
        }
        let notices = checking.recorded(&mut tx).await?;
        let records = self.import_record(&mut tx, an_ehr_id, &landed).await;
        self.commit_act_recorded(tx, records).await?;
        // NOTE: our own design (#5879), the connection goes back before the next read, as above.
        drop(conn);
        if touches_ehr_access {
            self.invalidate_ehr_access(an_ehr_id).await;
        }
        Ok(notices)
    }

    /// Replay the extract's demographics chapter into the demographic domain,
    /// in a transaction of its own.
    ///
    /// The two domains are separate schemas behind separate pools, so the
    /// parties commit first, on their own. A container already held is skipped,
    /// so a clinical failure afterwards leaves only unreferenced parties and a
    /// retry of the whole import completes.
    ///
    /// # Errors
    /// Whatever [`commit_demographic_import`] rejects, plus a database fault
    /// opening or committing the demographic transaction.
    async fn import_parties(
        &self,
        signing: &crate::versioning::SigningCtx<'_>,
        audit: &crate::versioning::audit::AuditInput,
        parties: Vec<ImportContainer>,
    ) -> Result<(), ServiceError> {
        if parties.is_empty() {
            return Ok(());
        }
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await?;
        commit_demographic_import(&mut tx, signing, &self.privacy, audit, parties).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(())
    }
}

/// Reverse of the export `X_VERSIONED_*` mapping: the versioned-object [`Kind`]
/// a wrapper carries, for the EHR-scoped kinds an import replays.
/// (`X_VERSIONED_PARTY` demographics-chapter content is routed to the
/// demographic repository before this dispatch; a bare `X_VERSIONED_OBJECT`
/// wrapper is not importable — master05 class tables.)
fn kind_from_x_versioned(xtype: &str) -> Option<Kind> {
    match xtype {
        "X_VERSIONED_COMPOSITION" => Some(Kind::Composition),
        "X_VERSIONED_EHR_STATUS" => Some(Kind::EhrStatus),
        "X_VERSIONED_EHR_ACCESS" => Some(Kind::EhrAccess),
        "X_VERSIONED_FOLDER" => Some(Kind::Folder),
        _ => None,
    }
}

/// The source EHR id an `import_ehr` clone reuses when no fixed id is given:
/// the `ehr_id` of the manifest entity the extract's entity chapter is keyed
/// by, or of the manifest's one entity when the content sits in a plain
/// chapter (master06 §Copying Case 1; `extract_entity_chapter.adoc`).
pub(super) fn source_ehr_id(extract: &Extract) -> Result<EhrId, ServiceError> {
    let entities = extract
        .specification
        .as_ref()
        .map_or(&[][..], |s| &*s.manifest.entities);
    let key = extract
        .chapters
        .iter()
        .flatten()
        .find_map(|chapter| match chapter {
            ExtractChapter::ExtractEntityChapter(entity) => Some(&entity.extract_id_key),
            ExtractChapter::ExtractChapter(_) => None,
        });
    let entity = match (key, entities) {
        (Some(key), _) => entities.iter().find(|e| &e.extract_id_key == key),
        (None, [only]) => Some(only),
        (None, _) => None,
    };
    let raw = entity.and_then(|e| e.ehr_id.as_deref()).ok_or_else(|| {
        ServiceError::precondition(
            "import_ehr without a fixed ehr_id requires the extract's EXTRACT_SPEC manifest \
             to name the source EHR id of its entity chapter",
        )
    })?;
    #[expect(
        clippy::map_err_ignore,
        reason = "the mapped error already echoes the rejected token; the \
                  discarded `uuid::Error` adds only its own wording, which \
                  is not part of the wire contract"
    )]
    raw.parse()
        .map_err(|_| ServiceError::precondition(format!("source ehr_id {raw:?} is not a UUID")))
}

/// Parse a received `EXTRACT` into the sets of versioned objects to import,
/// grouped by cloned `vo_id` (the received `uid.object_id()` — master06
/// §Copying): the EHR-owned containers plus any demographics-chapter parties
/// (`X_VERSIONED_PARTY`, landed into the demographic repository). Each content
/// item's `X_VERSIONED_*` wrapper contributes its `ORIGINAL_VERSION`s to one
/// [`ImportContainer`]; branch / multi-system version trees are first-class
/// (master06 §Distributed Versioning).
///
/// An import lands in one EHR, so an extract carrying the chapters of more
/// than one entity (`master04-common_package.adoc` §The Manifest) is refused.
pub(super) fn parse_import_containers(
    received: &Received,
) -> Result<(Vec<ImportContainer>, Vec<ImportContainer>), ServiceError> {
    let entity_chapters = received
        .extract()
        .chapters
        .iter()
        .flatten()
        .filter(|chapter| matches!(chapter, ExtractChapter::ExtractEntityChapter(_)))
        .count();
    if entity_chapters > 1 {
        return Err(ServiceError::precondition(format!(
            "an import lands in one EHR; the extract carries {entity_chapters} entity chapters"
        )));
    }
    let value = received.canonical();
    let empty: Vec<Value> = Vec::new();
    let mut by_container: BTreeMap<VoId, ImportContainer> = BTreeMap::new();
    let mut parties: BTreeMap<VoId, ImportContainer> = BTreeMap::new();

    for (chapter_index, chapter) in value
        .get("chapters")
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .enumerate()
    {
        for (item_index, item) in chapter
            .get("items")
            .and_then(Value::as_array)
            .unwrap_or(&empty)
            .iter()
            .enumerate()
        {
            let Some(xver) = content_item_payload(item)? else {
                continue;
            };
            let position = format!("chapters[{chapter_index}]/items[{item_index}]/item");
            let xtype = xver
                .get("_type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // Demographics-chapter parties land in the demographic repository
            // (master09-semantics.adoc §Creation Semantics demographics
            // chapter); each version's PARTY subtype fixes the container kind.
            if xtype == "X_VERSIONED_PARTY" {
                collect_party_versions(xver, &position, &mut parties)?;
                continue;
            }
            let kind = kind_from_x_versioned(xtype).ok_or_else(|| {
                ServiceError::precondition(format!(
                    "cannot import {xtype:?} through the EHR surface (only COMPOSITION / \
                     EHR_STATUS / EHR_ACCESS / FOLDER / demographics-chapter PARTYs)"
                ))
            })?;
            collect_content_versions(xver, kind, &position, &mut by_container)?;
        }
    }
    let containers: Vec<ImportContainer> = by_container.into_values().collect();
    super::import_singletons::reject_duplicate_singleton_containers(&containers)?;
    super::import_singletons::reject_deleted_singletons(&containers)?;
    Ok((containers, parties.into_values().collect()))
}

/// The `X_VERSIONED_*` wrapper one `EXTRACT_CONTENT_ITEM` carries, or `None`
/// for an entry with no versioned content (a masked item, a folder structure
/// entry).
///
/// `EXTRACT_CONTENT_ITEM.Item_validity` is `is_masked xor item /= Void`
/// (`extract_content_item.adoc`): a masked wrapper carries no item, an
/// unmasked one must.
///
/// # Errors
/// [`ServiceError::precondition`] for generic (ISO 13606 / CDA) content — NOTE:
/// `master06-generic_extract_package.adoc` `GENERIC_CONTENT_ITEM` is outside
/// this CDR's import scope — or for either half of an `Item_validity`
/// violation.
fn content_item_payload(item: &Value) -> Result<Option<&Value>, ServiceError> {
    match item.get("_type").and_then(Value::as_str) {
        Some("OPENEHR_CONTENT_ITEM") => {}
        Some("GENERIC_CONTENT_ITEM") => {
            return Err(ServiceError::precondition(
                "generic (ISO 13606 / CDA) content import is not supported",
            ));
        }
        // A folder structure entry carries no versioned content.
        _ => return Ok(None),
    }
    let is_masked = item
        .get("is_masked")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match (item.get("item"), is_masked) {
        // Masked-out content — nothing to import.
        (None, true) => Ok(None),
        (None, false) => Err(ServiceError::precondition(
            "EXTRACT_CONTENT_ITEM carries no item and is not masked \
             (Item_validity: is_masked xor item present)",
        )),
        (Some(_), true) => Err(ServiceError::precondition(
            "EXTRACT_CONTENT_ITEM is masked but carries an item \
             (Item_validity: is_masked xor item present)",
        )),
        (Some(xver), false) => Ok(Some(xver)),
    }
}

/// The received `ORIGINAL_VERSION`s of one `X_VERSIONED_*` wrapper, each with
/// its position in the extract (`<position>/versions[i]`).
fn wrapper_versions<'a>(
    xver: &'a Value,
    position: &'a str,
) -> impl Iterator<Item = (String, &'a Value)> + 'a {
    xver.get("versions")
        .and_then(Value::as_array)
        .map_or_default(Vec::as_slice)
        .iter()
        .enumerate()
        .map(move |(i, ov)| (format!("{position}/versions[{i}]"), ov))
}

/// Names the extract position a received version's refusal belongs to, so an
/// importer can find the defective `ORIGINAL_VERSION` in a large extract.
fn at_position(position: &str, err: ServiceError) -> ServiceError {
    match err {
        ServiceError::BadRequest(mut refusal) => {
            refusal.message = format!("{position}: {}", refusal.message);
            ServiceError::BadRequest(refusal)
        }
        other => other,
    }
}

/// Collects the versions of one `X_VERSIONED_PARTY` wrapper into the
/// demographic containers, keyed by cloned `vo_id`.
///
/// # Errors
/// [`ServiceError::precondition`] when a version's data is not a PARTY subtype,
/// when one `vo_id` arrives under two kinds, and
/// the [`parse_imported_version`] rejections, each naming the version's
/// extract position.
fn collect_party_versions(
    xver: &Value,
    position: &str,
    parties: &mut BTreeMap<VoId, ImportContainer>,
) -> Result<(), ServiceError> {
    for (position, ov) in wrapper_versions(xver, position) {
        let party_type = ov
            .pointer("/data/_type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(kind) = Kind::from_type(party_type).filter(|k| k.is_party()) else {
            return Err(ServiceError::precondition(format!(
                "{position}: X_VERSIONED_PARTY version data must be a PARTY subtype, \
                 got {party_type:?}"
            )));
        };
        let (vo_id, version) = parse_imported_version(ov).map_err(|e| at_position(&position, e))?;
        push_version(parties, (vo_id, kind), version)?;
    }
    Ok(())
}

/// Collects the versions of one EHR-owned `X_VERSIONED_*` wrapper into the
/// content containers, keyed by cloned `vo_id`.
///
/// `creating_system_id` is per VERSION: a copied tree legitimately mixes
/// source-trunk versions with branch modifications made by other systems
/// (master06 §Distributed Versioning).
///
/// # Errors
/// [`ServiceError::precondition`] when one `vo_id` arrives under two kinds, and the
/// [`parse_imported_version`] rejections, each naming the version's extract
/// position.
fn collect_content_versions(
    xver: &Value,
    kind: Kind,
    position: &str,
    by_container: &mut BTreeMap<VoId, ImportContainer>,
) -> Result<(), ServiceError> {
    for (position, ov) in wrapper_versions(xver, position) {
        let (vo_id, version) = parse_imported_version(ov).map_err(|e| at_position(&position, e))?;
        if kind == Kind::EhrAccess
            && let Some(settings) = version.data.get("settings").filter(|s| !s.is_null())
        {
            check_written_settings(settings).map_err(|e| at_position(&position, e))?;
        }
        push_version(by_container, (vo_id, kind), version)?;
    }
    Ok(())
}

/// Holds the `text` a received version states beside a code of `coded` to the
/// characters a commit may state there.
///
/// NOTE: RM common master06 §Copying keeps a received version as it is, so a text that
/// openEHR gives another code is taken over; one with a control character cannot be stored.
///
/// # Errors
/// [`ServiceError::precondition`] naming the attribute.
fn storable_text(coded: Coded, text: &str) -> Result<(), ServiceError> {
    if text.chars().any(char::is_control) {
        return Err(ServiceError::precondition(format!(
            "imported {}.value holds a control character",
            coded.path
        )));
    }
    Ok(())
}

/// The wrapped original's `VERSION.commit_audit` (1..1), validated and returned
/// as the canonical fragment to store verbatim — including its concrete class:
/// a version committed elsewhere with an `ATTESTATION` commit audit keeps that
/// class and its own attributes here (RM common master06 §Attestation;
/// §Copying: "the received instance is never modified"), so a re-export renders
/// what was imported.
fn parse_wrapped_commit_audit(ov: &Value) -> Result<Value, ServiceError> {
    let audit = ov.get("commit_audit").ok_or_else(|| {
        ServiceError::precondition("imported ORIGINAL_VERSION has no commit_audit")
    })?;
    let typed = openehr_its::json::from_canonical_value::<AuditDetails>(audit).map_err(|e| {
        ServiceError::bad_request(
            format!(
                "imported commit_audit is not a canonical AUDIT_DETAILS or its ATTESTATION \
                 subtype (RM common master06 §Committal and Audits): {e}"
            ),
            e,
        )
    })?;
    let (system_id, change_type, time_committed) = match &typed {
        AuditDetails::AuditDetails(a) => (&a.system_id, &a.change_type, &a.time_committed),
        AuditDetails::Attestation(a) => (&a.system_id, &a.change_type, &a.time_committed),
    };
    if system_id.is_empty() {
        return Err(ServiceError::precondition(
            "imported commit_audit.system_id is required and non-empty",
        ));
    }
    // AUDIT_DETAILS.Change_type_valid: change_type is coded from the openEHR
    // `audit change type` group (audit_details.adoc §Invariants).
    let change_token = &change_type.defining_code.code_string;
    if change_type_code(change_token).is_none() {
        return Err(ServiceError::precondition(format!(
            "imported commit_audit.change_type {change_token:?} is not an audit_change_type code"
        )));
    }
    storable_text(CHANGE_TYPE, &change_type.value)?;
    if let Some(why) = unwritable(change_type) {
        return Err(ServiceError::precondition(format!(
            "imported commit_audit.change_type {why}"
        )));
    }
    #[expect(
        clippy::map_err_ignore,
        reason = "the mapped error already echoes the rejected token; the \
                  discarded parse error adds only its own wording, which is \
                  not part of the wire contract"
    )]
    let _: jiff::Timestamp = time_committed.value.parse().map_err(|_| {
        ServiceError::precondition(format!(
            "imported commit_audit.time_committed {:?} is not an ISO 8601 instant",
            time_committed.value
        ))
    })?;
    Ok(openehr_its::json::to_canonical_value(&typed))
}

/// Parse one received `ORIGINAL_VERSION` into its cloned `vo_id` and the
/// [`ImportVersion`] to replay — preserving the wrapped original's full 3-part
/// identity (incl. branch `version_tree_id`s), `preceding_version_uid`,
/// `other_input_version_uids`, `contribution`, `commit_audit`, lifecycle, data,
/// signature and attestations verbatim (master06 §Copying: "the
/// `ORIGINAL_VERSION` instance is never modified"; `ehr_extract` master05
/// `X_VERSIONED_OBJECT.versions: List<ORIGINAL_VERSION>`).
fn parse_imported_version(ov: &Value) -> Result<(VoId, ImportVersion), ServiceError> {
    // `X_VERSIONED_OBJECT.versions` is `List<ORIGINAL_VERSION<T>>`
    // (`x_versioned_object.adoc` §Attributes) and master06 §Copying makes the
    // ORIGINAL_VERSION the unit of copying, each receiving system creating its
    // own wrapper — so wrappers never nest.
    match ov.get("_type").and_then(Value::as_str) {
        None | Some("ORIGINAL_VERSION") => {}
        Some(other) => {
            return Err(ServiceError::precondition(format!(
                "X_VERSIONED_OBJECT.versions members must be ORIGINAL_VERSION \
                 (RM ehr_extract master05), got _type {other:?}"
            )));
        }
    }
    let uid = ov
        .pointer("/uid/value")
        .and_then(Value::as_str)
        .ok_or_else(|| ServiceError::precondition("imported ORIGINAL_VERSION has no uid.value"))?;
    let (vo_id, creating_system_id, tree) =
        parse_object_version_id(uid).map_err(VersionIdError::into_argument)?;
    // The imported `ORIGINAL_VERSION.uid.object_id` names a versioned object.
    let vo_id = VoId(vo_id);
    // preceding_version_uid + other_input_version_uids preserved verbatim
    // (master06 §Copying / §Version Merging).
    let preceding_version_uid = ov
        .pointer("/preceding_version_uid/value")
        .and_then(Value::as_str)
        .map(str::to_owned);
    // An entry that is no OBJECT_VERSION_ID refuses the import, the rule the
    // CONTRIBUTION path applies (RM common `original_version`:
    // `Other_input_version_uids_valid`; master06 §Version Merging).
    let other_input_version_uids = ov
        .get("other_input_version_uids")
        .map_or(Ok(Vec::new()), parse_merge_inputs)?;

    // VERSION.contribution (1..1) — the SOURCE system's CONTRIBUTION reference,
    // kept verbatim: master06 §Committal and Audits puts "the knowledge of the
    // original Contribution and committal" inside the wrapped ORIGINAL_VERSION,
    // while the local import CONTRIBUTION is recorded on the IMPORTED_VERSION
    // wrapper the change-control engine builds around it.
    let contribution = ov.get("contribution").cloned().ok_or_else(|| {
        ServiceError::precondition(
            "imported ORIGINAL_VERSION has no contribution (VERSION.contribution 1..1)",
        )
    })?;
    if openehr_its::json::from_canonical_value::<ObjectRef>(&contribution).is_err() {
        return Err(ServiceError::precondition(
            "imported ORIGINAL_VERSION.contribution is not a canonical OBJECT_REF \
             (RM common version.adoc §Attributes)",
        ));
    }

    let commit_audit = parse_wrapped_commit_audit(ov)?;

    // lifecycle_state (ORIGINAL_VERSION.lifecycle_state) resolved to its code.
    let lifecycle_text = ov.pointer("/lifecycle_state/value").and_then(Value::as_str);
    let lifecycle_token = ov
        .pointer("/lifecycle_state/defining_code/code_string")
        .and_then(Value::as_str)
        .or(lifecycle_text)
        .ok_or_else(|| {
            ServiceError::precondition(
                "imported ORIGINAL_VERSION has no lifecycle_state \
                 (ORIGINAL_VERSION.lifecycle_state 1..1, RM common original_version.adoc)",
            )
        })?;
    let lifecycle_state = lifecycle_state_code(lifecycle_token).ok_or_else(|| {
        ServiceError::precondition(format!(
            "imported lifecycle_state {lifecycle_token:?} is not a version_lifecycle_state code"
        ))
    })?;
    storable_text(LIFECYCLE_STATE, lifecycle_text.unwrap_or_default())?;
    let lifecycle_state_text = crate::versioning::coded::received_state(ov, &lifecycle_state)?;

    // data: Void (absent/null) exactly for a 523|deleted| version (master06
    // §Logical Deletion).
    let data = ov
        .get("data")
        .cloned()
        .filter(|d| !d.is_null())
        .unwrap_or(Value::Null);
    let deleted = lifecycle_state == lifecycle::state::DELETED;
    if deleted && !data.is_null() {
        return Err(ServiceError::precondition(
            "imported 523|deleted| version must not carry data (data is Void)",
        ));
    }
    if !deleted && data.is_null() {
        return Err(ServiceError::precondition(
            "imported non-deleted ORIGINAL_VERSION requires data",
        ));
    }

    let signature = ov
        .get("signature")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let attestations = ov
        .get("attestations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    Ok((
        vo_id,
        ImportVersion {
            tree,
            creating_system_id,
            preceding_version_uid,
            other_input_version_uids,
            lifecycle_state_text,
            lifecycle_state,
            contribution,
            commit_audit,
            data: Arc::new(data),
            signature,
            attestations,
        },
    ))
}

#[cfg(test)]
mod tests;
