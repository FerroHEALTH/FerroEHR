// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The request's one read of the party store's revisions (#6048, #6074, #6875,
//! #6973).
//!
//! No openEHR spec governs the copies: our own design.

use std::sync::Arc;

use sqlx::PgConnection;

use crate::party_binding::grants::live::revisions::{
    BindingsRead, FactsRead, HeldSnapshot, Revisions, stamps_read,
};
use crate::party_binding::live::{Change, HeldBindings};
use crate::storage::error::StorageError;

/// The transaction of the newest grant stamp, the caller facts flag against
/// the facts copy's snapshot at `$1` and the transaction of the newest binding
/// stamp.
const REVISIONS: &str = "SELECT party.binding_grant_newest(), b.behind, party.binding_newest() \
     FROM party.facts_behind($1::pg_snapshot) b(behind)";

/// [`REVISIONS`] with the read's snapshot.
const REVISIONS_FENCE: &str = "SELECT party.binding_grant_newest(), b.behind, \
     party.binding_newest(), pg_current_snapshot()::text \
     FROM party.facts_behind($1::pg_snapshot) b(behind)";

/// Whether a grant stamp exists that the grants copy's snapshot at `$1` did
/// not see, and the read's snapshot.
const GRANTS_UNSEEN: &str = "SELECT party.binding_grants_unseen($1::pg_snapshot), \
     pg_current_snapshot()::text";

/// The changes of the binding stamps the lookup copy's snapshot at `$1` did
/// not see, NULL when there are none, and the read's snapshot.
const STAMPS: &str = "SELECT party.binding_changes($1::pg_snapshot)::text, \
     pg_current_snapshot()::text";

/// The transaction of the newest grant stamp (#6973), the snapshot of the
/// read when `fence`, whether the store holds a caller facts stamp the
/// snapshot of `held` did not see (`party.facts_behind`), and what the binding
/// stamps say of the lookup copy at `bindings` (#6875), on `conn`.
///
/// One read, whose newest binding stamp below the xmin of the lookup copy's
/// snapshot proves the copy current ([`stamps_read`]); otherwise, after a
/// binding change, a second read takes the changes that snapshot did not see
/// and the snapshot the copy moves to.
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
    // NOTE: PostgreSQL plan cache, a scan of the function evaluates the snapshot's cast once, and
    // no parameter picks a branch, so each statement settles on its generic plan (#6392).
    let (grants, behind, newest, fence) = if fence {
        let (grants, behind, newest, read): (i64, bool, i64, String) =
            sqlx::query_as(REVISIONS_FENCE)
                .bind(snapshot)
                .fetch_one(&mut *conn)
                .await?;
        let read = Arc::new(crate::db::snapshot::read(read)?);
        (grants, behind, newest, Some(read))
    } else {
        let (grants, behind, newest): (i64, bool, i64) = sqlx::query_as(REVISIONS)
            .bind(snapshot)
            .fetch_one(&mut *conn)
            .await?;
        (grants, behind, newest, None)
    };
    let facts = held.map_or(FactsRead::Behind { after: None }, |held| held.found(behind));
    let bindings = match bindings {
        None => BindingsRead::Unread {
            newest_stamp: newest,
        },
        Some(copy) => match stamps_read(Some(copy), newest) {
            BindingsRead::Seen => BindingsRead::Seen,
            _ => stamps(conn, copy).await?,
        },
    };
    Ok(Revisions {
        grants,
        facts,
        bindings,
        fence,
    })
}

/// The exact read of the binding stamps the lookup copy `copy` did not see,
/// on `conn`.
pub(crate) async fn stamps(
    conn: &mut PgConnection,
    copy: &HeldBindings,
) -> Result<BindingsRead, StorageError> {
    let (changes, read): (Option<String>, String) = sqlx::query_as(STAMPS)
        .bind(copy.snapshot.as_deref())
        .fetch_one(&mut *conn)
        .await?;
    let snapshot = Arc::new(crate::db::snapshot::read(read)?);
    Ok(match changes {
        Some(changes) => BindingsRead::Behind {
            changes: Some(Change::read_all(&changes)),
            snapshot: Some(snapshot),
            generation: copy.generation,
        },
        None => BindingsRead::Settled {
            snapshot,
            generation: copy.generation,
        },
    })
}

/// Whether a grant stamp exists that the snapshot `held` of a grants copy did
/// not see, and the snapshot of the read, on `conn` (#6973).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, and
/// [`StorageError::InvalidRows`] for a snapshot that does not read.
pub(crate) async fn grants_unseen(
    conn: &mut PgConnection,
    held: Option<&crate::db::snapshot::Snapshot>,
) -> Result<(bool, Arc<crate::db::snapshot::Snapshot>), StorageError> {
    let (unseen, read): (bool, String) = sqlx::query_as(GRANTS_UNSEEN)
        .bind(held)
        .fetch_one(&mut *conn)
        .await?;
    Ok((unseen, Arc::new(crate::db::snapshot::read(read)?)))
}
