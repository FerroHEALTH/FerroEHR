// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the terminology extension API group: the config
//! gate (`[api] terminology`), the `200`/`404`/`400` wire outcomes of its
//! operations and the JSON body shapes, over the real `FerroEhrService` and its
//! in-process openEHR bundle (TERM 3.1.0).
use axum::Router;
use base64::Engine;
use http::StatusCode;
use serde_json::Value;

use ferroehr_rest::config::AppConfig;

use std::sync::Arc;

use crate::common;
use crate::common::EXT;
use crate::common::{get, send_body};

/// A terminology the bundle knows; anything else is `versioned_object_does_not_exist`.
const KNOWN: &str = "openehr";
const UNKNOWN: &str = "no-such-terminology";
/// The canonical openEHR bundle URI (`OPENEHR_TERM_URI`), returned by the real
/// terminology description.
const OPENEHR_TERM_URI: &str = "https://github.com/openEHR/terminology";

fn config(terminology_enabled: bool) -> AppConfig {
    {
        let mut c = AppConfig {
            ..common::api_config(false)
        };
        c.api.terminology = terminology_enabled;
        c
    }
}

/// The assembled router over the real service with the terminology group toggled.
async fn app(terminology_enabled: bool) -> (testkit::TestDb, Router) {
    let (pg, service) = common::test_service().await;
    (
        pg,
        common::build_with(config(terminology_enabled), service).await,
    )
}

