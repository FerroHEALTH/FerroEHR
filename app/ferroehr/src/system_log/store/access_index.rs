// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log's search index, filled from the stored entries.
//!
//! Each frontier round (#6319, #6322) copies the search columns of the entries up to
//! the frontier into `audit.access_log_index`, with the ITI-81 search tokens
//! of each entry's projection rendered from the stored entry, and a search on
//! a token parameter first moves the frontier and the index past every entry
//! committed before it ([`AuditStore::catch_up`]). The SQL is
//! `crate::access_log::index`'s. No specification governs audit storage: our
//! own design.

#[cfg(feature = "fhir")]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "fhir")]
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sqlx::Connection;
#[cfg(feature = "fhir")]
use sqlx::Row;

use super::AuditStore;
#[cfg(feature = "fhir")]
use crate::access_log::index::ROWS;
use crate::access_log::index::{BATCH, COPY, CURSOR, LOCK, PLAN, POLICIES};
use crate::db::acquire::acquire;
use crate::system_log::AuditError;
#[cfg(feature = "fhir")]
use crate::system_log::render::CompiledPolicy;
#[cfg(feature = "fhir")]
use crate::system_log::search::SearchToken;

/// How long a search on a token parameter waits for the frontier and the
/// index to pass the entries committed before it, below the server's request
/// timeout, before it is refused as unavailable (#6322).
pub const CATCH_UP_WAIT: Duration = Duration::from_secs(2);

/// What the searches share of the catch-up: one runs it at a time, and how
/// many ran a round, so a search that waited behind one that passed its
/// entries runs none.
#[derive(Debug, Default)]
pub(crate) struct CatchUp {
    running: tokio::sync::Mutex<()>,
    rounds: AtomicU64,
}

/// The policies of a batch's entries by digest, compiled before the batch
/// takes its connection's transaction.
#[cfg(feature = "fhir")]
type Policies = BTreeMap<Vec<u8>, Arc<CompiledPolicy>>;

/// A slim build renders no projection, so it keeps the policies' digests
/// alone.
#[cfg(not(feature = "fhir"))]
type Policies = std::collections::BTreeSet<Vec<u8>>;

/// A batch read and rendered before it locks (#7235): its bounds and the ids
/// of its indexed entries with their search tokens (none in a slim build,
/// which renders nothing).
#[derive(Debug, Default)]
struct Rendered {
    bounds: (i64, i64),
    ids: Vec<i64>,
    #[cfg(feature = "fhir")]
    tokens: Vec<BTreeSet<SearchToken>>,
}

impl AuditStore {
    /// Copy the entries past the index's cursor up to `upto`, the access
    /// log's frontier, and below every entry a write holds into the index,
    /// each indexed entry with the search tokens of its projection, batch
    /// after batch; returns the cursor.
    ///
    /// # Errors
    /// The store errors when a statement fails, and the rendering and token
    /// errors of an entry; the cursor then stays where the last committed
    /// batch left it.
    pub async fn index_access_log(&self, upto: i64) -> Result<i64, AuditError> {
        let mut cursor = i64::MIN;
        loop {
            let (after, last): (i64, i64) = sqlx::query_as(PLAN)
                .bind(upto)
                .bind(BATCH)
                .fetch_one(&mut *acquire(&self.pool).await?)
                .await?;
            if last <= after {
                return Ok(after);
            }
            let policies = self.batch_policies(after, last).await?;
            let reached = match self.render(after, last, &policies).await? {
                Some(rendered) => self.index_batch(rendered).await?,
                None => after,
            };
            if reached >= upto || reached <= cursor {
                return Ok(reached);
            }
            cursor = reached;
        }
    }

    /// The policies the entries of `(after, last]` name, compiled, each read
    /// on a connection of its own before the batch takes one (#5879).
    async fn batch_policies(&self, after: i64, last: i64) -> Result<Policies, AuditError> {
        let digests: Vec<Vec<u8>> = sqlx::query_scalar(POLICIES)
            .bind(after)
            .bind(last)
            .fetch_all(&mut *acquire(&self.pool).await?)
            .await?;
        let mut policies = Policies::new();
        for digest in digests {
            #[cfg(feature = "fhir")]
            {
                let policy = self.policy(after, &digest).await?;
                policies.insert(digest, policy);
            }
            #[cfg(not(feature = "fhir"))]
            policies.insert(digest);
        }
        Ok(policies)
    }

