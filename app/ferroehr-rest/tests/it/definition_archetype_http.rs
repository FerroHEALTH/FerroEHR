// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The upload of an ADL 1.4 archetype (`POST /definition/archetype/adl1.4`) over
//! a real store. No openEHR specification governs the route: our own extension.

use axum::body::Body;
use http::{Request, StatusCode, header};

use crate::common;
use crate::common::EXT;
use crate::common::send;

/// A known-good ADL 1.4 source archetype: the same fixture the service-layer
/// Definitions battery uses, read from the shared corpus at
/// `corpus/fixtures/service/knowledge/archetypes`.
pub(crate) fn adl14_source() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/fixtures/service/knowledge/archetypes")
        .join("openEHR-EHR-COMPOSITION.prescription.v1.adl");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

const ADL14_ID: &str = "openEHR-EHR-COMPOSITION.prescription.v1";

fn post_text(path: &str, body: String) -> Request<Body> {
    common::req("POST", common::full(path))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(body)
        .build()
}

/// An upload answers `201` with the stored `ARCHETYPE_ID` and no `Location`, since
/// no address serves the source, and the archetype is stored as it was sent.
#[tokio::test]
async fn an_adl14_archetype_is_stored_as_it_was_sent() {
    let (pg, app) = common::test_router().await;
    let adl = adl14_source();
    let (status, headers, body) =
        send(&app, post_text("/definition/archetype/adl1.4", adl.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "upload: {body}");
    assert_eq!(body, format!("\"{ADL14_ID}\""));
    assert!(headers.get(header::LOCATION).is_none(), "{headers:?}");
    let stored: Vec<String> = sqlx::query_scalar("SELECT adl FROM clinical.archetype_store")
        .fetch_all(&pg.pool())
        .await
        .expect("the stored archetypes");
    assert_eq!(stored, [adl]);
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
