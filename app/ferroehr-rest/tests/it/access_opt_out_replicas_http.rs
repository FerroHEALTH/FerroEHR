// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The record of an override of the EHDS Art. 10 opt-out by a query over
//! several EHRs rests on the access settings the store held when it served
//! them, on every server process of a deployment (#8936): here on a second
//! one that was not notified of the settings in force. Regulation (EU)
//! 2025/327 Art. 10(2) and Annex II 3.2 (`docs/law/eu/ehds/text.html`); that
//! a process keeps a copy of the settings is our own design.

use std::sync::Arc;

use axum::Router;
use ferroehr::policy_register::listen::Listeners;
use ferroehr::service::FerroEhrService;
use http::StatusCode;
use sqlx::PgPool;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

use crate::access_opt_out_http::{app, ehr_with_composition, opt_out, process, send};
use crate::access_opt_out_override_http::{of_each, overrides, query};
use crate::common::BASE;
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
