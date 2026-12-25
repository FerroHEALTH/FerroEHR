// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the `ITEM_TAG` surface, driven through the
//! assembled router over a **real** `FerroEhrService` on a real `PostgreSQL` 18
//! (auth disabled), via `tower::ServiceExt::oneshot` in-process requests.
//!
//! * **Write-schema strictness** — `schemas/common/UpdateItemTag.yaml` is
//!   `additionalProperties: false` over exactly `key`/`value`/`target_path`
//!   with `key` required. An undeclared member, a non-string `value` and a
//!   non-string `target_path` are each refused `400`; the release declares the
//!   constraint and assigns no status to violating it, so the `400` is ours.
//! * **FOLDER wrapper tags** — ITS-REST overview `Requests_and_responses.md`
//!   §openehr-item-tag and openehr-version-item-tag names FOLDER among the
//!   change-controlled resources the headers associate tags with, and the
//!   release defines no dedicated `/directory/…/tags` operations, so a FOLDER
//!   tag is set through the wrapper and read through the EHR-wide listing.
//! * **Validate-first** — a wrapper-header tag that breaks an RM `ITEM_TAG`
//!   invariant refuses the write with NOTHING committed.
//!
//! Every assertion is strict-spec: where the implementation disagrees the test
//! is meant to FAIL (the code is fixed, never the test).
use axum::Router;
use axum::body::Body;
use http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common;
use crate::common::{create_ehr, etag_uid, send};

/// The versioned object `uid` is a version of.
fn vo_of(uid: &str) -> &str {
    uid.split("::").next().expect("object id")
}

const BASE: &str = "/ferroehr/rest/openehr/v1";
const FOLDER_ARCHETYPE: &str = "openEHR-EHR-FOLDER.directory.v1";

fn folder(name: &str) -> Value {
    json!({
        "_type": "FOLDER",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": FOLDER_ARCHETYPE,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": FOLDER_ARCHETYPE },
            "rm_version": "1.1.0"
        }
    })
}

/// `POST /ehr/{id}/directory`, optionally carrying an `openehr-item-tag`
/// wrapper header.
async fn create_directory(
    app: &Router,
    ehr: &str,
    item_tag: Option<&str>,
) -> (StatusCode, HeaderMap, String) {
    let mut b = Request::builder()
        .method("POST")
        .uri(format!("{BASE}/ehr/{ehr}/directory"))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(tag) = item_tag {
        b = b.header("openehr-item-tag", tag);
    }
    send(app, b.body(Body::from(folder("root").to_string())).unwrap()).await
}

/// The EHR-wide `ITEM_TAG` listing (`GET /ehr/{ehr_id}/tags`).
async fn ehr_tags(app: &Router, ehr: &str) -> Vec<Value> {
    let req = common::req("GET", format!("{BASE}/ehr/{ehr}/tags")).build();
    let (status, _h, body) = send(app, req).await;
    assert_eq!(status, StatusCode::OK, "ehr tags: {body}");
    serde_json::from_str::<Value>(&body)
        .expect("json ITEM_TAG list")
        .as_array()
        .expect("ITEM_TAG list")
        .clone()
}

/// `GET /ehr/{ehr_id}/directory` — used to prove a refused create committed
/// nothing.
async fn directory_status(app: &Router, ehr: &str) -> StatusCode {
    let req = common::req("GET", format!("{BASE}/ehr/{ehr}/directory")).build();
    send(app, req).await.0
}

/// `PUT` an `ITEM_TAG` list onto the `EHR_STATUS` container (the tag surface
/// reachable without a template upload).
async fn put_status_tags(
    app: &Router,
    ehr: &str,
    status_vo: &str,
    body: &Value,
) -> (StatusCode, String) {
    let req = common::req(
        "PUT",
        format!("{BASE}/ehr/{ehr}/ehr_status/{status_vo}/tags"),
    )
    .json(body.to_string())
    .build();
    let (status, _h, text) = send(app, req).await;
    (status, text)
}

/// The `EHR_STATUS` `VERSIONED_OBJECT` id of a freshly created EHR.
async fn status_vo(app: &Router, ehr: &str) -> String {
    let req = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status")).build();
    let (status, h, body) = send(app, req).await;
    assert_eq!(status, StatusCode::OK, "ehr_status read: {body}");
    let uid = etag_uid(&h);
    uid.split("::").next().expect("object id").to_owned()
}

