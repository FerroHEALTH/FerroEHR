// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the DEFINITION group's **archetype + artefact
//! extension** routes — the ADL 1.4 archetype store
//! (`/definition/archetype/adl1.4*`) and the ADL 2 archetype/artefact views
//! (`/definition/archetype/adl2*`, `/definition/artefact/adl2*`) — driven
//! through the assembled router over a real `FerroEhrService` on a real
//! `PostgreSQL`.
//!
//! **No openEHR spec governs these routes**: the released Definition API
//! provisions operational templates only
//! (`specifications/operations/definition_template_adl{1.4,2}_*.yaml`). The
//! operations and their wire shape are our own design/extension
//! for both generations. What is asserted here is exactly what the CNF
//! `adl14-archetype` / `adl2-archetype` `served_extensions` families declare.
use axum::body::Body;
use http::{Request, StatusCode, header};

use crate::common;
use crate::common::EXT;
use crate::common::send;

/// A known-good ADL 1.4 source archetype: the same fixture the service-layer
/// Definitions battery uses, read from the shared corpus at
/// `corpus/fixtures/service/knowledge/archetypes`.
fn adl14_source() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/fixtures/service/knowledge/archetypes")
        .join("openEHR-EHR-COMPOSITION.prescription.v1.adl");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

const ADL14_ID: &str = "openEHR-EHR-COMPOSITION.prescription.v1";

fn get(path: &str) -> Request<Body> {
    common::req("GET", common::full(path)).build()
}

fn delete(path: &str) -> Request<Body> {
    common::req("DELETE", common::full(path)).build()
}

fn post_text(path: &str, body: String) -> Request<Body> {
    common::req("POST", common::full(path))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(body)
        .build()
}

