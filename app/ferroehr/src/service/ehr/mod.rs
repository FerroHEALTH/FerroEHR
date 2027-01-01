// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHR service (`service/ehr/`), behind the ITS-REST EHR API.
//!
//! Layout, one file per concern (arch-overview
//! `master06-design_of_the_ehr.adoc`):
//!
//! - `service`      — EHR create/get, the EHR summary, subject lookup,
//!   folder-hierarchy reads.
//! - `status`       — the `EHR_STATUS` reads + the five discrete mutators +
//!   the `is_modifiable` write guard.
//! - `subject`      — whom a record is about, with the subject's card.
//! - `directory`    — the DIRECTORY FOLDER surface.
//! - `composition`  — COMPOSITION commit and retrieval.
//! - `contributions` — CONTRIBUTION commit and retrieval.
//! - `access`       — the `EHR_ACCESS` top-level structure (arch-overview
//!   master06 §`EHR_ACCESS`) + the spec-silent per-EHR copy of its settings.
//! - `access_projection` — the settings, directives and labels each commit
//!   of an `EHR_ACCESS` version projects.
//! - `validation`   — the commit-validation choke point for every EHR-owned
//!   kind (`EHR_STATUS` / `EHR_ACCESS` / FOLDER / COMPOSITION) + the
//!   `VERSIONED_COMPOSITION` cross-version invariants.
//! - `meta` — the shared version-metadata helpers.
//! - `tags`         — `ITEM_TAG` (ITS-REST experimental extension).
//!
//! The versioned-object mechanics are delegated to [`crate::versioning`]
//! (change control, RM common master06) and [`crate::storage`] (row I/O — no
//! openEHR spec governs the SQL).
//!
//! The CONTRIBUTION commit (`crate::service::contribution`) calls
//! this chapter and storage directly: the EHR-existence gate is
//! `storage::ehr_repo::require_ehr`, `current_vo` and `invalidate_ehr_access`
//! are `FerroEhrService` methods here, and in the commit
//! transaction it runs `FerroEhrService::sync_ehr_subject` (`EHR_STATUS`
//! commit), the same function the direct create and update paths run inline. SQL row I/O is a storage seam
//! ([`crate::storage::ehr_repo`] / [`crate::storage::version_repo`]); no openEHR
//! spec governs the schema — our own design.

mod accept;
pub(in crate::service) mod access;
pub(in crate::service) mod access_cache;
pub(in crate::service) mod access_controller;
pub mod access_coverage;
pub mod access_exclusions;
pub mod barred_templates;
pub mod care_projection;
mod composition;
mod composition_notices;
pub mod composition_read;
mod composition_write;
mod contributions;
mod create_commit;
pub(in crate::service) mod created;
mod directory;
mod directory_commit;
pub mod doubt;
mod episodes;
pub(in crate::service) mod folder_refs;
mod head_archetypes;
pub(in crate::service) mod kind_rules;
mod latest_heads;
pub(in crate::service) mod meta;
mod named_objects;
pub mod object;
mod opens;
pub mod opt_out_override;
pub mod read_ahead;
pub mod rendered;
pub mod scope;
pub(crate) mod service;
mod stated_templates;
pub(in crate::service) mod status;
pub mod subject;
pub mod tags;
pub(crate) mod validation;
pub(crate) mod version_copy;

pub(in crate::service) mod access_codes;
pub mod access_judge;
pub(in crate::service) mod access_parties;
pub mod access_projection;
pub mod access_rule;
pub mod access_settings;
pub mod access_view;

use openehr_base::v1_3::base_types::identification::lexical::composite_ids_equal;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::service::response::ResourceMeta;

/// The committed version's full [`ResourceMeta`] (version uid + commit
/// time), for write paths whose wire response carries `ETag` **and**
/// `Last-Modified` (ITS-REST overview §"`ETag` and Last-Modified": both
/// SHOULD accompany versioned resources).
fn committed_meta(
    resp: crate::service::response::ServiceResponse,
) -> Result<ResourceMeta, ServiceError> {
    resp.meta
        .ok_or_else(|| ServiceError::fault("write produced no version metadata"))
}

/// Verify a version-addressed READ returned the VERSION the caller named:
/// the addressed `OBJECT_VERSION_ID` must equal the served version's full
/// three-part identity — `object_id :: creating_system_id ::
/// version_tree_id` (ITS-REST overview `Resources.md` §Identifier types:
/// the `version_uid` "uniquely identifies a VERSION") — compared
/// case-insensitively — the shared composite-identifier rule
/// ([`composite_ids_equal`], BASE `base_types` master05 §"Composite Identifiers
/// and Case"). A tree-id-only fetch would satisfy a fabricated
/// `creating_system_id`; that names no VERSION in this repository → 404.
fn ensure_addressed_version(
    addressed: &openehr_base::prelude::ObjectVersionId,
    served_uid: &str,
) -> Result<(), ServiceError> {
    if composite_ids_equal(served_uid, addressed.value()) {
        Ok(())
    } else {
        Err(ServiceError::not_found(
            Missing::ObjectVersion,
            format!("version {}", addressed.value()),
        ))
    }
}
