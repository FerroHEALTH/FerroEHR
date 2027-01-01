// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a demographic query over `PARTY_RELATIONSHIP` costs as the care
//! census grows (#7223): a clinician who reads only the subjects she cares
//! for has her care relationships judged before the statement, so the
//! statements of her query, and the rows they return, stay the same when the
//! store holds many more subjects in other carers' care. The statements are
//! counted in process, as the requests send them, so the background lanes
//! of the server beside them count for nothing (#7302). No openEHR spec
//! governs the statements of a request: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use http::StatusCode;
use serde_json::json;
use tracing::Instrument as _;
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

use ferroehr::db::pool::SESSION_SETUP_SPAN;
use ferroehr::policy_register::listen::Listened;

use crate::common::{self, BASE};
use crate::hospital::world::{
    PATIENTS, PURPOSE, World, call, care, credential, day, party_ref, relate, text,
};

/// The subjects put in another team's care between the two measurements.
const CENSUS: usize = 30;

/// The measured queries at each census.
const REQUESTS: i64 = 5;

/// The queries sent before the measured ones.
// NOTE: our own design (#5783), a text is kept from its third request on (`aql::sql::shape`) and
// runs in a transaction before, so both counts are of a kept one.
const SIGHTINGS: i64 = 2;

/// Counts the statements sent inside a [`super::REQUEST_SPAN`] span and
/// outside a connection's session setup, each by its text, which holds a
/// parameter in the place of every value, and the rows they returned or changed.
#[derive(Clone, Default)]
pub(super) struct Sent(Arc<Mutex<Counts>>);

/// What [`Sent`] counts.
#[derive(Clone, Default)]
pub(super) struct Counts {
    /// The calls of each statement.
    calls: BTreeMap<String, u64>,
    /// The rows of all of them.
    pub(super) rows: u64,
}

impl Counts {
    /// What was counted since `before`.
    pub(super) fn since(mut self, before: &Self) -> Self {
        for (statement, calls) in &before.calls {
            if let Some(now) = self.calls.get_mut(statement) {
                *now -= calls;
            }
        }
        self.calls.retain(|_, calls| *calls > 0);
        self.rows -= before.rows;
        self
    }

    /// The calls of every statement together.
    pub(super) fn total(&self) -> u64 {
        self.calls.values().sum()
    }

    /// The statements `other` called another number of times, with both numbers.
    fn differs(&self, other: &Self) -> Vec<(String, u64, u64)> {
        let called = |counts: &Self, statement: &str| {
            counts.calls.get(statement).copied().unwrap_or_default()
        };
        let mut statements: Vec<&String> = self.calls.keys().chain(other.calls.keys()).collect();
        statements.sort();
        statements.dedup();
        statements
            .into_iter()
            .map(|statement| {
                (
                    statement.clone(),
                    called(self, statement),
                    called(other, statement),
                )
            })
            .filter(|(_, before, after)| before != after)
            .collect()
    }
}

/// The rows one `sqlx::query` event reports, returned and changed, and its statement.
#[derive(Default)]
struct Rows(u64, String);

impl tracing::field::Visit for Rows {
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        if matches!(field.name(), "rows_returned" | "rows_affected") {
            self.0 += value;
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if matches!(field.name(), "summary" | "db.statement") && value.len() > self.1.len() {
            value.clone_into(&mut self.1);
        }
    }

    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
}

impl<S> tracing_subscriber::Layer<S> for Sent
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        if event.metadata().target() != "sqlx::query" {
            return;
        }
        let Some(scope) = ctx.event_scope(event) else {
            return;
        };
        let names: Vec<&str> = scope.map(|span| span.name()).collect();
        if names.contains(&super::REQUEST_SPAN) && !names.contains(&SESSION_SETUP_SPAN) {
            let mut rows = Rows::default();
            event.record(&mut rows);
            let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            *counts.calls.entry(rows.1).or_default() += 1;
            counts.rows += rows.0;
        }
    }
}

