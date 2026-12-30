// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The typed view models every page's props are built from.
//!
//! A page's props reach the browser, so each view model names exactly what
//! its page shows and nothing the CDR sent beside it: no token, no password
//! and no error body. No specification governs the shape: our own design.

pub mod access;
pub mod access_log;
pub mod access_policy;
pub mod access_review;
pub mod access_rules;
pub mod access_settings;
pub mod activity;
pub mod aql;
pub mod archetype;
pub mod archetypes;
pub mod audit;
pub mod audit_record;
pub mod build;
pub mod care;
pub mod cohort;
pub mod composition;
pub mod compositions;
pub mod contributions;
pub mod csv;
pub mod dashboard;
pub mod directory;
pub mod edited;
pub mod form;
pub mod import;
pub mod justification;
pub mod lifecycle;
pub mod marks;
pub mod membership;
pub mod metrics;
pub(crate) mod number;
pub mod part;
pub mod parties;
pub mod party;
pub mod party_form;
pub mod party_list;
pub mod party_refused;
pub mod patients;
pub mod policy_changes;
pub mod policy_registers;
pub mod record;
pub mod refused_part;
pub mod result;
pub mod retention;
pub mod scope;
pub mod server;
pub mod settings;
pub mod status;
pub mod stored;
pub mod tags;
pub mod template;
pub mod template_compositions;
pub mod templates;
pub mod user;
