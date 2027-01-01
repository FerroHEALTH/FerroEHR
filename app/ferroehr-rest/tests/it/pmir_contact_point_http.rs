// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which record a contact point reaches by a patient number the feed wrote on the `PERSON`
//! of a patient with a sign-in (#8867): the one it reached before while a merge waits, and
//! none once the Registry takes the number off. PMIR 1.6.0 §2:3.93.4.1.3 leaves the
//! Consumer's handling to its capabilities: our own design.

use axum::Router;
use http::StatusCode;
use serde_json::json;

use crate::basic_person_scopes_http::RECORDS;
use crate::contact_point_http::{PROVIDER, eprescription, send, serve_over, token_for};
use crate::pmir_signed_in_http::{NATIONAL, Reader, Somebody, World, indexed};
use crate::policy_fixture::shipped_mapping;

/// A server over the store of `w` that trusts a contact point.
async fn contact_point(w: &World) -> Router {
    let pool = w.pool();
    let svc = indexed(&pool).with_binding_mapping(shipped_mapping());
    Box::pin(serve_over(eprescription(24), &pool, svc)).await.1
}

/// What the contact point is answered for a read and a query of the record of `record`,
/// asked with the number of `patient`.
async fn asked(app: &Router, patient: &Somebody, record: &Somebody) -> [(StatusCode, String); 2] {
    let credential = token_for((NATIONAL, Some(patient.number)), PROVIDER, &json!({}));
    let read = format!("/ehr/{}", record.ehr);
    let aql = urlencoding::encode(RECORDS);
    let query = format!("/query/aql?ehr_id={}&q={aql}", record.ehr);
    [
        send(app, "GET", &read, &credential, None).await,
        send(app, "GET", &query, &credential, None).await,
    ]
}

/// Holds that the number of each of `w` opens their own record alone, and that a query of
/// the other's is refused as the read is.
async fn assert_own_alone(app: &Router, w: &World, when: &str) {
    for (one, other) in [(&w.eva, &w.ben), (&w.ben, &w.eva)] {
        let [read, query] = asked(app, one, one).await;
        assert_eq!(read.0, StatusCode::OK, "{when}: {}", read.1);
        assert!(
            !query.1.contains("trc-patient-mismatch"),
            "{when}: {query:?}"
        );
        assert_closed(app, one, other, when).await;
    }
}

/// Holds that the number of `one` opens the record of `other` in neither a read nor a query.
async fn assert_closed(app: &Router, one: &Somebody, other: &Somebody, when: &str) {
    for (status, body) in asked(app, one, other).await {
        assert_eq!(status, StatusCode::NOT_FOUND, "{when}: {body}");
        assert!(body.contains("trc-patient-mismatch"), "{when}: {body}");
    }
}

#[tokio::test]
async fn a_contact_point_reaches_what_it_reached_while_a_merge_waits() {
    for (eva, ben) in [
        (Reader::Themself, Reader::Nobody),
        (Reader::Nobody, Reader::Representative),
    ] {
        let w = World::known(eva, ben).await;
        let app = contact_point(&w).await;
        assert_own_alone(&app, &w, "before").await;

        w.merges().await;

        assert_own_alone(&app, &w, "waiting").await;
    }
}

#[tokio::test]
async fn a_contact_point_finds_no_record_by_a_number_the_registry_took_off() {
    let w = World::known(Reader::Themself, Reader::Nobody).await;
    let app = contact_point(&w).await;
    assert_own_alone(&app, &w, "before").await;

    w.states_eva_without_a_number("off").await;

    assert_closed(&app, &w.eva, &w.eva, "taken off").await;
    let [read, _] = asked(&app, &w.ben, &w.ben).await;
    assert_eq!(read.0, StatusCode::OK, "another patient's: {}", read.1);
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "the sign-in")
        .await;
}