    /// One batch rendered before it locks, copied in a transaction of its
    /// own: its tokens stored, the lock taken, and its rows copied with them
    /// while the cursor still stands where the batch was read; returns the
    /// cursor.
    async fn index_batch(&self, rendered: Rendered) -> Result<i64, AuditError> {
        let (after, last) = rendered.bounds;
        let mut conn = acquire(&self.pool).await?;
        let mut tx = conn.begin().await?;
        #[cfg(feature = "fhir")]
        let texts = crate::system_log::search::record_tokens(&mut tx, rendered.tokens).await?;
        #[cfg(not(feature = "fhir"))]
        let texts: Vec<String> = Vec::new();
        // NOTE: our own design (#7235), the lock covers the copy alone: the batch was read and
        // rendered before it, and the copy checks that the cursor has not moved since.
        sqlx::query(LOCK).execute(&mut *tx).await?;
        let copied = sqlx::query(COPY)
            .bind(after)
            .bind(last)
            .bind(rendered.ids)
            .bind(texts)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if copied == 0 {
            // NOTE: our own design (#7235), a batch another round copied first is left uncommitted.
            drop(tx);
            return Ok(sqlx::query_scalar(CURSOR)
                .fetch_one(&mut *acquire(&self.pool).await?)
                .await?);
        }
        // NOTE: our own design (#5762), the chainer's own round, which no request makes.
        tx.commit().await?;
        Ok(last)
    }

    /// The batch `(after, last]` read and rendered on a connection of its own:
    /// the ids of the indexed entries with their search tokens; `None` when
    /// an entry names a policy `policies` does not hold, which leaves the
    /// batch to be read again (#6322).
    #[cfg(feature = "fhir")]
    async fn render(
        &self,
        after: i64,
        last: i64,
        policies: &Policies,
    ) -> Result<Option<Rendered>, AuditError> {
        let rows = sqlx::query(ROWS)
            .bind(after)
            .bind(last)
            .fetch_all(&mut *acquire(&self.pool).await?)
            .await?;
        let mut rendered = Rendered {
            bounds: (after, last),
            ..Rendered::default()
        };
        let mut shared_parts: BTreeMap<&[u8], &str> = BTreeMap::new();
        let mut derived: BTreeMap<Derivation<'_>, BTreeSet<SearchToken>> = BTreeMap::new();
        for row in &rows {
            let shared: Option<&[u8]> = row.try_get("shared_digest")?;
            if let (Some(shared), Some(text)) = (shared, row.try_get("shared_part")?) {
                shared_parts.insert(shared, text);
            }
            let digest: Option<&[u8]> = row.try_get("render_policy")?;
            let Some(digest) = digest else {
                continue;
            };
            let Some(policy) = policies.get(digest) else {
                return Ok(None);
            };
            if row.try_get::<&str, _>("entry_type")? != "ACCESS_LOG_ENTRY" {
                continue;
            }
            let chain_seq: i64 = row.try_get("chain_seq")?;
            let key = Derivation::of(row, digest, shared)?;
            let set = if let Some(set) = derived.get(&key) {
                set.clone()
            } else {
                let text = shared.and_then(|shared| shared_parts.get(shared).copied());
                let entry = crate::access_log::store::stored_with(row, text)?;
                let set = entry_tokens(&entry, chain_seq, policy);
                derived.insert(key, set.clone());
                set
            };
            rendered.ids.push(chain_seq);
            rendered.tokens.push(set);
        }
        Ok(Some(rendered))
    }

    /// A slim build renders no projection, so its batch holds no token.
    #[cfg(not(feature = "fhir"))]
    fn render(
        &self,
        after: i64,
        last: i64,
        _policies: &Policies,
    ) -> std::future::Ready<Result<Option<Rendered>, AuditError>> {
        let _: &Self = self;
        std::future::ready(Ok(Some(Rendered {
            bounds: (after, last),
            ..Rendered::default()
        })))
    }

    /// Moves the frontier and the search index past every access-log entry
    /// committed before the call, within [`CATCH_UP_WAIT`], so a search on a
    /// token parameter finds each one through the index (#6322).
    ///
    /// The catch-ups run one at a time, and one that finds the index already
    /// past its entries does nothing, so concurrent searches run at most one
    /// round between them.
    ///
    /// # Errors
    /// [`AuditError::IndexBehind`] when the wait runs out, an open
    /// transaction holding the frontier back, and the store errors.
    pub async fn catch_up(&self) -> Result<(), AuditError> {
        let behind = AuditError::IndexBehind(CATCH_UP_WAIT);
        tokio::time::timeout(CATCH_UP_WAIT, self.catch_up_within())
            .await
            .map_err(|_elapsed| behind)?
    }

