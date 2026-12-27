// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the ADL2 template wire:
//! `POST /definition/template/adl2` (text/plain source upload, `Location` +
//! `Prefer` body, `400`-with-rule-codes on an invalid source),
//! `GET /definition/template/adl2/{template_id}` (text/plain source /
//! `application/json` `OperationalTemplateV2` / `406` on xml-only),
//! `GET …/{template_id}/{version}` (the deprecated versioned get),
//! `GET …/{template_id}/example` (a generated example COMPOSITION across the
//! four `Accept_LOCATABLE` forms, with `type`/`detail_level` + 400/404/406),
//! and `GET /definition/template/adl2`
//! (`TemplateMetadata` list). Driven through the assembled router over a
//! **real** `FerroEhrService` on a real `PostgreSQL` — the source is a spec-valid
//! ADL2 operational template validated by the `openehr-adl` engine, uploaded
//! through the wire and stored verbatim, so the text/plain GET echoes it
//! exactly.
use axum::body::Body;
use ferroehr::config::profile::SpecProfile;
use http::{Request, StatusCode, header};
use serde_json::Value;
use std::fmt::Write;

use crate::common;
use crate::common::send;

const BASE: &str = "/ferroehr/rest/openehr/v1";
const HRID: &str = "openEHR-EHR-COMPOSITION.t_clinical_info.v1.0.0";

/// The COMPOSITION every template here specialises, as AOM2 `TEMPLATE`
/// `Inv_is_specialised` asks, and its interface id.
const TEMPLATE_PARENT: &str =
    include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls");
const TEMPLATE_PARENT_ID: &str = "openEHR-EHR-COMPOSITION.cnf_encounter.v1";

/// A spec-valid ADL2 operational-template source (`adl_version=2.0.6`), the same
/// shape `app/ferroehr/tests/service_definition.rs` builds: header + HRID,
/// `language`, `description` (mandatory — AOM2 master03 §Validity Rules VARD),
/// `definition` (root `id1`), `terminology` blocks. The `openehr-adl` engine
/// validates it, and the store keeps it verbatim.
fn adl2_source(keyword: &str, hrid: &str) -> String {
    let rm_type = hrid
        .split('.')
        .next()
        .and_then(|q| q.rsplit_once('-').map(|(_, e)| e))
        .expect("HRID carries an RM entity");
    format!(
        "{keyword} (adl_version=2.0.6; rm_release=1.1.0)\n    {hrid}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    {rm_type}[id1] matches {{ *}}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1\"] = <text = <\"Root\"> description = <\"Root.\">>\n        >\n    >\n"
    )
}

fn source() -> String {
    adl2_source("operational_template", HRID)
}

/// The `Preference-Applied` field value, which every write path declares —
/// "The service MAY include a `Preference-Applied` header in the response …
/// to indicate that the client's preference has been honored" (ITS-REST
/// overview `Requests_and_responses.md` §Representation details negotiation).
fn preference_applied(h: &header::HeaderMap) -> Option<&str> {
    h.get("preference-applied").and_then(|v| v.to_str().ok())
}

fn upload_req(prefer: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method("POST")
        .uri(format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain");
    if let Some(p) = prefer {
        b = b.header("Prefer", p);
    }
    b.body(Body::from(source())).unwrap()
}

#[tokio::test]
async fn upload_minimal_returns_201_and_location_only() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, headers, body) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        headers.get(header::LOCATION).unwrap().to_str().unwrap(),
        format!("{BASE}/definition/template/adl2/{HRID}")
    );
    assert!(
        body.is_empty(),
        "return=minimal has an empty body: {body:?}"
    );
    assert_eq!(
        preference_applied(&headers),
        Some("return=minimal"),
        "no Prefer was sent, so the applied preference is the default \
         (overview §Representation details negotiation)"
    );
}

