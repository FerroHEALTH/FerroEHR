// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Terminology component of the platform crate: the check of codes at a
//! commit and the AQL terminology seam.
//!
//! Our own design over TERM. BASE
//! `docs/architecture_overview/master12-terminology.adoc` keeps the openEHR
//! support terminology inside the platform (§Terminology to Support the
//! Reference Model) and places the resolver of an archetype constraint binding
//! in an external "terminology query server" (§Binding Terminology Value-sets
//! to Archetypes), so the service answers from the in-process bundle and from
//! one FHIR terminology server. Browsing a terminology is that server's own
//! work, over FHIR, and no call here serves it.
//!
//! - [`bundle`]: the in-process `openehr-term` bundle (TERM 3.1.0), the
//!   openEHR support terminology.
//! - [`fhir`]: [`FhirTerminologyProvider`](fhir::FhirTerminologyProvider), the
//!   client of the one FHIR R4B terminology server (opt-in via
//!   [`TerminologyServerConfig`](config::TerminologyServerConfig)).
//! - `binding`: commit-time resolution of archetype constraint bindings
//!   (ac-code value sets) against the terminology server.
//! - `expander`: the AQL `TERMINOLOGY()` seam
//!   ([`crate::aql::terminology::TerminologyExpander`] on `FerroEhrService`).
//! - [`config`]: the `[terminology]` config section (no openEHR spec governs
//!   configuration: our own design).

pub(super) mod binding;
pub mod bundle;
pub mod config;
mod expander;
pub mod fhir;
