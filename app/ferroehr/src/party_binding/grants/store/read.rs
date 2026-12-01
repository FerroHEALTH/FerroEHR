// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The request's one read of the party store's revisions (#6048, #6074, #6875).
//!
//! No openEHR spec governs the copies: our own design.

use sqlx::PgConnection;

use crate::party_binding::grants::live::revisions::{
    BindingsRead, FactsRead, HeldSnapshot, Revisions,
};
use crate::party_binding::live::{Change, HeldBindings};
use crate::storage::error::StorageError;

/// The grant revision and the caller facts flag of [`revisions`], the facts
/// copy's snapshot at `$1`, with a NULL in place of the binding changes and of
/// the read's snapshot.
const REVISIONS: &str = "SELECT r.revision, b.behind, NULL::text, NULL::text \
     FROM binding_grant_revision r, party.facts_behind($1::pg_snapshot) b(behind)";

/// [`REVISIONS`] with the read's snapshot.
const REVISIONS_FENCE: &str = "SELECT r.revision, b.behind, NULL::text, \
     pg_current_snapshot()::text \
     FROM binding_grant_revision r, party.facts_behind($1::pg_snapshot) b(behind)";

/// [`REVISIONS`] with the binding changes the lookup copy's snapshot at `$2`
/// did not see, and the read's snapshot when there are any.
const REVISIONS_BINDINGS: &str = "SELECT r.revision, b.behind, c.changes::text, \
     CASE WHEN c.changes IS NOT NULL THEN pg_current_snapshot()::text END \
     FROM binding_grant_revision r, party.facts_behind($1::pg_snapshot) b(behind), \
     party.binding_changes($2::pg_snapshot) c(changes)";

/// [`REVISIONS_BINDINGS`] with the read's snapshot always.
const REVISIONS_BINDINGS_FENCE: &str = "SELECT r.revision, b.behind, c.changes::text, \
     pg_current_snapshot()::text \
     FROM binding_grant_revision r, party.facts_behind($1::pg_snapshot) b(behind), \
     party.binding_changes($2::pg_snapshot) c(changes)";

/// The grant revision, the snapshot of the read when `fence`, whether the
/// store holds a caller facts stamp the snapshot of `held` did not see
/// (`party.facts_behind`), and the changes of the binding stamps the snapshot
/// of `bindings` did not see (`party.binding_changes`, #6875), on `conn`, in
/// one read. The read's snapshot comes back with unseen binding changes, so
/// the lookup copy moves to it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, and
/// [`StorageError::InvalidRows`] for a snapshot that does not read.
pub(crate) async fn revisions(
    conn: &mut PgConnection,
    held: Option<&HeldSnapshot>,
    bindings: Option<&HeldBindings>,
    fence: bool,
) -> Result<Revisions, StorageError> {
    let snapshot = held.and_then(|held| held.snapshot.as_deref());
    let confirmed = bindings.and_then(|bindings| bindings.snapshot.as_deref());
    // NOTE: PostgreSQL plan cache, a scan of each function evaluates the snapshot's cast once,
    // and no parameter picks a branch, so each statement settles on its generic plan (#6392).
    let statement = match (bindings.is_some(), fence) {
        (true, true) => REVISIONS_BINDINGS_FENCE,
        (true, false) => REVISIONS_BINDINGS,
        (false, true) => REVISIONS_FENCE,
        (false, false) => REVISIONS,
    };
    let query = sqlx::query_as(statement).bind(snapshot);
    let query = if bindings.is_some() {
        query.bind(confirmed)
    } else {
        query
    };
    let (grants, behind, changes, read): (i64, bool, Option<String>, Option<String>) =
        query.fetch_one(&mut *conn).await?;
    let read = read
        .map(crate::db::snapshot::read)
        .transpose()?
        .map(std::sync::Arc::new);
    let facts = held.map_or(FactsRead::Behind { after: None }, |held| held.found(behind));
    let bindings = match (bindings, changes) {
        (None, _) => BindingsRead::Unread,
        (Some(_), None) => BindingsRead::Seen,
        (Some(bindings), Some(changes)) => BindingsRead::Behind {
            changes: Some(Change::read_all(&changes)),
            snapshot: read.clone(),
            generation: bindings.generation,
        },
    };
    Ok(Revisions {
        grants,
        facts,
        bindings,
        fence: read.filter(|_| fence),
    })
}