/// A term binding nobody could verify is stored, and the answer says so (AOM2
/// `master03` §Validity Rules, VETDF).
#[tokio::test]
async fn upload_names_the_term_bindings_nobody_verified() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let bound = format!(
        "{}    term_bindings = <\n        [\"SNOMED-CT\"] = <\n            [\"id1\"] = \
         <http://snomed.info/id/50121007>\n        >\n    >\n",
        source()
    );
    for (source, count) in [
        (bound, Some("not-checked=1")),
        (
            adl2_source(
                "operational_template",
                "openEHR-EHR-COMPOSITION.t_unbound.v1.0.0",
            ),
            None,
        ),
    ] {
        let mut req = upload_req(None);
        *req.body_mut() = Body::from(source);
        let (status, headers, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let named = |name: &str| headers.get(name).map(|v| v.to_str().unwrap());
        assert_eq!(named("ferroehr-notices"), count);
        assert_eq!(
            named("ferroehr-unverified-bindings"),
            count.map(|_| {
                "\"http://snomed.info/id/50121007\";key=\"id1\";terminology=\"SNOMED-CT\";\
                 system=\"http://snomed.info/sct\";reason=no-terminology-server"
            })
        );
    }
}

#[tokio::test]
async fn upload_representation_returns_source_text() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, headers, body) = send(&app, upload_req(Some("return=representation"))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(
        headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(headers.contains_key(header::LOCATION));
    assert_eq!(body, source(), "representation echoes the OPT source");
    assert_eq!(preference_applied(&headers), Some("return=representation"));
}

#[tokio::test]
async fn upload_identifier_returns_template_id_json() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, headers, body) = send(&app, upload_req(Some("return=identifier"))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(headers.contains_key(header::LOCATION));
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v.get("template_id").and_then(Value::as_str), Some(HRID));
    assert_eq!(preference_applied(&headers), Some("return=identifier"));
}

#[tokio::test]
async fn get_serves_source_as_text_and_404s_unknown() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    // Upload first so the artefact exists.
    let (status, _h, _b) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED);

    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{HRID}")).build();
    let (status, headers, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert_eq!(body, source());

    let req = common::req(
        "GET",
        format!("{BASE}/definition/template/adl2/openEHR-EHR-COMPOSITION.absent.v1.0.0"),
    )
    .build();
    let (status, _, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn list_returns_template_metadata() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, _b) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED);

    let req = common::req("GET", format!("{BASE}/definition/template/adl2")).build();
    let (status, v) = common::send_json(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    let list = v.as_array().expect("array");
    assert_eq!(list.len(), 1);
    let row = &list[0];
    // TemplateMetadata: template_id + concept + archetype_id + created_timestamp
    // (schemas/definition/TemplateMetadata.yaml).
    assert_eq!(row.get("template_id").and_then(Value::as_str), Some(HRID));
    assert_eq!(row.get("archetype_id").and_then(Value::as_str), Some(HRID));
    assert_eq!(
        row.get("concept").and_then(Value::as_str),
        Some("t_clinical_info"),
        "concept is the HRID concept segment"
    );
    assert!(row.get("created_timestamp").is_some());
}

#[tokio::test]
async fn get_serves_operational_template_v2_json() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, _b) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED);

    // Accept: application/json → the OperationalTemplateV2 canonical-JSON
    // projection (200_Template_adl2_retrieved.yaml, application/json branch).
    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{HRID}"))
        .accept("application/json")
        .build();
    let (status, headers, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    let v: Value = serde_json::from_str(&body).expect("OperationalTemplateV2 is a JSON object");
    // AOM2 canonical JSON self-tags every object with `_type`
    // (OperationalTemplateV2 is an opaque object; any JSON object satisfies it).
    assert!(v.is_object(), "OperationalTemplateV2 body is an object");
    assert_eq!(
        v.get("_type").and_then(Value::as_str),
        Some("OPERATIONAL_TEMPLATE")
    );
}

#[tokio::test]
async fn get_406_when_only_xml_acceptable() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, _b) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED);

    // application/xml has no declared response body → 406.
    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{HRID}"))
        .accept("application/xml")
        .build();
    let (status, _, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::NOT_ACCEPTABLE);
}

