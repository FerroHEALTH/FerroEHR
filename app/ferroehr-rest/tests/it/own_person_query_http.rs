// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A caller confined to one record (the person, a representative, an app
//! launched for one patient) queries that record and no party: a query of theirs
//! names the one EHR it reads (ITS-REST `query/Request.md` §About the `ehr_id`
//! parameter), and a party is in no EHR. What a confined caller may query is
//! our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferroehr::service::FerroEhrService;
use http::{Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_evaluator_patient_http::{
    AUDIENCE, EHR_OTHER, EHR_OWN, ISSUER, SUBJECT, patient, rest_config, seed_ehr, seed_own,
};
use crate::common::{self, BASE};
use crate::representation_http::{Recorded, STRANGER, ehr, family, representative, router, stored};

/// The queries that read a party.
const PARTIES: [&str; 6] = [
    "SELECT p/uid/value, p/name/value FROM PERSON p",
    "SELECT p FROM PARTY p",
    "SELECT p/uid/value, i/name/value FROM PERSON p CONTAINS PARTY_IDENTITY i",
    "SELECT o/uid/value FROM ROLE o",
    "SELECT r/uid/value FROM PARTY_RELATIONSHIP r",
    "SELECT p/uid/value, e/ehr_id/value FROM PERSON p CONTAINS EHR e",
];
/// The one of them that joins two stores, which the server runs ad hoc and does
/// not store.
const JOINED: usize = 5;
/// A query over the EHRs.
const RECORDS: &str = "SELECT e/ehr_id/value FROM EHR e";

/// The name a query is stored under.
fn stored_name(index: usize) -> String {
    format!("org.openehr.test::own_person_{index}")
}

/// Stores every query of these cases through an app with no authentication.
async fn store_queries(svc: &Arc<FerroEhrService>) {
    let app = common::build_with(common::api_config(false), Arc::clone(svc)).await;
    for (index, aql) in PARTIES.into_iter().chain([RECORDS]).enumerate() {
        if index == JOINED {
            continue;
        }
        let name = stored_name(index);
        let req = common::req("PUT", format!("{BASE}/definition/query/{name}"))
            .header(http::header::CONTENT_TYPE, "text/plain")
            .body(aql)
            .build();
        let (status, _, said) = common::send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{aql}: {said}");
    }
}

/// How a request names its EHR.
#[derive(Debug, Clone, Copy)]
struct Scope<'a> {
    /// The lines of the `openehr-ehr-id` header.
    header: &'a [&'a str],
    /// The `ehr_id` query parameter.
    parameter: Option<&'a str>,
}

/// Runs query `index`, whose text is `aql`, as `credential` in each of the
/// four forms the QUERY API has, [`JOINED`] in the two ad hoc ones; the status and the body of each.
async fn run(
    app: &Router,
    credential: &str,
    (index, aql): (usize, &str),
    scope: Scope<'_>,
) -> Vec<(StatusCode, String)> {
    let name = stored_name(index);
    let parameter = scope
        .parameter
        .map_or_default(|ehr| format!("ehr_id={}", urlencoding::encode(ehr)));
    let adhoc = json!({ "q": aql }).to_string();
    let forms = [
        (
            "GET",
            format!("/query/aql?q={}&{parameter}", urlencoding::encode(aql)),
            String::new(),
        ),
        ("POST", format!("/query/aql?{parameter}"), adhoc),
        ("GET", format!("/query/{name}?{parameter}"), String::new()),
        (
            "POST",
            format!("/query/{name}?{parameter}"),
            "{}".to_owned(),
        ),
    ];
    let mut answers = Vec::new();
    let count = if index == JOINED { 2 } else { forms.len() };
    for (method, path, body) in forms.into_iter().take(count) {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("{BASE}{}", path.trim_end_matches(['?', '&'])))
            .header("authorization", credential)
            .header("content-type", "application/json");
        for line in scope.header {
            req = req.header("openehr-ehr-id", *line);
        }
        let req = req.body(Body::from(body)).expect("request");
        let (status, _, said) = common::send(app, req).await;
        answers.push((status, said));
    }
    answers
}

