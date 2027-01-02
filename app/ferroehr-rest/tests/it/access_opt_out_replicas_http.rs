// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The record of an override of the EHDS Art. 10 opt-out by a query over
//! several EHRs rests on the access settings the store held when it served
//! them, on every server process of a deployment (#8936): here on a second
//! one that was not notified of the settings in force. Regulation (EU)
//! 2025/327 Art. 10(2) and Annex II 3.2 (`docs/law/eu/ehds/text.html`); that
//! a process keeps a copy of the settings is our own design.

use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::body::Body;
use ferroehr::access_eval::condition::{Asking, RequestAccess, with_request_access};
use ferroehr::access_eval::justification::Reason;
use ferroehr::access_eval::procedure::Caller;
use ferroehr::party_binding::grants::caller::facts::CallerFacts;
use ferroehr::policy_register::listen::{Listened, Listeners};
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::access_rule::SettingsCaller;
use ferroehr::service::query::request::{AqlQueryRequest, QueryAccess};
use http::{Request, StatusCode, header};
use openehr_rm::draft::access_control::terminology::{AccessDefault, CallerKind, OperationClass};
use serde_json::json;
use sqlx::PgPool;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

use crate::access_opt_out_http::{
    PURPOSE, REASON, app, basic, ehr_with_composition, opt_out, process, send,
};
use crate::access_opt_out_override_http::{of_each, overrides, query};
use crate::common::{self, BASE};
use crate::ehr_access_replicas::{unnotified, wait_until};
use crate::statement_budget::{REQUEST_SPAN, RoundTrips};

const ROWS: &str = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";

/// Two server processes over one store, and two records the second holds the
/// settings of.
struct Deployment {
    _db: testkit::TestDb,
    pool: PgPool,
    first: Router,
    second: Router,
    /// The service of the second process.
    svc: Arc<FerroEhrService>,
    /// The record whose settings each case changes.
    ehr: String,
    /// A record with the same settings throughout.
    open: String,
    /// The version of the composition of [`Self::open`].
    version: String,
}

/// The [`Deployment`], the first record opted out already when `opted`.
async fn deployment(opted: bool) -> Deployment {
    let (db, pool, first) = Box::pin(app(true)).await;
    let (svc, second) = process(&pool, true, std::convert::identity).await;
    Listeners::on(
        (*pool.connect_options()).clone(),
        &[Arc::clone(svc.ehr_access_listened())],
    )
    .spawn();
    wait_until(
        || svc.ehr_access_listened().is_listening(),
        "the listener connects",
    )
    .await;
    // Nothing from here on reaches it but what it reads itself.
    unnotified(&pool).await;
    let (ehr, vo) = ehr_with_composition(&first).await;
    let (open, other) = ehr_with_composition(&first).await;
    for (reverse, of) in [(!opted, &ehr), (true, &open)] {
        let (status, body) = opt_out(&first, of, reverse).await;
        assert_eq!(status, StatusCode::OK, "the settings: {body}");
    }
    for (ehr, vo) in [(&ehr, &vo), (&open, &other)] {
        let uri = format!("{BASE}/ehr/{ehr}/composition/{vo}");
        send(&second, "GET", &uri, "service", Some("TREAT"), None).await;
    }
    Deployment {
        _db: db,
        pool,
        first,
        second,
        svc,
        ehr,
        open,
        version: format!("{other}::localhost::1"),
    }
}

/// The emergency query `aql` on the second process records the override of
/// the opt-out the first one committed, which no notification told it of.
async fn records_what_the_store_holds(aql: &str) {
    let on = Box::pin(deployment(false)).await;
    let heard = on.svc.ehr_access_listened().notifications();
    let (status, body) = opt_out(&on.first, &on.ehr, false).await;
    assert_eq!(status, StatusCode::OK, "the opt-out: {body}");

    let (status, body) = query(&on.second, aql, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        on.svc.ehr_access_listened().notifications(),
        heard,
        "the second process was not notified"
    );
    assert_eq!(overrides(&on.pool).await, of_each(&[&on.ehr]), "{body}");
}

#[tokio::test]
async fn the_rows_of_several_ehrs_record_the_override_the_store_states() {
    Box::pin(records_what_the_store_holds(ROWS)).await;
}

#[tokio::test]
async fn a_count_over_several_ehrs_records_the_override_the_store_states() {
    let aql = "SELECT COUNT(c/uid/value) AS n FROM EHR e CONTAINS COMPOSITION c";
    Box::pin(records_what_the_store_holds(aql)).await;
}

#[tokio::test]
async fn a_distinct_over_several_ehrs_records_the_override_the_store_states() {
    let aql = "SELECT DISTINCT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    Box::pin(records_what_the_store_holds(aql)).await;
}