#[tokio::test]
async fn version_get_resolves_and_serves_both_representations() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, _b) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED);

    // The deprecated versioned get: template family + a `1` major prefix →
    // the stored v1.0.0 source (text/plain).
    let concept_family = "openEHR-EHR-COMPOSITION.t_clinical_info";
    let req = common::req(
        "GET",
        format!("{BASE}/definition/template/adl2/{concept_family}/1"),
    )
    .build();
    let (status, headers, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert_eq!(body, source());

    // application/json → the OperationalTemplateV2 projection at that version.
    let req = common::req(
        "GET",
        format!("{BASE}/definition/template/adl2/{concept_family}/1.0.0"),
    )
    .accept("application/json")
    .build();
    let (status, v) = common::send_json(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        v.get("_type").and_then(Value::as_str),
        Some("OPERATIONAL_TEMPLATE")
    );

    // A version that does not exist → 404.
    let req = common::req(
        "GET",
        format!("{BASE}/definition/template/adl2/{concept_family}/9"),
    )
    .build();
    let (status, _, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn version_get_refuses_a_malformed_version_before_any_lookup() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    assert_eq!(send(&app, upload_req(None)).await.0, StatusCode::CREATED);
    let family = "openEHR-EHR-COMPOSITION.t_clinical_info";
    let get = |version: &str| {
        common::req(
            "GET",
            format!("{BASE}/definition/template/adl2/{family}/{version}"),
        )
        .accept("application/json")
        .build()
    };
    // "A SEMVER version number … an exact version (e.g. `1.7.1`), or a pattern
    // as partial prefix, in a form of `{major}` or `{major}.{minor}`"
    // (parameters/path/version.yaml); anything else is a syntactically invalid
    // parameter (responses/400.yaml), whatever the store holds.
    for bad in ["v1.x", "1.x", "v1", "01", "1.00", "1.0.0.0", "1..0"] {
        let (status, _, body) = send(&app, get(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "`{bad}`: {body}");
    }
    // Well-formed versions: the exact one and its prefixes are served, and one
    // the store does not hold is the operation's 404.
    for held in ["1.0.0", "1.0", "1"] {
        let (status, _, body) = send(&app, get(held)).await;
        assert_eq!(status, StatusCode::OK, "`{held}`: {body}");
    }
    for missing in ["2", "1.1", "1.0.1", "1.0.0-rc.1"] {
        let (status, _, body) = send(&app, get(missing)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "`{missing}`: {body}");
    }
}

/// Build the example request for `HRID` with an optional `Accept` and query.
fn example_req(accept: Option<&str>, query: &str) -> Request<Body> {
    let mut b = Request::builder().method("GET").uri(format!(
        "{BASE}/definition/template/adl2/{HRID}/example{query}"
    ));
    if let Some(a) = accept {
        b = b.header(header::ACCEPT, a);
    }
    b.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn example_get_serves_all_four_accept_forms() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    assert_eq!(send(&app, upload_req(None)).await.0, StatusCode::CREATED);

    // Default (no Accept) → canonical JSON COMPOSITION.
    let (status, headers, body) = send(&app, example_req(None, "")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("json")
    );
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v.get("_type").and_then(Value::as_str), Some("COMPOSITION"));

    // The four `Accept_LOCATABLE` representations all return 200.
    for accept in [
        "application/json",
        "application/xml",
        "application/openehr.wt.flat+json",
        "application/openehr.wt.structured+json",
    ] {
        let (status, ct, _) = send(&app, example_req(Some(accept), "")).await;
        assert_eq!(status, StatusCode::OK, "Accept {accept} → 200");
        assert!(ct.contains_key(header::CONTENT_TYPE));
    }
}

#[tokio::test]
async fn example_get_honours_type_and_detail_level() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    assert_eq!(send(&app, upload_req(None)).await.0, StatusCode::CREATED);

    // `type=output` carries a populated uid; every detail level is served.
    for query in [
        "?detail_level=required",
        "?detail_level=medium",
        "?detail_level=complete",
    ] {
        assert_eq!(send(&app, example_req(None, query)).await.0, StatusCode::OK);
    }
    let (_s, v) = common::send_json(&app, example_req(None, "?type=output")).await;
    assert!(
        v.pointer("/uid/value").is_some(),
        "output form carries a uid"
    );
}

#[tokio::test]
async fn example_get_400_on_bad_enum_404_unknown_406_wrong_accept() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    assert_eq!(send(&app, upload_req(None)).await.0, StatusCode::CREATED);

    // Out-of-enum detail_level → 400.
    assert_eq!(
        send(&app, example_req(None, "?detail_level=full")).await.0,
        StatusCode::BAD_REQUEST
    );
    // Out-of-enum type → 400.
    assert_eq!(
        send(&app, example_req(None, "?type=bogus")).await.0,
        StatusCode::BAD_REQUEST
    );
    // An Accept outside the four example forms → 406.
    assert_eq!(
        send(&app, example_req(Some("text/csv"), "")).await.0,
        StatusCode::NOT_ACCEPTABLE
    );
    // Unknown template_id → 404.
    let req = common::req(
        "GET",
        format!("{BASE}/definition/template/adl2/openEHR-EHR-COMPOSITION.nope.v9.9.9/example"),
    )
    .build();
    assert_eq!(send(&app, req).await.0, StatusCode::NOT_FOUND);
}

