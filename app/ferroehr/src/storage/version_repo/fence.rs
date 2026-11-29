// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences a guarded clinical commit checks (#6851, #6854).
//!
//! The commit statement reads, at its own snapshot, the `access_fence` rows
//! of the parties its decision read the party copies by and of the sentinel,
//! and writes nothing when one is above the fence revision the decision
//! rested on. No openEHR spec governs the copies: our own design.

/// What a write's decision rested on: the fence revision every copy it read
/// held the changes up to, and the digests of the parties it read them by.
#[derive(Debug, Clone)]
pub struct FenceHeld {
    /// The fence revision the decision rested on.
    pub revision: i64,
    /// The digests whose fences the statement reads.
    pub keys: Vec<Vec<u8>>,
}

/// Whether no fence of the digests at parameter `at`, or of the sentinel
/// (16 zero bytes), is above the revision at `at + 1`, read from
/// `access_fence` by its primary key, or `true` when the statement checks
/// none.
pub(super) fn held(fence: Option<usize>) -> String {
    fence.map_or_else(
        || "true".to_owned(),
        |at| {
            format!(
                "NOT EXISTS (SELECT 1 FROM access_fence f \
                             WHERE f.key = ANY(${at}::bytea[] || \
                                               '\\x00000000000000000000000000000000'::bytea) \
                               AND f.revision > ${}::bigint)",
                at + 1
            )
        },
    )
}

/// Bind the digests and the revision a guarded statement checks, after every
/// other parameter, when `fence` holds them.
pub(super) fn bind<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    fence: Option<&'q FenceHeld>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match fence {
        Some(held) => query.bind(&held.keys).bind(held.revision),
        None => query,
    }
}