// ── UpdateItemTag write-schema strictness ────────────────────────────────────

/// The released write schema declares exactly three members and
/// `additionalProperties: false`, so an undeclared member is REFUSED — never
/// silently dropped; no released text assigns a status, so the `400` is ours.
#[tokio::test]
async fn a_tag_put_with_an_undeclared_member_is_refused() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;

    for undeclared in ["target", "owner_id", "_type", "colour"] {
        let body = json!([{ "key": "reviewed", undeclared: "anything" }]);
        let (status, text) = put_status_tags(&app, &ehr, &vo, &body).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "UpdateItemTag.yaml is additionalProperties:false, so {undeclared:?} must be \
             refused, not ignored: {text}"
        );
        assert!(
            text.contains(undeclared),
            "the refusal must name the offending member {undeclared:?}: {text}"
        );
    }
    // …and nothing was stored by any of the refused requests.
    assert!(
        ehr_tags(&app, &ehr).await.is_empty(),
        "a refused tag PUT stores nothing"
    );
}

/// A non-string `value` is refused like the other members, with the accepting
/// twin beside it.
#[tokio::test]
async fn a_tag_put_with_a_non_string_value_is_refused_and_the_string_twin_is_stored() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;

    for wrong in [json!(42), json!(true), json!(["a"]), json!({ "v": 1 })] {
        let body = json!([{ "key": "reviewed", "value": wrong }]);
        let (status, text) = put_status_tags(&app, &ehr, &vo, &body).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "`value` is declared `type: string`; {wrong} must be refused, never read as \
             absent: {text}"
        );
    }
    assert!(
        ehr_tags(&app, &ehr).await.is_empty(),
        "a refused tag PUT stores nothing"
    );

    // The accepting twin: the same tag with a string value is stored, value intact.
    let (status, text) = put_status_tags(
        &app,
        &ehr,
        &vo,
        &json!([{ "key": "reviewed", "value": "42" }]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the valid twin: {text}");
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(tags.len(), 1, "{tags:?}");
    assert_eq!(tags[0]["key"], "reviewed");
    assert_eq!(tags[0]["value"], "42");
}

/// A non-string `target_path` is worse than a dropped value: `target_path` is
/// half the `ITEM_TAG` IDENTITY (the (`key`, `target_path`) pair), so reading
/// it as absent silently stores the tag under a different identity than the
/// client asked for — and the client's later delete then addresses nothing.
#[tokio::test]
async fn a_tag_put_with_a_non_string_target_path_is_refused_and_the_string_twin_is_stored() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;

    let body = json!([{ "key": "flag", "target_path": 7 }]);
    let (status, text) = put_status_tags(&app, &ehr, &vo, &body).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "`target_path` is declared `type: string` and is half the ITEM_TAG identity: {text}"
    );
    assert!(
        ehr_tags(&app, &ehr).await.is_empty(),
        "a refused tag PUT stores nothing"
    );

    // The accepting twin keeps the path verbatim (stored opaque — RM admits
    // both an AQL and an RM path there, with no discriminator).
    let (status, text) = put_status_tags(
        &app,
        &ehr,
        &vo,
        &json!([{ "key": "flag", "target_path": "/subject/external_ref/id/value" }]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the valid twin: {text}");
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(tags.len(), 1, "{tags:?}");
    assert_eq!(tags[0]["target_path"], "/subject/external_ref/id/value");
}

/// The demographic family runs the same schema and refuses identically, so no
/// family-specific reader can drift.
#[tokio::test]
async fn the_demographic_tag_put_is_strict_in_the_same_way() {
    let (_pg, app) = common::test_router().await;

    let person = json!({
        "_type": "PERSON",
        "name": { "_type": "DV_TEXT", "value": "PERSON" },
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0"
        },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "name": { "_type": "DV_TEXT", "value": "legal identity" },
            "archetype_node_id": "at0002",
            "details": {
                "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "tree" },
                "archetype_node_id": "at0003",
                "items": [{
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "name" },
                    "archetype_node_id": "at0004",
                    "value": { "_type": "DV_TEXT", "value": "Jane Doe" }
                }]
            }
        }]
    });
    let req = common::req("POST", format!("{BASE}/demographic/person"))
        .json(person.to_string())
        .build();
    let (status, h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::CREATED, "create person: {body}");
    let vo = etag_uid(&h)
        .split("::")
        .next()
        .expect("object id")
        .to_owned();

    for bad in [
        json!([{ "key": "reviewed", "owner_id": "x" }]),
        json!([{ "key": "reviewed", "value": 42 }]),
        json!([{ "key": "reviewed", "target_path": 7 }]),
    ] {
        let req = common::req("PUT", format!("{BASE}/demographic/person/{vo}/tags"))
            .json(bad.to_string())
            .build();
        let (status, _h, text) = send(&app, req).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "the demographic seam runs the SAME UpdateItemTag schema: {bad} -> {text}"
        );
    }

    // The accepting twin, including the `target_path: ""` normalization the
    // register fixes identically on both families.
    let req = common::req("PUT", format!("{BASE}/demographic/person/{vo}/tags"))
        .prefer_representation()
        .json(json!([{ "key": "reviewed", "value": "true", "target_path": "" }]).to_string())
        .build();
    let (status, tags) = common::send_json(&app, req).await;
    assert_eq!(status, StatusCode::OK, "the valid twin: {tags}");
    assert_eq!(tags[0]["key"], "reviewed");
    assert!(
        tags[0].get("target_path").is_none(),
        "an empty target_path normalizes to ABSENT on the demographic family too: {tags}"
    );
}