/// The upload declares only 201, 400 and 409
/// (`operations/definition_template_adl2_upload.yaml`), so an AOM2-invalid
/// source is the `400` of `responses/400.yaml`, its rule codes kept.
#[tokio::test]
async fn upload_invalid_source_is_400_with_rule_codes() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    // A source missing the mandatory `description` section → VARD (AOM2
    // master03 §Validity Rules). The engine rejects it; the wire renders a 400
    // problem whose `errors` carry the rule code.
    let invalid = "operational_template (adl_version=2.0.6; rm_release=1.1.0)\n    \
                   openEHR-EHR-COMPOSITION.t_no_desc.v1.0.0\n\n\
                   language\n    original_language = <[ISO_639-1::en]>\n\n\
                   definition\n    COMPOSITION[id1] matches { *}\n\n\
                   terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
                   [\"id1\"] = <text = <\"Root\"> description = <\"Root.\">>\n        >\n    >\n";
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .prefer_representation()
        .body(invalid)
        .build();
    let (status, v) = common::send_json(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    let errors = v
        .get("errors")
        .and_then(Value::as_array)
        .expect("the problem carries its violations in errors");
    assert!(
        errors.iter().any(|e| e["path"].as_str() == Some("VARD")
            || e["detail"].as_str().is_some_and(|s| s.contains("VARD"))),
        "the rule code VARD is reported in the 400 body: {errors:?}"
    );
}

/// ITS-REST overview `Requests_and_responses.md` §"`ETag` and Last-Modified":
/// "Both `ETag` and `Last-Modified` SHOULD be included in responses for
/// VERSION, `VERSIONED_OBJECT`, or other resources that have versioning or
/// unique state identifiers", and the `ETag` "is considered to be of weak-type
/// and should have a weakness indicator `W/` prefix". An ADL2 operational
/// template's unique state identifier is its versioned `ARCHETYPE_HRID`, so
/// the upload `201` and every retrieval carry `W/"<hrid>"`.
///
/// A partially addressed template (`…/{concept_family}/1`) resolves to a
/// concrete artefact, so the `ETag` names the RESOLVED full HRID, not the
/// addressed prefix — otherwise one `ETag` would span two different versions.
#[tokio::test]
async fn etag_is_the_resolved_hrid_on_upload_and_every_get() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let expected = format!("W/\"{HRID}\"");

    let (status, headers, body) = send(&app, upload_req(None)).await;
    assert_eq!(status, StatusCode::CREATED, "upload: {body}");
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(expected.as_str()),
        "overview §\"ETag and Last-Modified\": the weak ETag SHOULD accompany a \
         resource with a unique state identifier (the template HRID) — \
         headers: {headers:?}, body: {body}"
    );

    // text/plain source GET.
    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{HRID}")).build();
    let (status, headers, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(expected.as_str()),
        "overview §\"ETag and Last-Modified\": the source GET carries the weak ETag — \
         headers: {headers:?}, body: {body}"
    );

    // application/json OperationalTemplateV2 GET — the ETag "is independent of
    // its resource serialization format" (same section).
    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{HRID}"))
        .accept("application/json")
        .build();
    let (status, headers, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(expected.as_str()),
        "overview §\"ETag and Last-Modified\": the ETag is serialization-independent — \
         headers: {headers:?}, body: {body}"
    );

    // The partial-version GET resolves to the concrete artefact; the ETag is
    // the resolved HRID, never the addressed `…/1` prefix.
    let req = common::req(
        "GET",
        format!("{BASE}/definition/template/adl2/openEHR-EHR-COMPOSITION.t_clinical_info/1"),
    )
    .build();
    let (status, headers, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(expected.as_str()),
        "the ETag names the resolved artefact — it must change when the served \
         version changes (overview §\"ETag and Last-Modified\") — \
         headers: {headers:?}, body: {body}"
    );
}

// ── POST: a non-text/plain payload type is 415, never a parse-time 400 ──────
// The operation declares `text/plain` as its single request body type
// (`operations/definition_template_adl2_upload.yaml`); a payload DECLARING
// another media type cannot be processed as it — `Resources.md` §format rules:
// "If the service cannot process the request payload as … format, it MUST
// respond with HTTP status code 415 Unsupported Media Type". Mirrors the
// ADL 1.4 sibling's guard.