#[tokio::test]
async fn disabled_terminology_is_404() {
    // Gate off → 404 before any backend work (the config gate short-circuits;
    // the real bundle is never consulted).
    let (_pg, app) = app(false).await;
    let (status, _) = send_body(&app, get(&format!("{EXT}/terminology"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// With authentication ENABLED, an unauthenticated caller hitting a **disabled**
/// in-API extension group is answered `401`, not the `404` the group's own gate
/// would produce: the group gate is in-handler, and the authentication layer
/// wraps the whole API subtree, so authn runs first. That ordering is the
/// ITS-REST discipline — an unauthenticated request is `401`
/// (`docs/specs/openehr/ITS-REST/specifications/docs/overview/
/// Requests_and_responses.md` §Authentication and authorization) — and it also
/// keeps the group's enabled/disabled state from leaking to an anonymous
/// prober. The served declarations document exactly this (each disabled-group
/// `404` says a `401` comes first); this test pins the wire so document and
/// behaviour cannot drift apart.
#[tokio::test]
async fn disabled_group_answers_401_before_404_when_unauthenticated() {
    let mut cfg = config(false);
    let (_pg, pool) = common::migrated_pool().await;
    let service = Arc::new(common::binding_service(&pool));
    common::with_basic_users(&mut cfg, &service, &pool, &[("alice", &["USER"])]).await;
    let app = common::build_with(cfg, service).await;

    let (status, _) = send_body(&app, get(&format!("{EXT}/terminology"))).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "authentication runs before the in-handler group gate, so an \
         unauthenticated request to a disabled group is 401, never 404"
    );
}

/// An AUTHENTICATED caller gets the group gate's own `404` — the disabled-group
/// outcome the declarations document, once authentication is satisfied.
#[tokio::test]
async fn disabled_group_answers_404_when_authenticated() {
    let mut cfg = config(false);
    let (_pg, pool) = common::migrated_pool().await;
    let service = Arc::new(common::binding_service(&pool));
    common::with_basic_users(&mut cfg, &service, &pool, &[("alice", &["USER"])]).await;
    let app = common::build_with(cfg, service).await;

    let req = common::req("GET", format!("{EXT}/terminology"))
        .header(
            http::header::AUTHORIZATION,
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode("alice:pw")
            ),
        )
        .build();
    let (status, _) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn terminology_ids_returns_list() {
    let (_pg, app) = app(true).await;
    let (status, v) = common::send_json(&app, get(&format!("{EXT}/terminology"))).await;
    assert_eq!(status, StatusCode::OK);
    let ids = v["terminology_ids"].as_array().expect("terminology_ids");
    // The real bundle exposes "openehr" plus the external code sets.
    assert!(ids.iter().any(|id| id == KNOWN), "ids contain openehr");
    assert!(
        ids.iter().any(|id| id == "ISO_639-1"),
        "ids contain ISO_639-1"
    );
}

#[tokio::test]
async fn terminology_description_found_is_200() {
    let (_pg, app) = app(true).await;
    let (status, v) = common::send_json(&app, get(&format!("{EXT}/terminology/{KNOWN}"))).await;
    assert_eq!(status, StatusCode::OK);
    // Real bundle values (was Mock-scripted "openEHR"/"http://openehr.org/...").
    assert_eq!(v["publisher"], "openEHR Foundation");
    assert_eq!(v["uri"], OPENEHR_TERM_URI);
}

#[tokio::test]
async fn terminology_description_unknown_maps_to_404() {
    let (_pg, app) = app(true).await;
    // The bundle's `versioned_object_does_not_exist` surfaces as HTTP 404.
    let (status, _) = send_body(&app, get(&format!("{EXT}/terminology/{UNKNOWN}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn get_term_lookup_returns_extract() {
    let (_pg, app) = app(true).await;
    // 249 is `creation` in the audit_change_type group (a real openEHR code).
    // `at_date` is accepted but a no-op for the single-version bundle.
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/{KNOWN}/term/249?at_date=2024-01-01"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(v["terminology_id"], KNOWN);
    assert_eq!(v["terms"]["249"]["text"], "creation");
}

#[tokio::test]
async fn subsumes_returns_bool() {
    let (_pg, app) = app(true).await;
    // The openEHR bundle is flat and `subsumes` is strict, so subsumption is
    // uniformly false — even the identity case (was Mock-scripted identity→true).
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/{KNOWN}/subsumes?ref_code=249&candidate=249"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(v["subsumes"], false);
}

#[tokio::test]
async fn subsumes_missing_required_query_is_400() {
    let (_pg, app) = app(true).await;
    // `candidate` absent → 400 before the backend is consulted.
    let (status, _) = send_body(
        &app,
        get(&format!("{EXT}/terminology/{KNOWN}/subsumes?ref_code=249")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn get_value_set_expand_returns_extract() {
    let (_pg, app) = app(true).await;
    // `audit_change_type` is a real openEHR group addressable as a value set.
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/{KNOWN}/value_set/audit_change_type"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(v["terminology_id"], KNOWN);
    assert!(v["terms"].get("249").is_some());
}

#[tokio::test]
async fn get_value_set_unknown_maps_to_404() {
    let (_pg, app) = app(true).await;
    let (status, _) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/{KNOWN}/value_set/no_such_group"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The list goes on by its `cursor` alone, so an `offset` is refused where it
/// was dropped without a word.
#[tokio::test]
async fn a_value_set_list_takes_no_offset() {
    let (_pg, app) = app(true).await;
    let list = format!("{EXT}/terminology/{KNOWN}/value_set");
    let (status, body) = send_body(&app, get(&format!("{list}?fetch=2"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send_body(&app, get(&format!("{list}?fetch=2&offset=2"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("cursor"), "{body}");
}

#[tokio::test]
async fn value_set_validate_returns_valid() {
    let (_pg, app) = app(true).await;
    // 249 is a member of audit_change_type → valid.
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/{KNOWN}/value_set/audit_change_type/validate?candidate_code=249"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(v["valid"], true);
}

#[tokio::test]
async fn value_set_validate_missing_candidate_is_400() {
    let (_pg, app) = app(true).await;
    let (status, _) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/{KNOWN}/value_set/audit_change_type/validate"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn enabled_terminology_group_serves_real_bundle() {
    // An enabled group serves the real bundle (`200`).
    let (_pg, app) = app(true).await;
    let (status, _) = send_body(&app, get(&format!("{EXT}/terminology"))).await;
    assert_eq!(status, StatusCode::OK);
}

/// The router over a service whose terminology server is the mock at `base`.
async fn app_with_server(base: &str) -> (testkit::TestDb, Router) {
    let cfg = ferroehr::service::terminology::config::TerminologyServerConfig {
        endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
            url: ferrohealth_secret::secret_url::SecretUrl::new(base),
            timeout: ferrohealth_config::units::Duration::from_millis(800),
            ..ferrohealth_smart::config::endpoint::EndpointSection::default()
        },
        ..Default::default()
    };
    let provider = ferroehr::service::terminology::fhir::FhirTerminologyProvider::new(&cfg)
        .expect("build provider");
    let pg = common::test_db().await;
    let service = ferroehr::service::FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pg.pool()),
    )
    .with_terminology_server(Arc::new(provider));
    let app = common::build_with(config(true), Arc::new(service)).await;
    (pg, app)
}

/// A value set the terminology server does not know is a `404`, and a server
/// fault is a `500` whose body names nothing of the upstream answer.
#[tokio::test]
async fn terminology_server_refusals_keep_their_wire_status() {
    use stub_server::MockServer;
    use wiremock::matchers::path;
    use wiremock::{Mock, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(path("/ValueSet/$expand"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let (_pg, app) = app_with_server(&server.uri()).await;
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/urn:test:system/value_set/urn:test:vs"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let server = MockServer::start().await;
    Mock::given(path("/ValueSet/$expand"))
        .respond_with(ResponseTemplate::new(500).set_body_string("upstream-secret-detail"))
        .mount(&server)
        .await;
    let (_pg, app) = app_with_server(&server.uri()).await;
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/urn:test:system/value_set/urn:test:vs"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(!body.contains("upstream-secret-detail"), "{body}");
}

/// A term read naming `attribute=printSymbol` answers the property the
/// terminology server's `$lookup` returned, for a terminology id and a code
/// sent as percent-encoded path segments.
#[tokio::test]
async fn a_term_read_answers_the_attributes_it_names() {
    use stub_server::MockServer;
    use wiremock::matchers::path;
    use wiremock::{Mock, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(path("/CodeSystem/$lookup"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"resourceType":"Parameters","parameter":[{"name":"name","valueString":"UCUM"},{"name":"display","valueString":"mm[Hg]"},{"name":"property","part":[{"name":"code","valueCode":"printSymbol"},{"name":"value","valueString":"mm\u00a0Hg"}]}]}"#,
            "application/fhir+json",
        ))
        .mount(&server)
        .await;
    let (_pg, app) = app_with_server(&server.uri()).await;
    let (status, body) = send_body(
        &app,
        get(&format!(
            "{EXT}/terminology/http:%2F%2Funitsofmeasure.org/term/mm%5BHg%5D?attribute=printSymbol"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(
        v["terms"]["mm[Hg]"]["attributes"]["printSymbol"],
        "mm\u{a0}Hg"
    );
}

/// An `attribute` parameter that names nothing is a `400`.
#[tokio::test]
async fn a_term_read_naming_an_empty_attribute_is_400() {
    let (_pg, app) = app(true).await;
    let (status, body) = send_body(
        &app,
        get(&format!("{EXT}/terminology/{KNOWN}/term/249?attribute=")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

/// The four browsing reads over the bundle, and each one's refusals.
#[tokio::test]
async fn the_bundle_is_searched_listed_and_counted() {
    let (_pg, app) = app(true).await;
    let read = async |path: &str| {
        let (status, body) = send_body(&app, get(&format!("{EXT}/terminology/{path}"))).await;
        let body: Value = serde_json::from_str(&body).expect("json body");
        (status, body)
    };
    let (status, found) = read("openehr/concept?filter=creation&fetch=5").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["offset"], 0);
    assert!(
        found["concepts"]
            .as_array()
            .is_some_and(|concepts| concepts.iter().any(|concept| concept["code"] == "249")),
        "{found}"
    );
    let (status, concept) = read("openehr/concept/249").await;
    assert_eq!(status, StatusCode::OK, "{concept}");
    assert_eq!(concept["text"], "creation");
    assert_eq!(concept["children"], serde_json::json!([]));
    let (status, page) = read("openehr/value_set?fetch=1").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let cursor = page["cursor"].as_str().expect("a next page");
    let (status, next) = read(&format!("openehr/value_set?fetch=1&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_ne!(next["value_sets"], page["value_sets"]);
    let (status, counted) = read("openehr/value_set/audit_change_type/count").await;
    assert_eq!(status, StatusCode::OK, "{counted}");
    assert!(
        counted["count"].as_u64().is_some_and(|count| count > 0),
        "{counted}"
    );
    for (path, expected) in [
        ("openehr/concept", StatusCode::BAD_REQUEST),
        ("openehr/concept?filter=%20", StatusCode::BAD_REQUEST),
        ("openehr/concept?filter=a&fetch=0", StatusCode::BAD_REQUEST),
        (
            "openehr/concept?filter=a&fetch=101",
            StatusCode::BAD_REQUEST,
        ),
        ("openehr/concept?filter=a&offset=x", StatusCode::BAD_REQUEST),
        ("openehr/value_set?cursor=x", StatusCode::BAD_REQUEST),
        ("openehr/concept/nope", StatusCode::NOT_FOUND),
        ("openehr/value_set/nope/count", StatusCode::NOT_FOUND),
        (
            "no-such-terminology/concept?filter=a",
            StatusCode::NOT_FOUND,
        ),
        ("no-such-terminology/value_set", StatusCode::NOT_FOUND),
    ] {
        let (status, body) = read(path).await;
        assert_eq!(status, expected, "{path}: {body}");
    }
}

/// The browsing reads answer `404` while the extension is off.
#[tokio::test]
async fn the_browsing_reads_are_404_while_the_extension_is_off() {
    let (_pg, app) = app(false).await;
    for path in [
        "openehr/concept?filter=a",
        "openehr/concept/249",
        "openehr/value_set",
        "openehr/value_set/audit_change_type/count",
    ] {
        let (status, _) = send_body(&app, get(&format!("{EXT}/terminology/{path}"))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}
