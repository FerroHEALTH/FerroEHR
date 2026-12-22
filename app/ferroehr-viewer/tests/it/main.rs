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
mod account;
#[cfg(test)]
mod amend;
#[cfg(test)]
mod aql;
#[cfg(test)]
mod archetype_upload;
#[cfg(test)]
mod archetypes;
#[cfg(test)]
mod compose;
#[cfg(test)]
mod composition;
#[cfg(test)]
mod compositions;
#[cfg(test)]
mod contributions;
#[cfg(test)]
mod dashboard;
#[cfg(test)]
mod ehrs;
#[cfg(test)]
mod help;
#[cfg(test)]
mod parties;
#[cfg(test)]
mod party;
#[cfg(test)]
mod patients;
#[cfg(test)]
mod preferences;
#[cfg(test)]
mod privacy;
#[cfg(test)]
mod provider;
#[cfg(test)]
mod record;
#[cfg(test)]
mod sandbox;
#[cfg(test)]
mod sign_in;
#[cfg(test)]
mod status;
#[cfg(test)]
mod stored;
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
mod value_set;