// ── FOLDER wrapper tags ──────────────────────────────────────────────────────

/// FOLDER is one of the change-controlled resource types the wrapper-header
/// section names, so a DIRECTORY commit may carry `openehr-item-tag`. The
/// release defines no `/directory/…/tags` operations, so the stored tag is read
/// back through the EHR-wide listing — the aggregate defined over "any target
/// VERSION or `VERSIONED_OBJECT` within the EHR".
#[tokio::test]
async fn a_folder_may_be_tagged_through_the_wrapper_header() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;

    let (status, h, body) =
        create_directory(&app, &ehr, Some(r#"key="folder-scope",value="clinical""#)).await;
    assert_eq!(status, StatusCode::CREATED, "create directory: {body}");
    let version_uid = etag_uid(&h);
    let container = version_uid.split("::").next().expect("object id");

    // The echo confirms the stored list (a MAY, honoured here).
    let echo = h
        .get("openehr-item-tag")
        .and_then(|v| v.to_str().ok())
        .expect("the wrapper echo");
    assert!(
        echo.contains(r#"key="folder-scope""#) && echo.contains(r#"value="clinical""#),
        "the echo confirms the stored list: {echo}"
    );

    // …and the EHR-wide listing is the truth: one tag, on the VERSIONED_FOLDER.
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(tags.len(), 1, "{tags:?}");
    assert_eq!(tags[0]["key"], "folder-scope");
    assert_eq!(tags[0]["value"], "clinical");
    assert_eq!(
        tags[0]["target"]["value"], container,
        "the tag targets the VERSIONED_FOLDER container: {tags:?}"
    );

    // The UPDATE leg carries the header too — §Usage in Requests binds it to
    // "creation or update operations (`PUT`, `POST`)" — and, being a whole-list
    // replace, it REPLACES the container's collection.
    let req = common::req("PUT", format!("{BASE}/ehr/{ehr}/directory"))
        .if_match(format!("\"{version_uid}\""))
        .header("openehr-item-tag", r#"key="folder-scope",value="research""#)
        .json(folder("root").to_string())
        .build();
    let (status, h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "update directory: {body}");
    let echo = h
        .get("openehr-item-tag")
        .and_then(|v| v.to_str().ok())
        .expect("the wrapper echo");
    assert!(echo.contains(r#"value="research""#), "the echo: {echo}");
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(
        tags.len(),
        1,
        "a whole-list replace, not an append: {tags:?}"
    );
    assert_eq!(tags[0]["value"], "research");
}

/// The DIRECTORY family serves no dedicated tag routes, and must not grow any:
/// the release defines none — the twenty-three tag operations cover COMPOSITION,
/// `EHR_STATUS` and the five party kinds only — and a server may not close that
/// gap by inventing them. (`/directory/tags` is refused because `tags` is read
/// as the `version_uid` segment of `directory_get_by_version_id`, which is the
/// point: there is no tag route there to match.)
#[tokio::test]
async fn no_dedicated_directory_tag_routes_exist() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let (status, _h, body) = create_directory(&app, &ehr, None).await;
    assert_eq!(status, StatusCode::CREATED, "create directory: {body}");

    for (method, path) in [
        ("GET", format!("{BASE}/ehr/{ehr}/directory/tags")),
        ("PUT", format!("{BASE}/ehr/{ehr}/directory/tags")),
        (
            "DELETE",
            format!("{BASE}/ehr/{ehr}/directory/tags/reviewed"),
        ),
    ] {
        let req = common::req(method, &path).json("[]").build();
        let (status, _h, body) = send(&app, req).await;
        assert!(
            status.is_client_error(),
            "the release defines no {method} {path}; got {status}: {body}"
        );
        assert!(
            serde_json::from_str::<Value>(&body)
                .ok()
                .is_none_or(|v| !v.is_array()),
            "no tag COLLECTION may be served at {path}; got {body}"
        );
    }
}

// ── validate-first: a refused tag list commits no content ────────────────────

/// A wrapper-header tag that breaks `ITEM_TAG.Inv_key_valid` refuses the write
/// BEFORE the content commits, so no version exists afterwards (no released
/// text fixes the order). The alternative — refusing after the commit — answers `4xx` for a
/// request whose VERSION is durable and whose response carries no `ETag` and no
/// `Location`, so the client's only recovery is to re-POST and duplicate
/// clinical content.
#[tokio::test]
async fn an_invalid_wrapper_tag_refuses_before_the_content_commits() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;

    let (status, h, body) = create_directory(&app, &ehr, Some(r#"key=" padded ""#)).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "ITEM_TAG.Inv_key_valid: a key may not carry surrounding whitespace: {body}"
    );
    assert!(
        h.get(header::ETAG).is_none() && h.get(header::LOCATION).is_none(),
        "a refused write creates nothing, so it identifies nothing"
    );
    assert_eq!(
        directory_status(&app, &ehr).await,
        StatusCode::NOT_FOUND,
        "NO version was created: the tag list is judged before the content commit"
    );

    // The accepting twin: the same commit with a well-formed tag succeeds.
    let (status, _h, body) = create_directory(&app, &ehr, Some(r#"key="padded""#)).await;
    assert_eq!(status, StatusCode::CREATED, "the valid twin: {body}");
    assert_eq!(directory_status(&app, &ehr).await, StatusCode::OK);
}

/// A wrapper header whose entry carries no `key` is refused too — `key` is the
/// one REQUIRED member of the operation the header wraps, so the wrapper cannot
/// admit what the operation refuses.
#[tokio::test]
async fn a_keyless_wrapper_entry_refuses_the_write() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;

    let (status, _h, body) = create_directory(&app, &ehr, Some(r#"value="orphan""#)).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a keyless wrapper entry must be refused, never skipped: {body}"
    );
    assert_eq!(
        directory_status(&app, &ehr).await,
        StatusCode::NOT_FOUND,
        "NO version was created"
    );
}

// ── Negotiation and preference branches of the dedicated tag operations ──────

/// `GET …/tags` with an XML `Accept` is refused, never answered in JSON.
///
/// ITS-REST overview `Resources.md` §"XML Format": "The client SHOULD use the
/// `Accept: application/xml` request header to specify the expected XML
/// response format. If the service cannot fulfill this aspect of the request,
/// it MUST respond with HTTP status code `406 Not Acceptable`." It cannot be
/// fulfilled here: the same section requires responses to "conform to the
/// [published XSDs]" and no published ITS-XML schema declares an `ITEM_TAG`
/// type at all.
#[tokio::test]
async fn a_tag_read_with_an_xml_accept_is_not_acceptable() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;
    let (put, text) = put_status_tags(&app, &ehr, &vo, &json!([{ "key": "alpha" }])).await;
    assert_eq!(put, StatusCode::NO_CONTENT, "seed: {text}");

    let req = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status/{vo}/tags"))
        .accept("application/xml")
        .build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(
        status,
        StatusCode::NOT_ACCEPTABLE,
        "no ITEM_TAG canonical-XML type is published, so the Accept cannot be fulfilled: {body}"
    );
}

/// `PUT …/tags` declaring a payload media type the collection has no
/// representation for is refused before anything is read.
///
/// ITS-REST overview `Resources.md` §"JSON Format": "If the service cannot
/// process the request payload as JSON format, it MUST respond with HTTP
/// status code `415 Unsupported Media Type`." The tag write declares
/// `application/json` only, and the refused replace must leave the addressed
/// collection exactly as it was.
#[tokio::test]
async fn a_tag_put_with_an_unprocessable_content_type_is_refused() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;
    let (put, text) = put_status_tags(&app, &ehr, &vo, &json!([{ "key": "alpha" }])).await;
    assert_eq!(put, StatusCode::NO_CONTENT, "seed: {text}");

    let req = common::req("PUT", format!("{BASE}/ehr/{ehr}/ehr_status/{vo}/tags"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(json!([{ "key": "beta" }]).to_string())
        .build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(
        status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "text/plain is no representation of the tag collection: {body}"
    );
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(
        tags.len(),
        1,
        "the refused replace changed nothing: {tags:?}"
    );
    assert_eq!(tags[0]["key"], "alpha");
}

/// An `ITEM_TAG` whose `value` is present but EMPTY breaks
/// `Inv_value_valid` — "`value /= Void implies not value.is_empty`" (RM
/// `UML/classes/org.openehr.rm.common.item_tag.adoc` §Invariants) — which is a
/// SEMANTIC failure of well-formed content, not a syntactic one: ITS-REST
/// overview `Requests_and_responses.md` §"HTTP status codes", the `422` row
/// ("The request was well-formed but was unable to be followed due to semantic
/// errors"); no released text splits the two, so this handling is ours.
#[tokio::test]
async fn a_tag_put_with_an_empty_value_is_unprocessable() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;
    let (put, text) = put_status_tags(&app, &ehr, &vo, &json!([{ "key": "alpha" }])).await;
    assert_eq!(put, StatusCode::NO_CONTENT, "seed: {text}");

    let (status, body) =
        put_status_tags(&app, &ehr, &vo, &json!([{ "key": "beta", "value": "" }])).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "ITEM_TAG.Inv_value_valid: a set value may not be empty: {body}"
    );
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(
        tags.len(),
        1,
        "the refused replace changed nothing: {tags:?}"
    );
    assert_eq!(tags[0]["key"], "alpha");
}

/// `Prefer: return=identifier` on a tag PUT answers `200` with the stored tag
/// list. The release is silent on the identifier of a tag collection (an
/// `ITEM_TAG` has no uid), RFC 7240 §4.2 lets the server choose the answer,
/// and FerroEHR answers the stored list (owner decision on #4475).
#[tokio::test]
async fn a_tag_put_preferring_an_identifier_answers_the_stored_list() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;

    let req = common::req("PUT", format!("{BASE}/ehr/{ehr}/ehr_status/{vo}/tags"))
        .header("Prefer", "return=identifier")
        .json(json!([{ "key": "alpha", "value": "a" }]).to_string())
        .build();
    let (status, h, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        h.get("preference-applied").and_then(|v| v.to_str().ok()),
        Some("return=identifier")
    );
    let answered: Vec<Value> = serde_json::from_str(&body).expect("a tag list");
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert_eq!(answered[0]["key"], "alpha");
    let stored = ehr_tags(&app, &ehr).await;
    assert_eq!(stored.len(), 1, "the write landed: {stored:?}");
}

/// Two entries of one PUT body sharing the `ITEM_TAG` identity — the
/// (`key`, `target_path`) pair (ITS-REST overview
/// `Requests_and_responses.md` §openehr-item-tag and
/// openehr-version-item-tag) — name one tag with two values, so the list is
/// refused and the stored one stays; the wrapper header is refused before the
/// content is committed.
#[tokio::test]
async fn a_duplicate_identity_pair_in_one_tag_list_is_refused() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;

    let (status, text) = put_status_tags(&app, &ehr, &vo, &json!([{ "key": "kept" }])).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let (status, text) = put_status_tags(
        &app,
        &ehr,
        &vo,
        &json!([
            { "key": "alpha", "value": "first" },
            { "key": "alpha", "value": "last" }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(tags.len(), 1, "the refused list replaces nothing: {tags:?}");
    assert_eq!(tags[0]["key"], "kept");

    let header = r#"key="alpha",value="first"; key="alpha",value="last""#;
    let (status, _h, body) = create_directory(&app, &ehr, Some(header)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        directory_status(&app, &ehr).await,
        StatusCode::NOT_FOUND,
        "the refused header commits no directory"
    );
}

/// `return=representation` carries the version the write committed, the one its
/// `ETag` names (ITS-REST overview `Requests_and_responses.md` §"`ETag` and
/// Last-Modified"), when another write lands before the answer is read.
///
/// The first request is polled by hand until its version is committed and no
/// further, so the second commits before the first reads what it answers. A
/// first request that answered before that is no such case, and the two begin
/// again from the version it left.
#[tokio::test]
async fn a_representation_is_the_version_its_etag_names() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let (status, _h, body) = create_directory(&app, &ehr, None).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let pool = db.pool();

    for path in ["ehr_status", "directory"] {
        let uri = format!("{BASE}/ehr/{ehr}/{path}");
        let met = async { while !second_lands_before_the_answer(&app, &pool, &uri).await {} };
        tokio::time::timeout(std::time::Duration::from_secs(30), met)
            .await
            .unwrap_or_else(|_| panic!("{path}: the second write lands before the answer"));
    }
}

/// Sends two writes to `uri`, the second once the first is committed, and
/// asserts that the first answers its own version; whether the second landed
/// before that answer.
async fn second_lands_before_the_answer(app: &Router, pool: &PgPool, uri: &str) -> bool {
    let (_s, h, read) = send(app, common::req("GET", uri).build()).await;
    let current = etag_uid(&h);
    let (object, trunk) = current.rsplit_once("::").expect("a version id");
    let next = trunk.parse::<i32>().expect("a trunk version") + 1;
    let own = format!("{object}::{next}");
    let mut content: Value = serde_json::from_str(&read).expect("the stored object");
    content.as_object_mut().expect("an object").remove("uid");
    let mut write = |name: &str, preceding: &str| {
        content["name"]["value"] = json!(name);
        common::req("PUT", uri)
            .if_match(format!("\"{preceding}\""))
            .prefer_representation()
            .json(content.to_string())
            .build()
    };
    let first = write("first", &current);
    let second = write("second", &own);

    // Whether every statement sent so far has run, and whether the first is committed.
    let state = "SELECT NOT EXISTS (SELECT 1 FROM pg_stat_activity \
           WHERE datname = current_database() AND state = 'active' \
             AND pid <> pg_backend_pid()), \
         EXISTS (SELECT 1 FROM version WHERE vo_id = $1::uuid AND trunk_version = $2)";
    let mut first = std::pin::pin!(send(app, first));
    let mut committed = false;
    let mut answer = None;
    while !committed && answer.is_none() {
        let polled = std::future::poll_fn(|cx| std::task::Poll::Ready(first.as_mut().poll(cx)));
        if let std::task::Poll::Ready(answered) = polled.await {
            answer = Some(answered);
            continue;
        }
        let mut idle = false;
        while !idle && !committed {
            (idle, committed) = sqlx::query_as(state)
                .bind(vo_of(&current))
                .bind(next)
                .fetch_one(pool)
                .await
                .expect("the versions read");
        }
    }
    let overlapped = answer.is_none();
    if overlapped {
        let (status, _h, body) = send(app, second).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }
    let (status, h, body) = match answer {
        Some(answer) => answer,
        None => first.await,
    };
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    assert_eq!(etag_uid(&h), own, "{uri}");
    let answered: Value = serde_json::from_str(&body).expect("the representation");
    assert_eq!(answered["uid"]["value"], json!(own), "{uri}");
    assert_eq!(answered["name"]["value"], "first", "{uri}");
    overlapped
}

/// An empty-string `target_path` normalizes to ABSENT — one identity, not two,
/// and therefore still addressable by the key-only DELETE route.
///
/// `target_path` is `String[0..1]` in the RM with no non-empty invariant
/// (`UML/classes/org.openehr.rm.common.item_tag.adoc`), while six of the seven
/// released `ItemTagOf<T>` examples spell it `""`, so the normalization is our
/// own — applied identically on the EHR and demographic families.
#[tokio::test]
async fn an_empty_target_path_is_stored_as_absent_and_stays_deletable() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;

    let (status, text) = put_status_tags(
        &app,
        &ehr,
        &vo,
        &json!([{ "key": "alpha", "value": "a", "target_path": "" }]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(tags.len(), 1, "{tags:?}");
    assert!(
        tags[0].get("target_path").is_none(),
        "an empty target_path is stored as absent, never served back as \"\": {tags:?}"
    );

    let req = common::req(
        "DELETE",
        format!("{BASE}/ehr/{ehr}/ehr_status/{vo}/tags/alpha"),
    )
    .build();
    let (status, _h, body) = send(&app, req).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "the key-only DELETE must reach a tag posted with target_path \"\": {body}"
    );
    assert_eq!(ehr_tags(&app, &ehr).await, Vec::<Value>::new());

    // The released 404 trigger set includes "when the ITEM_TAG identified by
    // the `key` does not exist", so the second identical DELETE is a miss.
    let req = common::req(
        "DELETE",
        format!("{BASE}/ehr/{ehr}/ehr_status/{vo}/tags/alpha"),
    )
    .build();
    assert_eq!(send(&app, req).await.0, StatusCode::NOT_FOUND);
}

/// Sends `body` to the tags of the `EHR_STATUS`, under `If-Match` when one is
/// given, and returns the status and the answer's `ETag`.
async fn put_status_tags_if(
    app: &Router,
    ehr: &str,
    status_vo: &str,
    if_match: Option<&str>,
    body: &Value,
) -> (StatusCode, Option<String>) {
    let uri = format!("{BASE}/ehr/{ehr}/ehr_status/{status_vo}/tags");
    let mut req = common::req("PUT", uri).json(body.to_string());
    if let Some(tag) = if_match {
        req = req.header(header::IF_MATCH, tag);
    }
    let (status, h, _body) = send(app, req.build()).await;
    let etag = h.get(header::ETAG).and_then(|v| v.to_str().ok());
    (status, etag.map(str::to_owned))
}

/// The `ETag` of the tag list of the `EHR_STATUS`.
async fn status_tags_etag(app: &Router, ehr: &str, status_vo: &str) -> String {
    let uri = format!("{BASE}/ehr/{ehr}/ehr_status/{status_vo}/tags");
    let (status, h, body) = send(app, common::req("GET", uri).build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let etag = h.get(header::ETAG).and_then(|v| v.to_str().ok());
    etag.expect("the list has an ETag").to_owned()
}

/// ITS-REST overview §"If-Match and accidental overwrites": a service that
/// receives `If-Match` with a condition that is false "MUST NOT perform the
/// requested method" and "MUST respond with HTTP status code `412`". The
/// `ETag` of a tag list is our own design.
#[tokio::test]
async fn a_tag_put_over_a_list_that_changed_is_refused() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;
    let empty = status_tags_etag(&app, &ehr, &vo).await;

    let first = json!([{ "key": "alpha", "value": "a" }]);
    let (status, after_first) =
        put_status_tags_if(&app, &ehr, &vo, Some(empty.as_str()), &first).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let current = status_tags_etag(&app, &ehr, &vo).await;
    assert_ne!(current, empty);
    assert_eq!(after_first.as_deref(), Some(current.as_str()));

    let second = json!([{ "key": "beta" }]);
    let (status, _) = put_status_tags_if(&app, &ehr, &vo, Some(empty.as_str()), &second).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    let tags = ehr_tags(&app, &ehr).await;
    assert_eq!(tags.len(), 1, "the refused write changed nothing: {tags:?}");
    assert_eq!(tags[0]["key"], "alpha");

    let both = json!([{ "key": "alpha", "value": "a" }, { "key": "beta" }]);
    let (status, _) = put_status_tags_if(&app, &ehr, &vo, Some(current.as_str()), &both).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(ehr_tags(&app, &ehr).await.len(), 2);

    // RFC 9110 §13.1.1: `*` holds for any current representation. Without the header there is no condition.
    for if_match in [Some("*"), None] {
        let (status, _) = put_status_tags_if(&app, &ehr, &vo, if_match, &second).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{if_match:?}");
    }
}

/// Of several writes made from one read, one is performed.
#[tokio::test]
async fn one_of_the_tag_puts_from_one_read_is_performed() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let vo = status_vo(&app, &ehr).await;
    let read = status_tags_etag(&app, &ehr, &vo).await;
    let bodies: Vec<Value> = (0..6)
        .map(|n| json!([{ "key": format!("tag-{n}") }]))
        .collect();
    let writes = bodies
        .iter()
        .map(|body| put_status_tags_if(&app, &ehr, &vo, Some(read.as_str()), body));
    let answers = futures::future::join_all(writes).await;
    let count = |of: StatusCode| answers.iter().filter(|(status, _)| *status == of).count();
    assert_eq!(count(StatusCode::NO_CONTENT), 1, "{answers:?}");
    assert_eq!(count(StatusCode::PRECONDITION_FAILED), 5, "{answers:?}");
    assert_eq!(ehr_tags(&app, &ehr).await.len(), 1);
}
