// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The record of an override of the EHDS Art. 10 opt-out, on the answers whose request path
//! names no EHR (#8920).
//!
//! Regulation (EU) 2025/327 Art. 10(2) lets an emergency override the opt-out under rules and
//! safeguards, Art. 9(1) lets the person read of each access, and Annex II 3.2 logs each one
//! (`docs/law/eu/ehds/text.html`). The store holds the record before the answer leaves, so each
//! case reads it at once. No openEHR spec governs the record: our own design/extension.

use std::time::{Duration, Instant};

use axum::Router;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::linkage::cohort::config::CohortConfig;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

use crate::access_opt_out_http::{app, app_with, ehr_with_composition, opt_out, send};
use crate::common::{self, BASE, EXT};
use crate::statement_budget::{REQUEST_SPAN, RoundTrips};

/// The EHR, the caller and the reason of each override record, by EHR.
pub(crate) async fn overrides(pool: &PgPool) -> Vec<(String, String, String)> {
    sqlx::query_as(
        "SELECT ehr_id::text, principal, justification ->> 'reason' FROM audit.access_trail \
         WHERE resource_id = 'access-opt-out-override:ehr-wide' AND action = 'E' \
           AND justification ->> 'kind' = 'emergency' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("read the trail")
}

/// The override record of each of `ehrs`.
pub(crate) fn of_each(ehrs: &[&String]) -> Vec<(String, String, String)> {
    let mut records: Vec<_> = ehrs
        .iter()
        .map(|ehr| {
            (
                (*ehr).clone(),
                "service".to_owned(),
                "Unconscious at the border".to_owned(),
            )
        })
        .collect();
    records.sort();
    records
}

/// The answer of the access service's query `aql` for `purpose`.
pub(crate) async fn query(app: &Router, aql: &str, purpose: &str) -> (StatusCode, String) {
    let body = Some(("application/json", json!({ "q": aql }).to_string()));
    let uri = format!("{BASE}/query/aql");
    send(app, "POST", &uri, "service", Some(purpose), body).await
}

/// An EHR with a composition whose person opted out, and that composition.
async fn opted_out(app: &Router) -> (String, String) {
    let (ehr, vo) = ehr_with_composition(app).await;
    assert_eq!(opt_out(app, &ehr, false).await.0, StatusCode::OK);
    (ehr, vo)
}

#[tokio::test]
async fn a_query_under_the_override_records_it() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = opted_out(&app).await;
    let uri = format!(
        "{BASE}/query/aql?ehr_id={ehr}\
         &q=SELECT%20c/uid/value%20FROM%20EHR%20e%20CONTAINS%20COMPOSITION%20c"
    );
    let (status, body) = send(&app, "GET", &uri, "service", Some("ETREAT"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&vo), "the override is answered: {body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

#[tokio::test]
async fn a_query_under_the_override_that_finds_nothing_records_it() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, _) = opted_out(&app).await;
    let uri = format!(
        "{BASE}/query/aql?ehr_id={ehr}&q=SELECT%20c/uid/value%20FROM%20EHR%20e%20CONTAINS%20\
         COMPOSITION%20c%5BopenEHR-EHR-COMPOSITION.none.v1%5D"
    );
    let (status, body) = send(&app, "GET", &uri, "service", Some("ETREAT"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(answer["rows"], json!([]), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

#[tokio::test]
async fn a_query_that_names_its_ehr_in_its_text_records_the_override() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = opted_out(&app).await;
    let aql = format!(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = '{ehr}'"
    );
    let (status, body) = query(&app, &aql, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&vo), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

#[tokio::test]
async fn a_query_over_several_ehrs_records_the_override_of_each_opted_out_one() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (first, _) = opted_out(&app).await;
    let (second, _) = opted_out(&app).await;
    let (open, _) = ehr_with_composition(&app).await;
    let aql = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let (status, body) = query(&app, aql, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for ehr in [&first, &second, &open] {
        assert!(body.contains(ehr.as_str()), "{body}");
    }
    assert_eq!(overrides(&pool).await, of_each(&[&first, &second]));
}

#[tokio::test]
async fn a_count_over_several_ehrs_records_the_override_of_each_opted_out_one() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, _) = opted_out(&app).await;
    ehr_with_composition(&app).await;
    let aql = "SELECT COUNT(c/uid/value) AS n FROM EHR e CONTAINS COMPOSITION c";
    let (status, body) = query(&app, aql, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(answer["rows"], json!([[2]]), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

/// The access service's queries of this EHR in the access log, the override records aside, once
/// one has landed.
async fn queries_of(pool: &PgPool, ehr: &str) -> i64 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let found: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.access_trail WHERE ehr_id::text = $1 \
             AND principal = 'service' AND resource_id IS DISTINCT FROM \
             'access-opt-out-override:ehr-wide'",
        )
        .bind(ehr)
        .fetch_one(pool)
        .await
        .expect("read the trail");
        if found > 0 {
            return found;
        }
        assert!(Instant::now() < deadline, "no access entry of {ehr} landed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The query of `select` over the documents of an archetype nobody uses, in the EHR `ehr` its
/// text names.
fn finds_nothing(select: &str, ehr: &str) -> String {
    format!(
        "SELECT {select} FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.none.v1] \
         WHERE e/ehr_id/value = '{ehr}'"
    )
}

#[tokio::test]
async fn a_query_that_names_its_ehr_in_its_text_and_finds_nothing_records_the_override() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, _) = opted_out(&app).await;
    let (status, body) = query(&app, &finds_nothing("c/uid/value", &ehr), "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(answer["rows"], json!([]), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
    assert_eq!(queries_of(&pool, &ehr).await, 1);
}

#[tokio::test]
async fn a_count_of_nothing_in_the_ehr_its_text_names_records_the_override() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, _) = opted_out(&app).await;
    let aql = finds_nothing("COUNT(c/uid/value) AS n", &ehr);
    let (status, body) = query(&app, &aql, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(answer["rows"], json!([[0]]), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
    assert_eq!(queries_of(&pool, &ehr).await, 1);
}

/// An id that names no EHR has no opt-out to lift, so its query is answered with no row and
/// leaves no override record.
#[tokio::test]
async fn a_query_whose_text_names_no_ehr_of_the_store_records_no_override() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let absent = "9d2f3c1e-7a54-4b0e-8f11-2c6d5e4a3b21";
    let (status, body) = query(&app, &finds_nothing("c/uid/value", absent), "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(answer["rows"], json!([]), "{body}");
    assert_eq!(overrides(&pool).await, Vec::new());
}

/// The problem details `body` without `instance`, the id of the one occurrence (RFC 9457 §3.1.5).
fn problem(body: &str) -> Value {
    let mut problem: Value = serde_json::from_str(body).expect("problem details");
    let occurrence = problem
        .as_object_mut()
        .and_then(|members| members.remove("instance"));
    assert!(occurrence.is_some(), "{body}");
    problem
}

/// A query whose result cannot say whom it served is refused in an emergency that may lift an
/// opt-out, the same whether or not anybody opted out, and answered without the emergency.
#[tokio::test]
async fn an_emergency_query_that_cannot_say_whom_it_served_is_refused_by_its_shape() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (_, open) = ehr_with_composition(&app).await;
    let shapes = [
        "SELECT DISTINCT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
        "SELECT DISTINCT c/uid/value FROM COMPOSITION c",
        "SELECT DISTINCT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         WHERE e/ehr_status/subject/external_ref/id/value = 'nobody'",
        "SELECT DISTINCT e/ehr_id/value FROM EHR e CONTAINS (COMPOSITION c OR COMPOSITION d)",
    ];
    let mut before = Vec::new();
    for aql in shapes {
        let (status, body) = query(&app, aql, "ETREAT").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{aql}: {body}");
        let told = [
            "`ehr_id`",
            "`openehr-ehr-id`",
            "`e/ehr_id/value` without DISTINCT",
        ];
        assert!(told.iter().all(|part| body.contains(part)), "{aql}: {body}");
        before.push(problem(&body));
    }
    let (_, vo) = opted_out(&app).await;
    for (aql, before) in shapes.into_iter().zip(before) {
        let (status, body) = query(&app, aql, "ETREAT").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{aql}: {body}");
        assert_eq!(problem(&body), before, "{aql}");
    }
    let (status, body) = query(&app, shapes[0], "TREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&open) && !body.contains(&vo), "{body}");
    assert_eq!(overrides(&pool).await, Vec::new());
}

#[tokio::test]
async fn a_distinct_that_selects_the_ehr_id_records_the_override_of_each_opted_out_one() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = opted_out(&app).await;
    let (open, _) = ehr_with_composition(&app).await;
    let aql = "SELECT DISTINCT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let (status, body) = query(&app, aql, "ETREAT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&vo) && body.contains(&open), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

#[tokio::test]
async fn a_distinct_whose_request_names_the_ehr_records_the_override() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = opted_out(&app).await;
    let uri = format!(
        "{BASE}/query/aql?ehr_id={ehr}\
         &q=SELECT%20DISTINCT%20c/uid/value%20FROM%20EHR%20e%20CONTAINS%20COMPOSITION%20c"
    );
    let (status, body) = send(&app, "GET", &uri, "service", Some("ETREAT"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&vo), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

#[tokio::test]
async fn a_stored_query_under_the_override_records_it() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = opted_out(&app).await;
    let aql = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let definition = format!("{BASE}/definition/query/org.example::documents/1.0.0");
    let text = Some(("text/plain", aql.to_owned()));
    let (status, body) = send(&app, "PUT", &definition, "root", None, text).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let uri = format!("{BASE}/query/org.example::documents?ehr_id={ehr}");
    let (status, body) = send(&app, "GET", &uri, "service", Some("ETREAT"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&vo), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

/// A caller who may override an opt-out, asking in an emergency where there is none to lift,
/// leaves no override record and sends the statements an ordinary query sends.
#[tokio::test]
async fn a_query_that_lifts_no_opt_out_costs_and_records_nothing() {
    let round_trips = RoundTrips::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(round_trips.clone()));
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = ehr_with_composition(&app).await;
    let aql = format!(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = '{ehr}'"
    );
    let mut sent = Vec::new();
    // The first of each purpose fills the copies a request reads.
    for purpose in ["TREAT", "ETREAT", "TREAT", "ETREAT"] {
        let before = round_trips.sent();
        let (status, body) = query(&app, &aql, purpose)
            .instrument(tracing::info_span!(REQUEST_SPAN))
            .await;
        assert_eq!(status, StatusCode::OK, "{purpose}: {body}");
        assert!(body.contains(&vo), "{purpose}: {body}");
        sent.push(round_trips.sent() - before);
    }
    assert!(sent[2] > 0, "the statements are counted: {sent:?}");
    assert_eq!(
        sent[3], sent[2],
        "an emergency that lifts nothing: {sent:?}"
    );
    assert_eq!(overrides(&pool).await, Vec::new());
}

/// A query whose override record cannot be written is not answered, as on every other route.
#[tokio::test]
async fn a_query_whose_override_cannot_be_recorded_is_not_answered() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let (ehr, vo) = opted_out(&app).await;
    sqlx::raw_sql(
        "CREATE FUNCTION audit.no_override() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
           IF strpos(NEW::text, 'access-opt-out-override') > 0 THEN \
             RAISE EXCEPTION 'no override record'; \
           END IF; RETURN NEW; END $$; \
         CREATE TRIGGER no_override BEFORE INSERT ON audit.access_log_entry \
           FOR EACH ROW EXECUTE FUNCTION audit.no_override();",
    )
    .execute(&pool)
    .await
    .expect("the trigger");
    let aql = format!(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = '{ehr}'"
    );
    let (status, body) = query(&app, &aql, "ETREAT").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(!body.contains(&vo), "nothing of the record is told: {body}");
    assert_eq!(overrides(&pool).await, Vec::new());
}

/// An EHR with a composition for `subject`, whose person opted out.
async fn opted_out_naming(app: &Router, subject: &str) -> String {
    let status = Some(("application/json", common::subject_status(subject)));
    let uri = format!("{BASE}/ehr");
    let (created, body) = send(app, "POST", &uri, "clinician", None, status).await;
    assert_eq!(created, StatusCode::CREATED, "{body}");
    let ehr = serde_json::from_str::<Value>(&body).expect("an EHR")["ehr_id"]["value"]
        .as_str()
        .expect("its id")
        .to_owned();
    let document = common::ips_canonical_composition().to_string();
    let uri = format!("{BASE}/ehr/{ehr}/composition");
    let document = Some(("application/json", document));
    let (created, body) = send(app, "POST", &uri, "clinician", None, document).await;
    assert_eq!(created, StatusCode::CREATED, "{body}");
    assert_eq!(opt_out(app, &ehr, false).await.0, StatusCode::OK);
    ehr
}

#[tokio::test]
async fn a_look_up_by_subject_under_the_override_records_it() {
    let (_db, pool, app) = Box::pin(app(true)).await;
    let ehr = opted_out_naming(&app, "override-subject").await;
    let uri = format!(
        "{BASE}/ehr?subject_id=override-subject&subject_namespace={}",
        common::TEST_SUBJECTS
    );
    let (status, body) = send(&app, "GET", &uri, "service", Some("TREAT"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(overrides(&pool).await, Vec::new());
    let (status, body) = send(&app, "GET", &uri, "service", Some("ETREAT"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&ehr), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}

/// A cohort too small to be answered was read all the same: the override is recorded, and the
/// answer names neither the EHR nor its opt-out.
#[tokio::test]
async fn a_withheld_cohort_records_the_override_and_tells_nothing_of_it() {
    let small = |service: FerroEhrService| {
        service
            .with_ehr_index(EhrIndexProvider::Local)
            .with_cohort(CohortConfig {
                small_cell_threshold: 2,
                subjects: true,
                ..CohortConfig::default()
            })
    };
    let (_db, pool, app) = Box::pin(app_with(true, small)).await;
    let ehr = opted_out_naming(&app, "override-cohort").await;
    let body = json!({
        "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
        "subjects": [{ "id": "override-cohort", "namespace": common::TEST_SUBJECTS }],
    })
    .to_string();
    let uri = format!("{EXT}/query/cohort");
    let body = Some(("application/json", body));
    let (status, body) = send(&app, "POST", &uri, "service", Some("ETREAT"), body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: Value = serde_json::from_str(&body).expect("a RESULT_SET");
    assert_eq!(
        answer["meta"]["cohort"]["suppressed"],
        json!(true),
        "{body}"
    );
    assert_eq!(answer["rows"], json!([]), "{body}");
    assert!(!body.contains(&ehr) && !body.contains("opt"), "{body}");
    assert_eq!(overrides(&pool).await, of_each(&[&ehr]));
}