#[tokio::test]
async fn adl2_upload_with_xml_content_type_is_415() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _headers, body) = send(
        &app,
        common::req("POST", format!("{BASE}/definition/template/adl2"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(source())
            .build(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "a declared non-text/plain payload type is refused before parsing: {body}"
    );
}

#[tokio::test]
async fn adl2_upload_without_content_type_is_created() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _headers, body) = send(
        &app,
        common::req("POST", format!("{BASE}/definition/template/adl2"))
            .body(source())
            .build(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "an absent Content-Type declares nothing to refuse (the header is a \
         client MAY): {body}"
    );
}

#[tokio::test]
async fn adl2_upload_with_charset_parameter_is_created() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _headers, body) = send(
        &app,
        common::req("POST", format!("{BASE}/definition/template/adl2"))
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(source())
            .build(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "media-type parameters do not change the declared type: {body}"
    );
}

#[tokio::test]
async fn upload_unparseable_source_is_400() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    // Content that fails the ADL2 grammar outright is *syntactically invalid
    // content* — the released 400 branch declared on the upload
    // (`responses/400.yaml`: "the request could not be parsed or is invalid
    // (e.g. ... syntactically invalid ... content)").
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body("this is not adl2 at all {{{")
        .build();
    let (status, _headers, body) = send(&app, req).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an unparseable ADL2 source is the syntactic 400 branch: {body}"
    );
}

#[tokio::test]
async fn upload_empty_source_is_400() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .build();
    let (status, _headers, body) = send(&app, req).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an empty body matches no ADL2 production — syntactically invalid \
         content (responses/400.yaml): {body}"
    );
}

/// A specialised upload whose `specialise` clause names a parent the repository
/// does not hold is refused as `400` carrying VASID, the only refusal
/// `operations/definition_template_adl2_upload.yaml` declares: without the flat parent
/// the archetype cannot validate (AOM2 master03 VASID, master08 §Phase 2), and
/// storing it unchecked
/// would let a child uploaded before its parent skip conformance for good.
#[tokio::test]
async fn upload_with_absent_parent_is_400_with_vasid() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let src = "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    \
         openEHR-EHR-CLUSTER.orphan-child.v1.0.0\n\n\
         specialise\n    openEHR-EHR-CLUSTER.orphan.v1.0.0\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    CLUSTER[id1.1] matches { *}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1.1\"] = <text = <\"Child\"> description = <\"Child.\">>\n        >\n    >\n";
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .prefer_representation()
        .body(src)
        .build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.contains("VASID") && body.contains("openEHR-EHR-CLUSTER.orphan.v1.0.0"),
        "the 400 names VASID and the missing parent: {body}"
    );
}

/// An upload nested past the engine's bound (`openehr_lang::nesting`) is a
/// syntactic `400` naming the bound: the parser refuses at the bound instead
/// of recursing until the thread's stack ends, which no layer could catch
/// (#3062). The ITS-REST `400` branch covers "syntactically invalid …
/// content" (`docs/specs/openehr/ITS-REST/specifications/responses/400.yaml`).
#[tokio::test]
async fn upload_nested_past_the_engine_bound_is_a_400_naming_the_bound() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, body) = send(&app, upload_source(TEMPLATE_PARENT.to_owned())).await;
    assert_eq!(status, StatusCode::CREATED, "the templates' parent: {body}");
    let levels = openehr_lang::nesting::MAX_NESTING_DEPTH + 2;
    let mut open = String::new();
    for k in 0..levels {
        write!(open, "CLUSTER[id{}] matches {{ items matches {{ ", k + 1).expect("a String write");
    }
    let close = " } }".repeat(levels);
    let definition = format!("{open}ELEMENT[id99999] matches {{*}}{close}");
    let hrid = "openEHR-EHR-CLUSTER.too_deep.v1.0.0";
    let body = format!(
        "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    {hrid}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    {definition}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1\"] = <text = <\"Root\"> description = <\"Root.\">>\n        >\n    >\n"
    );
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(body)
        .build();
    let (status, json) = common::send_json(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {json}");
    let message = json["detail"].as_str().expect("detail");
    assert!(
        message.contains("SUNK"),
        "the S-code bucket is named: {message}"
    );
    assert!(
        message.contains(&format!(
            "exceeds the limit of {} levels",
            openehr_lang::nesting::MAX_NESTING_DEPTH
        )),
        "the bound is named: {message}"
    );
}

