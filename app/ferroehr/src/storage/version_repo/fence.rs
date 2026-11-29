// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences a guarded clinical commit checks (#6851, #6854).
//!
//! The commit statement reads, at its own snapshot, the `access_fence` rows
//! of the parties its decision read the party copies by and of the sentinel,
//! and writes nothing when the party transaction that raised one is not
//! visible in the party store snapshot the decision rested on
//! (`pg_visible_in_snapshot`, PostgreSQL 19 "Transaction ID and Snapshot
//! Information Functions"). No openEHR spec governs the copies: our own
//! design.

use std::sync::Arc;

use crate::db::snapshot::Snapshot;

/// What a write's decision rested on: the party store snapshot every copy it
/// read holds the changes visible in, and the digests of the parties it read
/// them by.
#[derive(Debug, Clone)]
pub struct FenceHeld {
    /// The party store snapshot the decision rested on.
    pub snapshot: Arc<Snapshot>,
    /// The digests whose fences the statement reads.
    pub keys: Vec<Vec<u8>>,
}

/// Whether every fence of the digests at parameter `at`, and of the sentinel
/// (16 zero bytes), was raised by a transaction the snapshot at `at + 1`
/// sees, read from `access_fence` by its primary key; `true` when the
/// statement checks none.
pub(super) fn held(fence: Option<usize>) -> String {
    fence.map_or_else(
        || "true".to_owned(),
        |at| {
            format!(
                "NOT EXISTS (SELECT 1 FROM access_fence f \
                             WHERE f.key = ANY(${at}::bytea[] || \
                                               '\\x00000000000000000000000000000000'::bytea) \
                               AND NOT pg_visible_in_snapshot(f.xact, ${}::pg_snapshot))",
                at + 1
            )
        },
    )
}

/// Bind the digests and the snapshot a guarded statement checks, after every
/// other parameter, when `fence` holds them.
pub(super) fn bind<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    fence: Option<&'q FenceHeld>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match fence {
        Some(held) => query.bind(&held.keys).bind(held.snapshot.as_ref()),
        None => query,
    }
}
