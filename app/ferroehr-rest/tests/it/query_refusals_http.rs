// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals of the QUERY API on the wire: a paging or scope argument the
//! server cannot honour is a `400` (ITS-REST `400_Query`), and a scope or
//! stored query naming nothing is a `404`.

use axum::Router;
use http::StatusCode;

use crate::common::{self, BASE};

const EHR_IDS: &str = "SELECT%20e/ehr_id/value%20FROM%20EHR%20e";

async fn status_of(app: &Router, uri: &str) -> (StatusCode, String) {
    common::send_body(app, common::get(uri)).await
}

#[tokio::test]
async fn a_negative_fetch_is_400() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let (status, body) = status_of(&app, &format!("{BASE}/query/aql?q={EHR_IDS}&fetch=-1")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn fetch_with_aql_top_is_400() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let uri =
        format!("{BASE}/query/aql?q=SELECT%20TOP%201%20e/ehr_id/value%20FROM%20EHR%20e&fetch=1");
    let (status, body) = status_of(&app, &uri).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_scope_naming_an_unknown_ehr_is_404() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let uri = format!("{BASE}/query/aql?q={EHR_IDS}&ehr_id=6a1f8c2e-0b3d-4e5f-9a7b-1c2d3e4f5a6b");
    let (status, body) = status_of(&app, &uri).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn an_unknown_stored_query_is_404() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let (status, body) = status_of(&app, &format!("{BASE}/query/org.example::nothing")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// A malformed `ehr_id` is a `400` (ITS-REST `400_Query`: "at least one of the
/// parameters has an invalid syntax") whether it arrives as the query
/// parameter, the `openehr-ehr-id` header, or beside a query sent by `POST`.
#[tokio::test]
async fn a_malformed_ehr_id_is_400_in_every_carrier() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let refusals = [
        common::get(&format!("{BASE}/query/aql?q={EHR_IDS}&ehr_id=not-a-uuid")),
        common::req("GET", format!("{BASE}/query/aql?q={EHR_IDS}"))
            .header("openehr-ehr-id", "not-a-uuid")
            .build(),
        common::req("POST", format!("{BASE}/query/aql?ehr_id=not-a-uuid"))
            .json(r#"{"q":"SELECT e/ehr_id/value FROM EHR e"}"#)
            .build(),
    ];
    for request in refusals {
        let (status, body) = common::send_body(&app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains("invalid ehr_id `not-a-uuid`"), "{body}");
    }
}

/// A `_type`-tagged value in a QUERY body carrying a key its RM class does not
/// declare is a `400`, wherever in the body it sits, as the canonical door
/// refuses it (ITS-REST overview `Requests_and_responses.md` §HTTP status
/// codes: content that "could not be parsed or is invalid").
#[tokio::test]
async fn a_tagged_value_with_an_undeclared_key_is_400() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let q = "SELECT e/ehr_id/value FROM EHR e";
    let tagged = r#"{"_type":"DV_TEXT","value":"a","bogus":1}"#;
    let bodies = [
        format!(r#"{{"q":"{q}","query_parameters":{{"x":{tagged}}}}}"#),
        format!(r#"{{"q":"{q}","query_parameters":{{"x":[{tagged}]}}}}"#),
        format!(r#"{{"q":"{q}","extra":{{"inner":{tagged}}}}}"#),
        format!(r#"{{"_type":"DV_TEXT","q":"{q}"}}"#),
    ];
    for body in bodies {
        let request = common::req("POST", format!("{BASE}/query/aql"))
            .json(body.clone())
            .build();
        let (status, answer) = common::send_body(&app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert!(
            answer.contains("invalid canonical JSON body"),
            "{body}: {answer}"
        );
    }
}

/// A query parameter that takes one value is given once (`style: form`, one
/// `name=value` pair), so a second one is a `400` naming it, on the `GET` and on
/// the URL of a `POST`, and `x` beside `$x` is the same AQL parameter twice
/// (`Request.md` §Query parameters).
#[tokio::test]
async fn a_repeated_query_parameter_is_400() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let post = |url: &str| {
        common::req("POST", format!("{BASE}/query/aql?{url}"))
            .json(r#"{"q":"SELECT e/ehr_id/value FROM EHR e"}"#)
            .build()
    };
    let get = |url: &str| common::get(&format!("{BASE}/query/aql?q={EHR_IDS}&{url}"));
    for (request, name) in [
        (get("fetch=1&fetch=2"), "fetch"),
        (get("uid=a&$uid=b"), "uid"),
        (post("fetch=1&fetch=1"), "fetch"),
        (post("uid=a&uid=b"), "uid"),
        (post("uid=a&$uid=b"), "uid"),
    ] {
        let (status, body) = common::send_body(&app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
        assert!(
            body.contains(&format!("`{name}` is given more than once")),
            "{body}"
        );
    }
}

/// `offset` and `fetch` count rows from `0` (`parameters/query/offset.yaml`), so
/// a negative value and one that is no number are a `400` on the template lists
/// and the CONTRIBUTION list, never the default.
#[tokio::test]
async fn a_malformed_page_of_a_list_is_400() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    for list in [
        format!("{BASE}/definition/template/adl1.4"),
        format!("{BASE}/definition/template/adl2"),
        format!("{}/ehr/{ehr}/contribution", common::EXT),
    ] {
        for page in [
            "offset=-1",
            "fetch=-1",
            "offset=many",
            "fetch=1.5",
            "fetch=",
        ] {
            let (status, body) = status_of(&app, &format!("{list}?{page}")).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{list}?{page}: {body}");
        }
        for page in ["offset=1&offset=2", "fetch=1&fetch=1"] {
            let (status, body) = status_of(&app, &format!("{list}?{page}")).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{list}?{page}: {body}");
            assert!(
                body.contains("given more than once"),
                "{list}?{page}: {body}"
            );
        }
        let (status, body) = status_of(&app, &format!("{list}?offset=0&fetch=0")).await;
        assert_eq!(status, StatusCode::OK, "{list}: {body}");
    }
}
