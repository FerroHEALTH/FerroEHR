// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The relationships a logical party delete retires with it (#7251).
//!
//! RM demographic `master02-demographic_package.adoc` §Versioning Semantics
//! makes the relationships whose source a party is part of that party's
//! data, and FerroEHR stores each in a container of its own, so the delete of
//! a party deletes each in the same CONTRIBUTION (RM common
//! `master06-change_control_package.adoc` §Logical Deletion). Such a delete
//! is the party delete's own: it needs no grant the party delete does not,
//! as the delete of a party that held them inline needed none. Our own
//! design.

use std::future::Future;

use sqlx::PgConnection;
use tokio::task_local;
use uuid::Uuid;

use crate::party_binding::derive::container;
use crate::storage::error::StorageError;
use crate::storage::version_repo::gate::Prior;
use crate::versioning::Kind;
use crate::versioning::change::Committed;

task_local! {
    /// The parties the running CONTRIBUTION deletes with their relationships.
    static RETIRING: Vec<Uuid>;
    /// The party whose access the running CONTRIBUTION ends and changes in
    /// nothing else.
    static ENDING: Uuid;
}

/// Runs `fut` as the logical delete of `parties`: a delete inside it of a
/// standalone relationship whose source is one of them is the party
/// delete's own.
pub fn retiring<F: Future>(parties: Vec<Uuid>, fut: F) -> impl Future<Output = F::Output> {
    RETIRING.scope(parties, fut)
}

/// Runs `fut` as the end of the access of `party`: its deletion, or a new version
/// in an inactive state with the content it had.
///
/// Only an administrator writes a policy party, so that nobody grants themselves
/// anything. This grants nothing, so the SCIM client that owns the party may do it:
/// a person who leaves loses access whatever the party holds. Our own design.
pub(crate) fn ending<F: Future>(party: Uuid, fut: F) -> impl Future<Output = F::Output> {
    ENDING.scope(party, fut)
}

/// Whether the running CONTRIBUTION ends the access of `party` ([`ending`]).
pub(crate) fn ends(party: Uuid) -> bool {
    ENDING.try_with(|ending| *ending == party).unwrap_or(false)
}

/// Whether `committed`, a commit of a standalone `PARTY_RELATIONSHIP` whose
/// new head holds nothing, deletes a relationship whose source the running
/// [`retiring`] deletes: its version before, read off `prior` when it holds
/// that body, names such a source.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, and
/// [`StorageError::BodyDecode`] for a stored body that is no JSON.
pub(crate) async fn retired(
    tx: &mut PgConnection,
    committed: &Committed,
    prior: Option<&Prior>,
) -> Result<bool, StorageError> {
    let Ok(parties) = RETIRING.try_with(Clone::clone) else {
        return Ok(false);
    };
    if committed.kind != Kind::PartyRelationship {
        return Ok(false);
    }
    let body: Option<String> = match prior.and_then(|prior| prior.last_body.as_ref()) {
        Some((_, _, body)) => Some(body.clone()),
        None => {
            sqlx::query_scalar(
                "SELECT v.body FROM version v WHERE v.vo_id = $1 AND v.sys_version < $2 \
             AND v.body IS NOT NULL ORDER BY v.sys_version DESC LIMIT 1",
            )
            .bind(committed.vo_id)
            .bind(committed.sys_version)
            .fetch_optional(&mut *tx)
            .await?
        }
    };
    let Some(body) = body else {
        return Ok(false);
    };
    let sourced: Sourced = serde_json::from_str(&body).map_err(StorageError::BodyDecode)?;
    Ok(sourced
        .source
        .and_then(|reference| container(&reference.id.value))
        .is_some_and(|source| parties.contains(&source)))
}

/// The `source` of a stored relationship body, all a [`retired`] reads.
#[derive(serde::Deserialize)]
struct Sourced {
    /// `PARTY_RELATIONSHIP.source`.
    source: Option<Reference>,
}

/// A `PARTY_REF`'s id.
#[derive(serde::Deserialize)]
struct Reference {
    /// `OBJECT_REF.id`.
    id: ReferenceId,
}

/// An `OBJECT_ID`'s value.
#[derive(serde::Deserialize)]
struct ReferenceId {
    /// `OBJECT_ID.value`.
    value: String,
}