/// An ADL2 `template` whose `content` holds one `use_archetype` per id in
/// `fillers`, each an OBSERVATION.
fn template_using(hrid: &str, fillers: &[&str]) -> String {
    let mut content = String::new();
    let mut terms = String::new();
    for (k, filler) in fillers.iter().enumerate() {
        let id = k + 1;
        write!(
            content,
            "\n            use_archetype OBSERVATION[id2.{id}, {filler}]"
        )
        .expect("a String write");
        write!(
            terms,
            "\n            [\"id2.{id}\"] = <text = <\"Filler {id}\"> description = <\"Filler {id}.\">>"
        )
        .expect("a String write");
    }
    format!(
        "template (adl_version=2.0.6; rm_release=1.1.0)\n    {hrid}\n\n\
         specialize\n    {TEMPLATE_PARENT_ID}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    COMPOSITION[id1.1] matches {{\n        \
         content matches {{{content}\n        }}\n    }}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1.1\"] = <text = <\"Root\"> description = <\"Root.\">>{terms}\n        >\n    >\n"
    )
}

/// POST `source` to the ADL2 upload with `Prefer: return=representation`.
fn upload_source(source: String) -> Request<Body> {
    common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .prefer_representation()
        .body(source)
        .build()
}

/// The `detail` of every `errors` entry whose `path` is `VARXR`, sorted.
fn varxr_details(body: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(body).expect("a problem document");
    let mut ids: Vec<String> = v
        .get("errors")
        .and_then(Value::as_array)
        .expect("the problem carries its violations in errors")
        .iter()
        .filter(|e| e.get("path").and_then(Value::as_str) == Some("VARXR"))
        .map(|e| {
            e.get("detail")
                .and_then(Value::as_str)
                .expect("a detail")
                .to_owned()
        })
        .collect();
    ids.sort();
    ids
}

/// AOM2 VARXR (`AM/docs/AOM2/master04.5-constraint_model-class_definitions.adoc`
/// §Validity Rules: `C_ARCHETYPE_ROOT`): "the archetype reference must refer
/// to an artefact that can be found in the current repository". An upload
/// whose fillers the CDR does not hold is refused with a `400` that names
/// each of them, and nothing is stored: the upload declares only 201, 400 and
/// 409 (`operations/definition_template_adl2_upload.yaml`).
#[tokio::test]
async fn upload_with_unheld_constituents_is_400_naming_each_with_varxr() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, body) = send(&app, upload_source(TEMPLATE_PARENT.to_owned())).await;
    assert_eq!(status, StatusCode::CREATED, "the templates' parent: {body}");
    let hrid = "openEHR-EHR-COMPOSITION.t_unheld.v1.0.0";
    let missing = [
        "openEHR-EHR-OBSERVATION.unheld_a.v1",
        "openEHR-EHR-OBSERVATION.unheld_b.v1",
    ];
    let (status, _h, body) = send(&app, upload_source(template_using(hrid, &missing))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let errors: Vec<Value> = serde_json::from_str::<Value>(&body).unwrap()["errors"]
        .as_array()
        .expect("errors")
        .clone();
    for id in missing {
        assert!(
            errors.iter().any(|e| e["path"].as_str() == Some("VARXR")
                && e["detail"].as_str().is_some_and(|d| d.contains(id))),
            "the 400 names {id} under VARXR: {body}"
        );
    }
    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{hrid}"))
        .accept("text/plain")
        .build();
    let (status, _h, _b) = send(&app, req).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a refused template is not stored"
    );
}