/// An opt-out its person took back is lifted by nobody, so a query of its
/// record leaves no override record.
#[tokio::test]
async fn an_opt_out_the_store_no_longer_holds_records_no_override() {
    let on = Box::pin(deployment(true)).await;
    let (status, body) = opt_out(&on.first, &on.ehr, true).await;
    assert_eq!(status, StatusCode::OK, "the opt-out is taken back: {body}");
    let (status, body) = query(&on.second, ROWS, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&on.ehr) && body.contains(&on.open), "{body}");
    assert_eq!(overrides(&on.pool).await, Vec::new());
}

/// While a process holds the settings in force, an emergency query over
/// several EHRs sends the statements an ordinary one sends.
#[tokio::test]
async fn an_emergency_query_over_settings_in_force_sends_no_statement_more() {
    let round_trips = RoundTrips::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(round_trips.clone()));
    let on = Box::pin(deployment(false)).await;
    let mut sent = Vec::new();
    // The first of each purpose fills the copies a request reads.
    for purpose in ["TREAT", "ETREAT", "TREAT", "ETREAT"] {
        let before = round_trips.sent();
        let (status, body) = query(&on.second, ROWS, purpose)
            .instrument(tracing::info_span!(REQUEST_SPAN))
            .await;
        assert_eq!(status, StatusCode::OK, "{purpose}: {body}");
        assert!(body.contains(&on.ehr), "{purpose}: {body}");
        sent.push(round_trips.sent() - before);
    }
    assert!(sent[2] > 0, "the statements are counted: {sent:?}");
    assert_eq!(sent[3], sent[2], "{sent:?}");
}

/// The settings of a record the cases change while a query of the second
/// process runs: each step of the seam takes one change, as long as some are
/// left, and returns once the second process was notified of it.
struct Changing {
    first: Router,
    ehr: String,
    listened: Arc<Listened>,
    /// Whether the record is opted out now.
    opted: bool,
    left: usize,
    /// The steps the query reached.
    steps: usize,
}

type Armed = Arc<Mutex<Option<Changing>>>;

/// One step of the seam: the next change of `armed`, when one is left.
async fn change(armed: Armed) {
    let next = {
        let mut held = armed.lock().unwrap_or_else(PoisonError::into_inner);
        held.as_mut().and_then(|changing| {
            changing.steps += 1;
            changing.left = changing.left.checked_sub(1)?;
            let reverse = changing.opted;
            changing.opted = !changing.opted;
            Some((
                changing.first.clone(),
                changing.ehr.clone(),
                Arc::clone(&changing.listened),
                reverse,
            ))
        })
    };
    let Some((first, ehr, listened, reverse)) = next else {
        return;
    };
    // A task of its own, outside the request's task-local state, as another
    // client's request is.
    tokio::spawn(async move {
        let heard = listened.notifications();
        let (status, body) = opt_out(&first, &ehr, reverse).await;
        assert_eq!(status, StatusCode::OK, "the change of the settings: {body}");
        wait_until(|| listened.notifications() > heard, "the notification").await;
    })
    .await
    .expect("the change of the settings");
}

/// The EHRs the access trail records an override of, whoever asked.
async fn overridden(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT ehr_id::text FROM audit.access_trail \
         WHERE resource_id = 'access-opt-out-override:ehr-wide' AND action = 'E' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("read the trail")
}