/// Asserts that `credential`, confined to `own`, reads no party however it
/// names its EHR, and its own EHR when it names it.
async fn assert_reads_no_party(app: &Router, pool: &PgPool, credential: &str, own: &str) {
    let persons: Vec<uuid::Uuid> =
        sqlx::query_scalar("SELECT vo_id FROM party.vo_head WHERE kind = 'PERSON'")
            .fetch_all(pool)
            .await
            .expect("the stored PERSONs");
    assert!(persons.len() > 1, "another PERSON is stored");
    let (named, second) = ([own], ["", own]);
    let header = |header| Scope {
        header,
        parameter: None,
    };
    let parameter = |parameter| Scope {
        header: &[],
        parameter: Some(parameter),
    };
    let unread = [
        header(&[""]),
        header(&["", ""]),
        header(&["  "]),
        header(&second),
        header(&["no-ehr"]),
        parameter(""),
        parameter("no-ehr"),
    ];
    for query in PARTIES.into_iter().chain([RECORDS]).enumerate() {
        for scope in unread {
            for (status, said) in run(app, credential, query, scope).await {
                assert_eq!(
                    status,
                    StatusCode::BAD_REQUEST,
                    "{} {scope:?}: {said}",
                    query.1
                );
            }
        }
        for (status, said) in run(app, credential, query, header(&[])).await {
            assert_eq!(status, StatusCode::FORBIDDEN, "{}: {said}", query.1);
        }
    }
    for scope in [header(&named), parameter(own)] {
        for query in PARTIES.into_iter().enumerate() {
            for (status, said) in run(app, credential, query, scope).await {
                assert_eq!(
                    status,
                    StatusCode::BAD_REQUEST,
                    "{} {scope:?}: {said}",
                    query.1
                );
                assert!(
                    !persons.iter().any(|id| said.contains(&id.to_string())),
                    "{}: {said}",
                    query.1
                );
            }
        }
        for (status, said) in run(app, credential, (PARTIES.len(), RECORDS), scope).await {
            assert_eq!(status, StatusCode::OK, "{RECORDS} {scope:?}: {said}");
            let served: Value = serde_json::from_str(&said).expect("a RESULT_SET");
            assert_eq!(served["rows"], json!([[own]]), "{scope:?}");
        }
    }
}

/// The person themself, and an app of a professional launched for one patient.
#[tokio::test]
async fn a_person_and_an_app_of_one_patient_read_no_party_in_a_query() {
    let (pg, pool) = common::migrated_pool().await;
    common::bind_subjects(&pool, &[(ISSUER, SUBJECT)]).await;
    let svc = Arc::new(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    ));
    let seed = common::build_with(common::api_config(false), Arc::clone(&svc)).await;
    seed_own(&seed, &pg.pool()).await;
    seed_ehr(&seed, EHR_OTHER).await;
    store_queries(&svc).await;
    let app = common::build_with(rest_config(), svc).await;

    let one_patient = common::bearer(&json!({
        "sub": SUBJECT, "iss": ISSUER, "aud": AUDIENCE, "ehrId": EHR_OWN,
        "exp": jiff::Timestamp::now().as_second() + 3600,
        "scope": "patient/composition-*.crud patient/aql-*.s",
    }));
    for credential in [patient(Some(EHR_OWN)), one_patient] {
        assert_reads_no_party(&app, &pool, &credential, EHR_OWN).await;
    }

    let professional = common::bearer(&json!({
        "sub": SUBJECT, "iss": ISSUER, "aud": AUDIENCE,
        "exp": jiff::Timestamp::now().as_second() + 3600,
    }));
    let every = Scope {
        header: &[],
        parameter: None,
    };
    for (status, said) in run(&app, &professional, (0, PARTIES[0]), every).await {
        assert_eq!(status, StatusCode::OK, "a professional: {said}");
        let served: Value = serde_json::from_str(&said).expect("a RESULT_SET");
        let rows = served["rows"].as_array().expect("rows").len();
        assert!(rows > 1, "a professional reads each PERSON: {said}");
    }
}

/// A representative of one person.
#[tokio::test]
async fn a_representative_reads_no_party_in_a_query() {
    let (_db, pool) = common::migrated_pool().await;
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
            .with_binding_mapping(crate::party_binding_http::mapping()),
    );
    let family = family(&svc).await;
    stored(&svc, &family).await;
    ehr(&svc, Some(STRANGER)).await;
    store_queries(&svc).await;
    let app = router(svc, Arc::new(Recorded::of(&family))).await;
    let credential = representative(&family.ehr);
    assert_reads_no_party(&app, &pool, &credential, &family.ehr).await;
}
