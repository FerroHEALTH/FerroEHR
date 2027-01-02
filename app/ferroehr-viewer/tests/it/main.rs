// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer's integration suite: the sign-in at a test OpenID Provider and
//! with a CDR account, the privacy guarantees every answer keeps, and each
//! page over a `wiremock` CDR answering the invented fixtures under
//! `tests/fixtures/cdr/`.
//!
//! The modules carry `#[cfg(test)]`, which an integration test always has, so
//! the test-scoped relaxations of `clippy.toml` reach their helpers too.

#[cfg(test)]
mod access;
#[cfg(test)]
mod access_log;
#[cfg(test)]
mod access_policy;
#[cfg(test)]
mod access_policy_edit;
#[cfg(test)]
mod access_review;
#[cfg(test)]
mod access_settings;
#[cfg(test)]
mod account;
#[cfg(test)]
mod amend;
#[cfg(test)]
mod aql;
#[cfg(test)]
mod archetype_versions;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
mod audit;
#[cfg(test)]
#[cfg(test)]
mod audit_record;
#[cfg(test)]
mod build;
#[cfg(test)]
mod care;
#[cfg(test)]
mod care_add;
#[cfg(test)]
mod care_one;
#[cfg(test)]
mod client_address;
#[cfg(test)]
mod cohort;
#[cfg(test)]
mod compose;
#[cfg(test)]
mod composition;
#[cfg(test)]
mod compositions;
#[cfg(test)]
mod contribute;
#[cfg(test)]
mod contributions;
#[cfg(test)]
mod dashboard;
#[cfg(test)]
mod directory;
#[cfg(test)]
mod edited;
#[cfg(test)]
mod ehrs;
#[cfg(test)]
mod export;
mod extract;
#[cfg(test)]
mod form_cards;
#[cfg(test)]
mod give;
#[cfg(test)]
mod help;
#[cfg(test)]
#[cfg(test)]
mod justified;
#[cfg(test)]
mod launch;
#[cfg(test)]
mod lines;
#[cfg(test)]
mod log;
#[cfg(test)]
mod lost_answer;
#[cfg(test)]
mod lost_answer_pages;
#[cfg(test)]
mod marks;
#[cfg(test)]
mod membership;
#[cfg(test)]
mod other_records;
#[cfg(test)]
mod parties;
#[cfg(test)]
mod party;
#[cfg(test)]
mod party_form;
#[cfg(test)]
mod party_refused;
#[cfg(test)]
mod party_relationship;
#[cfg(test)]
mod patients;
#[cfg(test)]
mod policy_registers;
#[cfg(test)]
mod preferences;
#[cfg(test)]
mod privacy;
#[cfg(test)]
mod provider;
#[cfg(test)]
mod purpose;
#[cfg(test)]
mod reach;
#[cfg(test)]
mod record;
#[cfg(test)]
mod refused_record;
#[cfg(test)]
mod relationship_state;
#[cfg(test)]
#[cfg(test)]
mod retention;
#[cfg(test)]
mod sandbox;
#[cfg(test)]
mod served;
#[cfg(test)]
mod server;
#[cfg(test)]
mod sign_in;
#[cfg(test)]
mod stated;
#[cfg(test)]
mod status;
#[cfg(test)]
mod stored;
#[cfg(test)]
mod stored_image;
#[cfg(test)]
mod support;
#[cfg(test)]
mod tags;
#[cfg(test)]
mod template;
#[cfg(test)]
mod template_compositions;
#[cfg(test)]
mod template_upload;
#[cfg(test)]
mod templates;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
mod your_access;