/// An emergency query over several EHRs, `changes` changes of the settings of
/// one meeting it, which is opted out before it when `opted`: the answer, its
/// `Retry-After`, that record, the overrides recorded and the steps reached.
async fn changed_while_it_runs(
    opted: bool,
    changes: usize,
) -> (StatusCode, Option<String>, String, Vec<String>, usize) {
    let armed = Armed::default();
    let next = Arc::clone(&armed);
    let step = move || change(Arc::clone(&next));
    let (_db, pool, first) = Box::pin(app(true)).await;
    let (svc, second) = process(&pool, true, |svc| svc.with_around_served_judged_seam(step)).await;
    let listened = Arc::clone(svc.ehr_access_listened());
    Listeners::on((*pool.connect_options()).clone(), &[Arc::clone(&listened)]).spawn();
    wait_until(|| listened.is_listening(), "the listener connects").await;
    let (ehr, _) = ehr_with_composition(&first).await;
    let (open, _) = ehr_with_composition(&first).await;
    for (reverse, of) in [(!opted, &ehr), (true, &open)] {
        let (status, body) = opt_out(&first, of, reverse).await;
        assert_eq!(status, StatusCode::OK, "the settings: {body}");
    }
    *armed.lock().unwrap_or_else(PoisonError::into_inner) = Some(Changing {
        first,
        ehr: ehr.clone(),
        listened,
        opted,
        left: changes,
        steps: 0,
    });

    let request = Request::post(format!("{BASE}/query/aql"))
        .header(header::AUTHORIZATION, basic("service"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(PURPOSE, "ETREAT")
        .header(REASON.0, REASON.1)
        .body(Body::from(json!({ "q": ROWS }).to_string()))
        .expect("a request");
    let (status, headers, body) = common::send(&second, request).await;
    let retry = headers.get(header::RETRY_AFTER);
    let retry = retry.map(|value| value.to_str().expect("a delay").to_owned());
    let recorded = overridden(&pool).await;
    let steps = armed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map_or(0, |changing| changing.steps);
    assert!(
        status != StatusCode::OK || body.contains(&ehr) && body.contains(&open),
        "{body}"
    );
    (status, retry, ehr, recorded, steps)
}

/// An opt-out made while the statement runs: the answer comes from a second
/// run, over that opt-out, and its record says so.
#[tokio::test]
async fn an_opt_out_made_while_an_emergency_query_runs_is_recorded_and_refuses_nobody() {
    let (status, _, ehr, recorded, steps) = Box::pin(changed_while_it_runs(false, 1)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recorded, [ehr]);
    assert_eq!(steps, 3, "before each judgement, and before the second run");
}

/// An opt-out taken back while the statement runs leaves no override record:
/// the answer comes from a second run, over none.
#[tokio::test]
async fn an_opt_out_taken_back_while_an_emergency_query_runs_records_no_override() {
    let (status, _, _, recorded, _) = Box::pin(changed_while_it_runs(true, 1)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recorded, Vec::<String>::new());
}

/// Settings that change again under the second run: the caller is asked to
/// come back, and no override is recorded, for nothing was served.
#[tokio::test]
async fn settings_that_change_again_under_the_second_run_ask_the_caller_to_come_back() {
    let (status, retry, _, recorded, steps) = Box::pin(changed_while_it_runs(false, 3)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(retry.is_some(), "the answer says when to ask again");
    assert_eq!(recorded, Vec::<String>::new());
    assert_eq!(steps, 3, "the statement ran twice");
}

/// The EHRs an emergency query records an override of when it names both
/// records of `on` as its scope and has a row of the open one alone. No route
/// of the REST API names two; the service takes them.
async fn recorded_of_two_named(on: &Deployment) -> Vec<String> {
    let (in_force, _) = on.svc.access_in_force(AccessDefault::Open);
    let access = Arc::new(RequestAccess::new(
        Caller {
            kind: CallerKind::AccessService,
            party: None,
            own_ehrs: Vec::new(),
            patient_grants_only: false,
            acts_for: Vec::new(),
            facts: CallerFacts::default(),
            administrator: false,
            settings: SettingsCaller::new(false, false, None),
            lacks_consent_reference: false,
        },
        Asking {
            operation: OperationClass::Query,
            purpose: Some("ETREAT".to_owned()),
            reason: Some(Reason::new("Unconscious at the border").expect("a reason")),
            opt_out_override: true,
            episodes: None,
        },
        in_force,
    ));
    let request = AqlQueryRequest {
        ehr_ids: [&on.ehr, &on.open]
            .map(|id| id.parse().expect("an EHR id"))
            .to_vec(),
        ehr_access: QueryAccess::OfRequest,
        ..AqlQueryRequest::default()
    };
    let aql = format!("{ROWS} WHERE c/uid/value = '{}'", on.version);
    let served = with_request_access(access, async {
        let outcome = Box::pin(on.svc.execute_aql(&aql, None, &request))
            .await
            .expect("the query");
        on.svc
            .record_served_overrides(&outcome.served_ehrs)
            .await
            .expect("the records");
        outcome.served_ehrs
    });
    let mut served = Box::pin(served).await;
    served.sort();
    let mut expected = vec![(on.ehr.clone(), 0), (on.open.clone(), 1)];
    expected.sort();
    assert_eq!(served, expected, "one record has no row");
    overridden(&on.pool).await
}

/// That nothing was found in a record is told of it too, so its override is
/// recorded by what the store holds.
#[tokio::test]
async fn a_named_record_without_a_row_records_the_override_the_store_states() {
    let on = Box::pin(deployment(false)).await;
    let (status, body) = opt_out(&on.first, &on.ehr, false).await;
    assert_eq!(status, StatusCode::OK, "the opt-out: {body}");
    assert_eq!(
        recorded_of_two_named(&on).await,
        std::slice::from_ref(&on.ehr)
    );
}

#[tokio::test]
async fn a_named_record_without_a_row_records_no_override_the_store_no_longer_states() {
    let on = Box::pin(deployment(true)).await;
    let (status, body) = opt_out(&on.first, &on.ehr, true).await;
    assert_eq!(status, StatusCode::OK, "the opt-out is taken back: {body}");
    assert_eq!(recorded_of_two_named(&on).await, Vec::<String>::new());
}