/// A stored template whose constituent archetype is gone cannot compile (OPT2
/// `master03-opt_raw.adoc` §Archetype References): its operational form and
/// its example answer a `422` whose `VARXR` violations carry exactly the
/// missing archetype ids, while its source stays readable. The service refuses
/// that deletion (#4522), so the row is removed in SQL.
#[tokio::test]
async fn a_template_whose_constituent_is_deleted_names_it_on_every_compiled_read() {
    let (pg, app) = common::app(common::api_config(false)).await;
    let (status, _h, body) = send(&app, upload_source(TEMPLATE_PARENT.to_owned())).await;
    assert_eq!(status, StatusCode::CREATED, "the templates' parent: {body}");
    let constituent = "openEHR-EHR-OBSERVATION.held_then_gone.v1.0.0";
    let hrid = "openEHR-EHR-COMPOSITION.t_held_then_gone.v1.0.0";
    let (status, _h, body) = send(&app, upload_source(adl2_source("archetype", constituent))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, _h, body) = send(
        &app,
        upload_source(template_using(
            hrid,
            &["openEHR-EHR-OBSERVATION.held_then_gone.v1"],
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    sqlx::query("DELETE FROM adl2_artefact WHERE lower(hrid) = lower($1)")
        .bind(constituent)
        .execute(&pg.pool())
        .await
        .expect("remove the constituent as a store written before the guard");

    for path in [
        format!("{BASE}/definition/template/adl2/{hrid}"),
        format!("{BASE}/definition/template/adl2/{hrid}/example"),
    ] {
        let req = common::req("GET", &path)
            .accept("application/json")
            .prefer_representation()
            .build();
        let (status, _h, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {body}");
        assert_eq!(
            varxr_details(&body),
            vec!["openEHR-EHR-OBSERVATION.held_then_gone.v1".to_owned()],
            "{path}: {body}"
        );
    }

    let req = common::req("GET", format!("{BASE}/definition/template/adl2/{hrid}"))
        .accept("text/plain")
        .build();
    let (status, _h, _b) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK, "the source stays readable");
}

/// The `original_author` line every fixture description carries.
const AUTHOR_LINE: &str = "    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n";

/// The three description shapes of one template concept: complete, with no
/// `original_author`, and with an empty `lifecycle_state`, each under its own
/// HRID so all three can be stored side by side.
fn description_cases(concept: &str) -> [(String, &'static str, Option<&'static str>); 3] {
    let hrid = |suffix: &str| format!("openEHR-EHR-COMPOSITION.{concept}_{suffix}.v1.0.0");
    let source = |suffix: &str| adl2_source("operational_template", &hrid(suffix));
    [
        (source("complete"), "complete", None),
        (
            source("no_author").replace(AUTHOR_LINE, ""),
            "no original_author",
            Some("RESOURCE_DESCRIPTION.Original_author_valid"),
        ),
        (
            source("no_state").replace(
                "lifecycle_state = <\"published\">",
                "lifecycle_state = <\"\">",
            ),
            "empty lifecycle_state",
            Some("RESOURCE_DESCRIPTION.Lifecycle_state_valid"),
        ),
    ]
}

/// The status and body text of uploading `source` through `app`, preferring
/// the representation so a refusal lists each violation.
async fn upload(app: &axum::Router, source: String) -> (StatusCode, String) {
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .prefer_representation()
        .body(source)
        .build();
    let (status, _headers, body) = send(app, req).await;
    (status, body)
}

/// BASE 1.3.0, the development profile's BASE, states `Original_author_valid:
/// not original_author.is_empty` and `Lifecycle_state_valid: not
/// lifecycle_state.is_empty` on `RESOURCE_DESCRIPTION`
/// (`org.openehr.base.resource.resource_description.adoc` §Invariants), so a
/// template breaking either is invalid content, a `400` (`responses/400.yaml`),
/// while the complete description beside it is created.
#[tokio::test]
async fn an_empty_original_author_or_lifecycle_state_is_refused_on_the_development_profile() {
    let db = testkit::db().await.expect("testkit database");
    let app = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    for (source, case, rule) in description_cases("t_description_development") {
        let (status, body) = upload(&app, source).await;
        match rule {
            None => assert_eq!(status, StatusCode::CREATED, "{case}: {body}"),
            Some(rule) => {
                assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: {body}");
                let problem: Value = serde_json::from_str(&body).expect("a problem body");
                let errors = problem["errors"].as_array().cloned().unwrap_or_default();
                assert!(
                    errors.iter().any(|e| e["path"].as_str() == Some(rule)
                        || e["detail"].as_str().is_some_and(|d| d.contains(rule))),
                    "{case}: the 400 names {rule}: {problem}"
                );
            }
        }
    }
}

/// BASE 1.2.0, the stable profile's BASE, states neither invariant, so the
/// same three templates are all created there.
#[tokio::test]
async fn the_stable_profile_creates_a_template_with_an_empty_author_or_lifecycle_state() {
    let db = testkit::db().await.expect("testkit database");
    let app = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    for (source, case, _rule) in description_cases("t_description_stable") {
        let (status, body) = upload(&app, source).await;
        assert_eq!(status, StatusCode::CREATED, "{case}: {body}");
    }
}