/// The full ADL 1.4 archetype lifecycle over the extension wire: an empty store
/// lists `[]`, an upload answers `201` + `Location` + the stored
/// `ARCHETYPE_ID`, the source comes back byte-identical as `text/plain`, the id
/// appears in the list, and the delete answers `204` and makes both the read
/// and a second delete `404` (`artefact_does_not_exist`).
#[tokio::test]
async fn the_adl14_archetype_store_round_trips_over_the_extension_wire() {
    let (_pg, app) = common::test_router().await;

    let (status, _, body) = send(&app, get("/definition/archetype/adl1.4")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "[]", "an empty store lists an empty collection");

    let adl = adl14_source();
    let (status, headers, body) =
        send(&app, post_text("/definition/archetype/adl1.4", adl.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "upload: {body}");
    assert_eq!(
        body,
        format!("\"{ADL14_ID}\""),
        "the create returns the stored ARCHETYPE_ID"
    );
    let location = headers
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        location.ends_with(&format!("/definition/archetype/adl1.4/{ADL14_ID}")),
        "Location must address the stored archetype; has {location:?}"
    );

    let (status, headers, stored) = send(
        &app,
        get(&format!("/definition/archetype/adl1.4/{ADL14_ID}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored, adl, "the stored source is returned verbatim");
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        content_type.starts_with("text/plain"),
        "ADL source is served as text/plain; has {content_type:?}"
    );

    let (status, _, body) = send(&app, get("/definition/archetype/adl1.4")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, format!("[\"{ADL14_ID}\"]"));

    let (status, _, body) = send(
        &app,
        delete(&format!("/definition/archetype/adl1.4/{ADL14_ID}")),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "delete: {body}");

    for req in [
        get(&format!("/definition/archetype/adl1.4/{ADL14_ID}")),
        delete(&format!("/definition/archetype/adl1.4/{ADL14_ID}")),
    ] {
        let (status, _, body) = send(&app, req).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "a removed archetype is gone: {body}"
        );
    }
}

/// The upload's two refusals: a source that is not a valid ADL 1.4 archetype is
/// `422`, and a payload DECLARING a media type the
/// route cannot process as ADL source is `415`.
#[tokio::test]
async fn the_adl14_upload_refuses_invalid_source_and_a_wrong_media_type() {
    let (_pg, app) = common::test_router().await;

    let (status, _, body) = send(
        &app,
        post_text(
            "/definition/archetype/adl1.4",
            "this is not an archetype".to_owned(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let req = common::req("POST", format!("{EXT}/definition/archetype/adl1.4"))
        .json(adl14_source())
        .build();
    let (status, _, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{body}");
}

/// The ADL 2 views on an empty store: both lists answer `[]` and both counts
/// the bare JSON integer `0`, and a DELETE of an absent artefact is `404`
/// (`artefact_does_not_exist`).
#[tokio::test]
async fn the_adl2_archetype_and_artefact_views_answer_their_shapes() {
    let (_pg, app) = common::test_router().await;

    for path in ["/definition/archetype/adl2", "/definition/artefact/adl2"] {
        let (status, _, body) = send(&app, get(path)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert_eq!(body, "[]", "{path}");
    }
    for path in [
        "/definition/archetype/adl2/count",
        "/definition/artefact/adl2/count",
    ] {
        let (status, _, body) = send(&app, get(path)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert_eq!(body, "0", "{path} returns a bare JSON integer");
    }

    let (status, _, body) = send(
        &app,
        delete("/definition/artefact/adl2/openEHR-EHR-COMPOSITION.absent.v1.0.0"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// The `offset` / `fetch` list cursor is honoured on
/// the list routes, and a non-numeric cursor is a `400`.
#[tokio::test]
async fn the_list_cursor_pages_and_refuses_a_non_numeric_value() {
    let (_pg, app) = common::test_router().await;

    let (status, _, body) = send(
        &app,
        post_text("/definition/archetype/adl1.4", adl14_source()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, _, body) = send(&app, get("/definition/archetype/adl1.4?offset=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "[]", "an offset past the end yields nothing");

    let (status, _, body) = send(&app, get("/definition/archetype/adl1.4?fetch=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, format!("[\"{ADL14_ID}\"]"));

    let (status, _, _) = send(&app, get("/definition/archetype/adl1.4?offset=many")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// An authored ADL 2 archetype from the shared corpus.
const ADL2_ARCHETYPE: &str =
    include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls");
const ADL2_ARCHETYPE_ID: &str = "openEHR-EHR-COMPOSITION.cnf_encounter.v1.0.0";

/// A self-contained ADL 2 operational template from the shared corpus.
const ADL2_OPT: &str = include_str!("../../../../corpus/fixtures/adl2/opt/minimal.adls");
const ADL2_OPT_ID: &str = "openEHR-EHR-COMPOSITION.cnf_minimal.v1.0.0";

/// The ADL 2 archetype pair: an upload answers `201` with the stored HRID and
/// a `Location` under `/definition/archetype/adl2`, the source comes back
/// byte-identical as `text/plain`, and the archetype list names it.
#[tokio::test]
async fn the_adl2_archetype_store_takes_and_serves_one_archetype() {
    let (_pg, app) = common::test_router().await;

    let (status, headers, body) = send(
        &app,
        post_text("/definition/archetype/adl2", ADL2_ARCHETYPE.to_owned()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "upload: {body}");
    assert_eq!(body, format!("\"{ADL2_ARCHETYPE_ID}\""));
    let location = headers
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        location.ends_with(&format!("/definition/archetype/adl2/{ADL2_ARCHETYPE_ID}")),
        "Location must address the stored archetype; has {location:?}"
    );

    let (status, headers, stored) = send(
        &app,
        get(&format!("/definition/archetype/adl2/{ADL2_ARCHETYPE_ID}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        stored, ADL2_ARCHETYPE,
        "the stored source is returned verbatim"
    );
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        content_type.starts_with("text/plain"),
        "ADL source is served as text/plain; has {content_type:?}"
    );

    let (status, _, body) = send(&app, get("/definition/archetype/adl2")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, format!("[\"{ADL2_ARCHETYPE_ID}\"]"));
}

/// The read matches the HRID case-insensitively (BASE `master05`
/// §Composite Identifiers and Case).
#[tokio::test]
async fn the_adl2_archetype_read_matches_the_hrid_in_any_case() {
    let (_pg, app) = common::test_router().await;
    let (status, _, body) = send(
        &app,
        post_text("/definition/archetype/adl2", ADL2_ARCHETYPE.to_owned()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "upload: {body}");

    let (status, _, stored) = send(
        &app,
        get(&format!(
            "/definition/archetype/adl2/{}",
            ADL2_ARCHETYPE_ID.to_uppercase()
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert_eq!(stored, ADL2_ARCHETYPE);
}

/// The read is `404` for an HRID nothing is stored under, and for a stored
/// template's HRID, which names no archetype.
#[tokio::test]
async fn the_adl2_archetype_read_is_not_found_for_an_absent_id_and_a_template() {
    let (_pg, app) = common::test_router().await;

    let (status, _, body) = send(
        &app,
        get("/definition/archetype/adl2/openEHR-EHR-COMPOSITION.absent.v1.0.0"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, _, body) = send(
        &app,
        post_text("/definition/template/adl2", ADL2_OPT.to_owned()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "template upload: {body}");
    let (status, _, body) = send(
        &app,
        get(&format!("/definition/archetype/adl2/{ADL2_OPT_ID}")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// The upload refuses an operational template with `422` and stores nothing.
#[tokio::test]
async fn the_adl2_archetype_upload_refuses_an_operational_template() {
    let (_pg, app) = common::test_router().await;

    let (status, _, body) = send(
        &app,
        post_text("/definition/archetype/adl2", ADL2_OPT.to_owned()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("operational_template"), "{body}");

    let (status, _, body) = send(&app, get("/definition/artefact/adl2")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "[]", "a refused upload stores nothing");
}

/// The upload's other refusals: source that does not parse is `400`, a second
/// upload of a stored HRID is `409`, and a payload declaring another media type
/// is `415`.
#[tokio::test]
async fn the_adl2_archetype_upload_refuses_bad_source_a_duplicate_and_a_wrong_media_type() {
    let (_pg, app) = common::test_router().await;

    let (status, _, body) = send(
        &app,
        post_text(
            "/definition/archetype/adl2",
            "this is not an archetype".to_owned(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let upload = || post_text("/definition/archetype/adl2", ADL2_ARCHETYPE.to_owned());
    let (status, _, body) = send(&app, upload()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, _, body) = send(&app, upload()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let req = common::req("POST", format!("{EXT}/definition/archetype/adl2"))
        .json(ADL2_ARCHETYPE)
        .build();
    let (status, _, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{body}");
}
