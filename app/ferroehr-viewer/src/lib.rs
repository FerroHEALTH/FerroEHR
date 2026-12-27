// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FerroEHR Viewer: a Laravel for Rust app whose pages are Inertia React
//! pages over the CDR's ITS-REST surface.
//!
//! The viewer keeps no clinical record and no database. It holds the user's
//! session and credential in its own process (`ferrohealth-session`), calls
//! the CDR with the user's own credential ([`cdr`]), and hands each page only
//! what a typed view model lets through ([`views`]). No openEHR specification
//! governs the viewer: our own design.

pub mod about;
pub mod cdr;
pub mod config;
pub mod healthcheck;
pub mod http;
pub mod launch;
pub mod log;
// The viewer links no application crate, so it compiles the manufacturer's one source file itself.
#[path = "../../ferroehr/src/manufacturer.rs"]
pub mod manufacturer;
pub mod preferences;
pub mod routes;
pub mod sign_in;
pub mod terminology;
pub mod testing;
pub mod viewer;
pub mod views;
