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

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use http::StatusCode;
use serde_json::json;
use tracing::Instrument as _;
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

use ferroehr::db::pool::SESSION_SETUP_SPAN;

use crate::common::{self, BASE, EXT};
use crate::hospital::world::{
    PATIENTS, PURPOSE, World, addressed, call, care, credential, day, party_ref, text,
};

/// The subjects put in another team's care between the two measurements.
const CENSUS: usize = 30;

/// The measured queries at each census.
const REQUESTS: i64 = 5;

/// Counts the statements sent inside a [`super::REQUEST_SPAN`] span and
/// outside a connection's session setup, and the rows they returned or
/// changed.
#[derive(Clone, Default)]
struct Sent(Arc<AtomicU64>, Arc<AtomicU64>);

/// The rows one `sqlx::query` event reports, returned and changed.
#[derive(Default)]
struct Rows(u64);

impl tracing::field::Visit for Rows {
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        if matches!(field.name(), "rows_returned" | "rows_affected") {
            self.0 += value;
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
            self.0.fetch_add(1, Ordering::Relaxed);
            self.1.fetch_add(rows.0, Ordering::Relaxed);
        }
    }
}

impl Sent {
    /// The statements and the rows counted so far.
    fn now(&self) -> (u64, u64) {
        (
            self.0.load(Ordering::Relaxed),
            self.1.load(Ordering::Relaxed),
        )
    }
}

/// Dr Jansen's query of every `PARTY_RELATIONSHIP`, declaring treatment:
/// the statements and the rows of [`REQUESTS`] of them, after one more
/// sent outside the count.
async fn measured(world: &World, sent: &Sent) -> (u64, u64) {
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
        super::drained(&world.pool).await;
    };
    query(false).await;
    let before = sent.now();
    for _ in 0..REQUESTS {
        query(true).await;
    }
    let after = sent.now();
    (after.0 - before.0, after.1 - before.1)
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
        let created = call(
            &world.app,
            "client:adt",
            "POST",
            &format!("{EXT}/care_relationship?subject_id={person}&subject_namespace=demographic"),
            None,
            Some(&addressed(relationship)),
        )
        .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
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
    super::listening(&world.db, &world.svc).await;
    let (small_calls, small_rows) = measured(&world, &sent).await;
    census(&world).await;
    let (large_calls, large_rows) = measured(&world, &sent).await;
    assert!(small_calls > 0, "the requests' statements are counted");
    assert_eq!(
        large_calls, small_calls,
        "the statements grew with the census: {small_calls} at the start, {large_calls} after \
         {CENSUS} more subjects in care"
    );
    assert_eq!(
        large_rows, small_rows,
        "the rows read grew with the census: {small_rows} at the start, {large_rows} after \
         {CENSUS} more subjects in care"
    );
}
