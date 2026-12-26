// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Admin service (`service/admin/`) — the openEHR **Admin component**.
//!
//! Our own design behind the ITS-REST Admin API and our admin extensions.
//!
//! - `delete` — `physical_ehr_delete` / `physical_party_delete`
//!   (+ the `admin_ehr_delete_all` extension): cascade + orphan-audit sweep.
//! - `archive` — `archive_ehrs` / `archive_parties`.
//! - [`marks`] — the legal marks: the restriction register, the research
//!   objection and the retention register; our own extension.
//! - [`access_delay`] — the EHDS Art. 3(3) delay of the person's own access;
//!   our own extension.
//! - [`access_log_erasure`]: the erasure of an access-log entry a law
//!   orders, which replaces it by its tombstone; our own extension.
//! - [`access_repair`] — the controller's commit of an EHR's `EHR_ACCESS`
//!   settings on the person's instruction, its read of their versions, and
//!   the repair of an EHR held closed by settings that do not parse; our own
//!   extension.
//! - [`audit_delivery`]: the delivery of the audit records to the sinks,
//!   their cursors and parked records; our own extension.
//! - [`existence`]: whether an EHR exists, was deleted or is unknown, for
//!   the controller's privacy function; our own extension.
//! - [`patient_list`]: a page of EHRs with each subject's name, date of birth
//!   and sex, and a search of them; our own extension.
//! - [`policy_register`] — the operational-policy admin registers (the audit
//!   category map and the access delay); our own
//!   extension.
//! - [`access_policy`] — the controller's versioned `ACCESS_POLICY`; our own
//!   extension.
//! - `dump_load` — `export_ehrs` / `load_ehrs`.
//! - [`integrity`] — the storage-parity sweep, our own extension: no openEHR
//!   spec governs storage mechanics.
//! - [`types`] — the information classes of the ADMIN group
//!   (`EXPORT_SPEC`, `DUMP_LOAD_FAIL_REPORT`, the format enumerations).
//!
//! `dump_load` reassembles and decomposes version bodies through the storage
//! codec, and `integrity` reassembles every stored version through
//! `node_repo::read_version_canonical_all` to compare it with the materialized
//! `version.body`. `archive` marks EHR and party versioned objects archived
//! and reversibly moves their rows into the spec-silent cold tier
//! ([`crate::storage::version_repo::tier`]); `delete` and `dump_load` reach both
//! tiers, a physical delete and a repository export being whole-repository
//! operations.

mod archive;
mod delete;
pub mod dump_load;

pub mod access_delay;
pub mod access_log_erasure;
pub mod access_log_read;
pub mod access_policy;
pub(crate) mod access_policy_content;
pub mod access_repair;
pub mod audit_delivery;
pub mod existence;
pub mod integrity;
pub mod marks;
pub mod patient_list;
pub mod policy_register;
pub mod types;

/// Whether a `version.kind` string names a demographic PARTY root (the five
/// concrete `ACTOR`/`PARTY` leaves — RM demographic) — as opposed to a
/// `PARTY_RELATIONSHIP` or a clinical versioned object. Shared by the physical
/// delete ([`delete`]) and archive ([`archive`]) party guards.
pub(super) fn is_party_kind(kind: &str) -> bool {
    matches!(kind, "AGENT" | "GROUP" | "ORGANISATION" | "PERSON" | "ROLE")
}