    /// The body of [`Self::catch_up`], which bounds it.
    async fn catch_up_within(&self) -> Result<(), AuditError> {
        let (target, _): (Option<i64>, Option<i64>) =
            sqlx::query_as(crate::access_log::frontier::LAST_VALUES)
                .fetch_one(&mut *acquire(&self.pool).await?)
                .await?;
        let target = target.unwrap_or(0);
        // NOTE: our own design (#6027, #7031), the wait for the running catch-up keeps none of the
        // connections this request holds idle.
        let _running = crate::db::acquire::awaiting(self.catch_up.running.lock()).await;
        if self.cursor().await? >= target {
            return Ok(());
        }
        let mut frontier = crate::access_log::frontier::Frontier::default();
        let reached = loop {
            let reached = frontier.round(&mut *acquire(&self.pool).await?).await?;
            if reached.access_log >= target {
                break reached.access_log;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        };
        self.index_access_log(reached).await?;
        // NOTE: our own design (#6981), a round counts once its entries are indexed: one the wait
        // cuts while indexing passed nothing, so the search after it runs its own.
        self.catch_up.rounds.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// The index's cursor.
    async fn cursor(&self) -> Result<i64, AuditError> {
        Ok(sqlx::query_scalar(CURSOR)
            .fetch_one(&mut *acquire(&self.pool).await?)
            .await?)
    }

    /// How many catch-up rounds the searches of this store completed: each
    /// moved the frontier and the index past its entries.
    #[must_use]
    pub fn catch_up_rounds(&self) -> u64 {
        self.catch_up.rounds.load(Ordering::Relaxed)
    }
}

impl super::AuditSearchFilter {
    /// Whether a criterion of the filter is matched against the search
    /// tokens of a record: `address` and the token parameters.
    #[must_use]
    pub fn names_tokens(&self) -> bool {
        self.criteria.iter().any(|criterion| {
            matches!(
                criterion,
                super::AuditCriterion::Address(_) | super::AuditCriterion::Element(..)
            )
        })
    }
}

/// What an entry's search tokens are derived from: every stored input of its
/// projection but its uid, its time and the values of its request and
/// resource columns, which give no token of their own (#7213). Two entries of
/// a batch with equal derivations have the same tokens, so the batch renders
/// one of them. No specification governs the index: our own design.
#[cfg(feature = "fhir")]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Derivation<'r> {
    policy: &'r [u8],
    shared: Option<&'r [u8]>,
    row_part: &'r str,
    form: i16,
    entry_type: &'r str,
    ehr: Option<uuid::Uuid>,
    request: bool,
    resource: bool,
}

#[cfg(feature = "fhir")]
impl<'r> Derivation<'r> {
    /// The derivation of the entry `row` holds, written under the policy
    /// `policy`, its shared part named by `shared`.
    ///
    /// # Errors
    /// The store errors when a column does not read.
    fn of(
        row: &'r sqlx::postgres::PgRow,
        policy: &'r [u8],
        shared: Option<&'r [u8]>,
    ) -> Result<Self, sqlx::Error> {
        Ok(Self {
            policy,
            shared,
            row_part: row.try_get("row_part")?,
            form: row.try_get("stored_form")?,
            entry_type: row.try_get("entry_type")?,
            ehr: row.try_get("entry_ehr")?,
            request: row.try_get::<Option<&str>, _>("request_id")?.is_some(),
            resource: row.try_get::<Option<&str>, _>("resource_id")?.is_some(),
        })
    }
}

/// The ITI-81 search tokens of the projection of `entry`, at `chain_seq`,
/// rendered under `policy`: what the index keeps of it. An entry that does
/// not render has none, metered and logged, since it cannot be served either.
#[cfg(feature = "fhir")]
pub(crate) fn entry_tokens(
    entry: &openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry,
    chain_seq: i64,
    policy: &CompiledPolicy,
) -> BTreeSet<SearchToken> {
    let projection = crate::access_log::projection::Projection {
        context: &policy.context,
        categories: &policy.categories,
    };
    match projection.record(entry, chain_seq) {
        Ok((event, subject)) => super::entries::tokens_of(
            crate::system_log::fhir::to_resource(&event, &policy.context, subject.as_deref()),
            &event,
        ),
        Err(error) => {
            crate::telemetry::metrics::metrics()
                .atna_audit_serialize_failed
                .add(1, &[]);
            tracing::warn!(
                chain_seq,
                "access-log entry indexed without search tokens: {error}"
            );
            BTreeSet::new()
        }
    }
}

#[cfg(all(test, feature = "fhir"))]
mod tests {
    use super::CATCH_UP_WAIT;
    use crate::error::ServiceError;
    use crate::system_log::AuditError;

    /// A search whose index did not catch up is unavailable, which the wire
    /// answers `503` with `Retry-After`, never a server fault.
    #[test]
    fn an_index_behind_is_refused_as_unavailable() {
        assert!(matches!(
            crate::system_log::search_refusal(AuditError::IndexBehind(CATCH_UP_WAIT)),
            ServiceError::Overloaded(_)
        ));
    }

    /// A search waiting for the running catch-up keeps no connection, so
    /// another user of the pool connects while it waits (#7031).
    #[tokio::test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the test is the other user of the pool, outside any request scope"
    )]
    async fn a_search_waiting_for_a_catch_up_keeps_no_connection() {
        let db = testkit::db().await.expect("testkit database");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(CATCH_UP_WAIT / 2)
            .connect_lazy(db.url())
            .expect("a pool of one connection, opened by its first checkout");
        let store = crate::system_log::store::AuditStore::new(pool.clone());
        let running = store.catch_up.running.lock().await;
        let waiting = tokio::spawn(crate::db::acquire::request_scope({
            let store = store.clone();
            async move { store.catch_up().await }
        }));
        while pool.size() == 0 {
            tokio::task::yield_now().await;
        }
        let other = pool.acquire().await;
        assert!(
            other.is_ok(),
            "the waiting search leaves its connection to the pool: {other:?}"
        );
        drop(other);
        drop(running);
        waiting
            .await
            .expect("the search task")
            .expect("the search catches up once the catch-up is released");
    }
}
