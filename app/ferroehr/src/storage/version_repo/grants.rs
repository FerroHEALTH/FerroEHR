// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party store's revisions a guarded clinical commit re-checks (#6851).
//!
//! The commit statement re-reads them through `party_door.party_revisions`
//! and requires them unchanged since the write's decision. No openEHR spec
//! governs the copies: our own design.

/// The party store's revisions a write's decision rested on: the grant and
/// binding revisions, and the snapshot the caller facts copy held.
#[derive(Debug, Clone)]
pub struct GrantsHeld {
    /// The grant revision the copy held.
    pub grants: i64,
    /// The binding revision the request read; `None` when it read none.
    pub bindings: Option<i64>,
    /// The snapshot the caller facts copy held.
    pub facts: std::sync::Arc<crate::db::snapshot::Snapshot>,
}

/// Whether the party store's revisions are still those a write's decision
/// rested on, read through `party_door.party_revisions` from the parameters
/// at `grants` (the grant revision, the binding revision, the facts
/// snapshot), or `true` when the statement re-reads none (#6851).
pub(super) fn held(grants: Option<usize>) -> String {
    grants.map_or_else(
        || "true".to_owned(),
        |at| {
            format!(
                "EXISTS (SELECT 1 FROM party_door.party_revisions(${}::pg_snapshot) pr \
                         WHERE pr.grants = ${at}::bigint AND NOT pr.facts_behind \
                           AND (${b}::bigint IS NULL OR pr.bindings = ${b}::bigint))",
                at + 2,
                b = at + 1
            )
        },
    )
}

/// Bind the party store's revisions a guarded statement re-reads, after
/// every other parameter, when `grants` holds them (#6851).
pub(super) fn bind<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    grants: Option<&'q GrantsHeld>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match grants {
        Some(held) => query
            .bind(held.grants)
            .bind(held.bindings)
            .bind(held.facts.as_ref()),
        None => query,
    }
}