impl Sent {
    /// The statements and the rows counted so far.
    pub(super) fn now(&self) -> Counts {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Waits until every transaction older than the newest stamp of the grants and the
/// bindings has ended, and has the grants copy read again. Until then no snapshot
/// proves a copy current, and each request reads the stamps themselves; the
/// transactions are those of every database of the server (PostgreSQL 19,
/// "Transaction ID and Snapshot Information Functions").
async fn proven(world: &World) {
    const PROVEN: &str = "SELECT /* statement_budget_own */ \
         pg_snapshot_xmin(pg_current_snapshot())::text::bigint \
             > greatest(party.binding_grant_newest(), party.binding_newest())";
    let ended = async {
        while !sqlx::query_scalar::<_, bool>(PROVEN)
            .fetch_one(&world.pool)
            .await
            .expect("the stamps and the oldest transaction")
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(120), ended)
        .await
        .expect("the older transactions of the server end");
    world.svc.grants().refresh().await.expect("the grants read");
}

/// Dr Jansen's query of every `PARTY_RELATIONSHIP`, declaring treatment:
/// the statements and the rows of [`REQUESTS`] of them, after [`SIGHTINGS`]
/// sent outside the count. The changes the writes before them announced have
/// reached the server's copies when the first is sent, so what they made stale
/// is read again there and in no counted request, and it moves the copy of the
/// bindings to a snapshot that proves it (#8676).
async fn measured(world: &World, barrier: &Listened, sent: &Sent) -> Counts {
    let body = json!({ "q": "SELECT r/uid/value FROM PARTY_RELATIONSHIP r" }).to_string();
    let body = &body;
    let query = |counted: bool| async move {
        let request = common::send(
            &world.app,
            common::req("POST", format!("{BASE}/query/aql"))
                .auth(credential("jansen"))
                .accept("application/json")
                .header(PURPOSE, "TREAT")
                .json(body.clone())
                .build(),
        );
        let (status, _, answer) = if counted {
            request
                .instrument(tracing::info_span!(super::REQUEST_SPAN))
                .await
        } else {
            request.await
        };
        assert_eq!(status, StatusCode::OK, "{answer}");
        super::settled(&world.pool, barrier, &world.svc).await;
    };
    super::settled(&world.pool, barrier, &world.svc).await;
    proven(world).await;
    for _ in 0..SIGHTINGS {
        query(false).await;
    }
    let before = sent.now();
    for _ in 0..REQUESTS {
        query(true).await;
    }
    sent.now().since(&before)
}

/// Puts [`CENSUS`] new patients, each with an EHR, in the psychiatry team's
/// care, which Dr Jansen is no member of.
async fn census(world: &World) {
    for n in 0..CENSUS {
        let person = common::shipped_patient(
            &world.svc,
            (PATIENTS, &format!("census-{n}-login")),
            &format!("Census Patient {n}"),
        )
        .await;
        ehr_of(world, &person).await;
        let relationship = care(
            "ATND",
            &person,
            &world.teams["Psychiatry"],
            (&day(-1), None),
        );
        relate(world, &relationship).await;
    }
}

/// `root` creates the EHR whose subject is the `PERSON` `person`, declaring
/// the hospital's operations, which the policy asks of every write.
async fn ehr_of(world: &World, person: &str) {
    let status = json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": text("EHR Status"),
        "subject": { "_type": "PARTY_SELF", "external_ref": party_ref("PERSON", person) },
        "is_queryable": true,
        "is_modifiable": true
    });
    let created = call(
        &world.app,
        "root",
        "POST",
        &format!("{BASE}/ehr"),
        Some("HOPERAT"),
        Some(&status),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "EHR: {}", created.body);
}

/// A clinician's demographic query costs the same statements and returns
/// the same rows whatever the size of the care census.
#[tokio::test]
async fn a_care_relationship_query_costs_what_the_caller_reads_not_the_census() {
    let sent = Sent::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(sent.clone()));
    let world = Box::pin(crate::hospital::build::world()).await;
    let barrier = super::listening_at(world.db.url(), &world.svc).await;
    let small = measured(&world, &barrier, &sent).await;
    census(&world).await;
    let large = measured(&world, &barrier, &sent).await;
    let (small_calls, large_calls) = (small.total(), large.total());
    let (small_rows, large_rows) = (small.rows, large.rows);
    assert!(small_calls > 0, "the requests' statements are counted");
    assert_eq!(
        large_calls,
        small_calls,
        "the statements grew with the census: {small_calls} at the start, {large_calls} after \
         {CENSUS} more subjects in care; each as (statement, before, after): {:#?}",
        small.differs(&large)
    );
    assert_eq!(
        large_rows, small_rows,
        "the rows read grew with the census: {small_rows} at the start, {large_rows} after \
         {CENSUS} more subjects in care"
    );
}
