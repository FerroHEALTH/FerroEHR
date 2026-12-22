// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The typed view models every page's props are built from.
//!
//! A page's props reach the browser, so each view model names exactly what
//! its page shows and nothing the CDR sent beside it: no token, no password
//! and no error body. No specification governs the shape: our own design.

pub mod access;
pub mod access_log;
pub mod aql;
pub mod archetype;
pub mod archetypes;
pub mod composition;
pub mod compositions;
pub mod contributions;
pub mod dashboard;
pub mod form;
pub mod import;
pub mod part;
pub mod parties;
pub mod party;
pub mod patients;
pub mod record;
pub mod result;
pub mod status;
pub mod stored;
pub mod tags;
pub mod template;
pub mod template_compositions;
pub mod templates;
pub mod user;
pub mod value_set;
