// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `FerroEHR` application library — the platform crate.
//!
//! Modern idiomatic Rust on top of the generated `openehr-*` crates. Two
//! layers of module, mirroring the specification structure:
//!
//! **Spec-governed areas** (each maps to its openEHR oracle):
//! - [`versioning`] — change control + integrity (RM common
//!   `master06-change_control_package` + `master04-generic_package`; BASE
//!   `base_types/master05-identification_package`; digital signature per RM
//!   common master06 §Digital Signature lives inside it as
//!   `versioning::signature`).
//! - [`service`] — the service layer, our own design: one folder per domain
//!   area, judged by the wire specifications it serves.
//! - [`aql`] — the AQL 1.1 execution engine (QUERY `master03-syntax`; the
//!   lowering internals are our own design).
//! - [`validation`] — archetype/template artefact validity along the AOM
//!   constraint model (AM AOM 1.4 + AOM 2).
//! - [`templates`] — OPT ingestion, the template store, and derived runtime
//!   artefacts (BASE `resource/master02-resource_package`; AM OPT).
//! - [`system_log`] — the IHE ATNA audit log (rendered per DICOM PS3.15 §A.5 over
//!   RFC 5424/5425 syslog).
//!
//! **Spec-silent internals and extensions** (no openEHR spec governs these —
//! our own design, each flagged in its module docs):
//! - [`error`] — the one error type every layer answers, [`error::ServiceError`],
//!   and its refusal kinds ([`error::refusal`]).
//! - [`storage`] — the decomposed node model, node codec, and row I/O.
//! - [`db`] — pool, settings, migrators.
//! - [`telemetry`] — observability infrastructure.
//! - [`memory`] — the bytes the in-memory copies and caches hold, for the
//!   memory budget of an instance.
//! - [`extensions`] — quarantined enterprise extensions (eventing,
//!   multimedia offload), each off by default behind its own config gate.
//! - [`manufacturer`] — the manufacturer every surface names, and [`report`]
//!   — the redacted deployment report `ferroehr report` writes.
//! - [`support`] — the support period of this release, which every identity
//!   surface states.
//! - [`policy_register`] — the operational-policy admin registers (the audit
//!   category map and the access delay), versioned and
//!   read on every request.
//! - [`access_policy`] — the controller's `ACCESS_POLICY` in force, kept
//!   fresh by `LISTEN`/`NOTIFY`.
//! - [`draft_model`] — the RM extended by the draft packages, which archetypes
//!   are validated against.
//! - [`served_vocabulary`] — the deployment gap codes and OpenAPI family slugs
//!   the server serves and the viewer names.

// Doctests are copy-paste templates: they must use `?`, never unwrap
// (C-QUESTION-MARK, https://rust-lang.github.io/api-guidelines/documentation.html#c-question-mark).
#![doc(test(attr(deny(warnings))))]
/// The allocator of this crate's unit-test binary: the system's, counted, so
/// the blob memory tests read the live heap (#7226). No server build has it.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

pub mod access_eval;
pub mod access_log;
pub mod access_policy;
pub mod aql;
pub mod banner;
pub mod config;
pub mod cpu_pool;
pub mod db;
pub mod decommission;
pub mod digest;
pub mod draft_model;
pub mod error;
pub mod extensions;
pub mod ids;
pub mod instance;
pub mod licence;
pub mod manufacturer;
pub mod memory;
pub mod openpgp;
pub mod origins;
pub mod outbound;
pub mod party_binding;
pub mod policy_register;
pub mod privacy;
pub mod report;
pub mod request_scope;
pub mod served_vocabulary;
pub mod service;
pub mod storage;
pub mod support;
pub mod system_log;
pub mod telemetry;
pub mod templates;
pub mod usage_report;
pub mod validation;
pub mod versioning;
