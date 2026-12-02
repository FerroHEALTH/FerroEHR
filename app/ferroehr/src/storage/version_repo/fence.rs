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
use crate::storage::error::StorageError;
use crate::storage::sql_text::SqlText;

/// What a write's decision rested on.
///
/// It is the party store snapshot every copy it read holds the changes
/// visible in, the digests of the parties it read them by, and the party
/// store's fence epoch of the key that digested them.
#[derive(Debug, Clone)]
pub struct FenceHeld {
    /// The party store snapshot the decision rested on.
    pub snapshot: Arc<Snapshot>,
    /// The digests whose fences the statement reads.
    pub keys: Vec<[u8; crate::party_binding::fence::DIGEST]>,
    /// The party store's fence epoch the digests were taken in.
    pub epoch: i64,
}

/// The placeholders [`held`] reads, bound ahead of every other.
///
/// The snapshot's bind grows its buffer by design (`db::snapshot`), so it
/// is bound while the buffer is small, ahead of a version's content.
pub(super) const PARAMS: usize = 3;

/// Writes to `sql`, a statement whose [`PARAMS`] placeholders lead
/// ([`SqlText::after`]), whether the fences of the digests at `$1` hold for
/// the snapshot at `$2` in the epoch at `$3`, read from `access_fence` by its
/// primary key: no fence of that epoch was raised by a transaction the
/// snapshot does not see, and the sentinel (16 zero bytes) names no other
/// epoch, which a store restored or rekeyed since the decision does.
pub(super) fn held(sql: &mut SqlText) {
    sql.push("NOT EXISTS (SELECT 1 FROM access_fence f WHERE f.key = ANY(")
        .leading(1)
        .push(
            "::bytea[] || '\\x00000000000000000000000000000000'::bytea) \
             AND CASE WHEN f.epoch = ",
        )
        .leading(3)
        .push("::bigint THEN NOT pg_visible_in_snapshot(f.xact, ")
        .leading(2)
        .push(
            "::pg_snapshot) \
             ELSE f.key = '\\x00000000000000000000000000000000'::bytea END)",
        );
}

/// Bind the digests, the snapshot and the epoch a guarded statement checks,
/// first, before every other parameter, when `fence` holds them
/// ([`PARAMS`]).
pub(super) fn bind<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    fence: Option<&'q FenceHeld>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match fence {
        Some(held) => query
            .bind(&held.keys)
            .bind(held.snapshot.as_ref())
            .bind(held.epoch),
        None => query,
    }
}

/// The statement of [`check`].
static CHECK: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let mut sql = SqlText::after(PARAMS);
    sql.push("SELECT ");
    held(&mut sql);
    sql.finish()
});

/// Whether the fences `held` hold, on the write's transaction `tx`, read at
/// its own snapshot after its last write, by the predicate a guarded
/// statement carries.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn check(tx: &mut sqlx::PgConnection, held: &FenceHeld) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(CHECK.as_str()))
        .bind(&held.keys)
        .bind(held.snapshot.as_ref())
        .bind(held.epoch)
        .fetch_one(&mut *tx)
        .await?)
}

/// The statement of [`reserve`].
static RESERVE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let mut sql = SqlText::after(PARAMS);
    sql.push("INSERT INTO audit_reservation (id) SELECT ")
        .param(1)
        .push(" WHERE ");
    held(&mut sql);
    sql.push(" ON CONFLICT (id) DO NOTHING");
    sql.finish()
});

/// Inserts the write's audit `reservation` on its transaction `tx` only when
/// the fences `held` hold, in the one statement before its commit; whether
/// they held.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn reserve(
    tx: &mut sqlx::PgConnection,
    reservation: uuid::Uuid,
    held: &FenceHeld,
) -> Result<bool, StorageError> {
    let inserted = sqlx::query(sqlx::AssertSqlSafe(RESERVE.as_str()))
        .bind(&held.keys)
        .bind(held.snapshot.as_ref())
        .bind(held.epoch)
        .bind(reservation)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    Ok(inserted == 1)
}

#[cfg(test)]
mod tests {
    use crate::db::domain::{Domain, DomainPools};
    use crate::storage::sql_text::SqlText;

    /// The fence placeholders are the first parameters and every other one
    /// moves after them; a `$` in our own text that names no parameter stays
    /// as it is.
    #[test]
    fn the_fence_parameters_lead_the_statement() {
        let mut sql = SqlText::after(super::PARAMS);
        sql.push("SELECT ")
            .param(1)
            .push(", ")
            .param(2)
            .push(", ")
            .param(10)
            .push(" WHERE ");
        super::held(&mut sql);
        sql.push(" = '$x' AND '$Fy'");
        let text = sql.finish();
        assert!(
            text.starts_with("SELECT $4, $5, $13 WHERE NOT EXISTS"),
            "{text}"
        );
        assert!(text.contains("ANY($1::bytea[]"), "{text}");
        assert!(text.contains("f.epoch = $3::bigint"), "{text}");
        assert!(text.contains("(f.xact, $2::pg_snapshot)"), "{text}");
        assert!(text.ends_with(" = '$x' AND '$Fy'"), "{text}");
    }

    /// The guard compares the party store's transaction ids with the party
    /// store's snapshot alone, as values: ids from a party cluster whose
    /// counter is far from the clinical cluster's judge the same way.
    #[tokio::test]
    async fn party_ids_are_judged_against_the_party_snapshot_alone() {
        let db = testkit::db().await.expect("testkit database");
        let clinical = DomainPools::from_shared(&db.pool())
            .get(Domain::Clinical)
            .clone();
        // An epoch the clinical cluster has not reached: 2^40 and above.
        let far = 1_u64 << 40;
        let key = vec![7_u8; 16];
        sqlx::query(
            "INSERT INTO access_fence (key, revision, xact, epoch, epoch_order) VALUES ($1, 1, $2::text::xid8, 9, 0)",
        )
        .bind(&key)
        .bind((far + 50).to_string())
        .execute(&clinical)
        .await
        .expect("a fence from a far party cluster");
        let held = |snapshot: String| {
            let (clinical, key) = (clinical.clone(), key.clone());
            async move {
                sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(super::CHECK.as_str()))
                    .bind(vec![key])
                    .bind(snapshot)
                    .bind(9_i64)
                    .fetch_one(&clinical)
                    .await
                    .expect("the guard's predicate")
            }
        };
        assert!(
            held(format!("{0}:{0}:", far + 100)).await,
            "a party snapshot that saw the fence's transaction passes"
        );
        assert!(
            !held(format!("{0}:{0}:", far + 10)).await,
            "a party snapshot taken before it refuses"
        );
        assert!(
            !held(format!("{}:{}:{}", far + 40, far + 100, far + 50)).await,
            "a party snapshot that saw it in progress refuses"
        );
        let own: String = sqlx::query_scalar("SELECT pg_current_snapshot()::text")
            .fetch_one(&clinical)
            .await
            .expect("the clinical cluster's own snapshot");
        assert!(
            !held(own).await,
            "the clinical cluster's own snapshot, far below, never stands in for the party's"
        );
    }
}
