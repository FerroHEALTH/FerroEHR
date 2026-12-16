// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION read in canonical XML, FLAT or STRUCTURED, or in canonical
//! JSON by a client that takes no gzip, is rendered once per version and
//! form, kept in the version copy with the stored bytes it was rendered from,
//! and served from it on a repeated read (#7696, #7701). Every
//! answer is byte for byte the rendering of the stored canonical JSON: the
//! typed COMPOSITION written as canonical XML (ITS-REST `Resources.md` §XML
//! Format) or flattened with the template's web template (ITS-REST
//! §Simplified Formats). Keeping the forms is our own design.

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use http_body_util::BodyExt as _;
use openehr_rm::prelude::Composition;
use tower::ServiceExt as _;

use crate::access_evaluator_http::{app, credential, ehr_with_composition};
use crate::common::{BASE, ips_opt_xml};

const XML: &str = "application/xml";
const XML_V1: &str = "application/xml;version=1";
const FLAT: &str = "application/openehr.wt.flat+json";
const STRUCTURED: &str = "application/openehr.wt.structured+json";

/// The nurse's read of `uri` under `accept`: its status, `Content-Type` and
/// body.
async fn read(app: &Router, uri: &str, accept: &str) -> (StatusCode, String, Vec<u8>) {
    let request = Request::get(uri)
        .header(header::AUTHORIZATION, credential("nurse"))
        .header(header::ACCEPT, accept)
        .body(Body::empty())
        .expect("a request");
    let response = app.clone().oneshot(request).await.expect("a response");
    let status = response.status();
    let media = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("the body")
        .to_bytes()
        .to_vec();
    (status, media, body)
}

/// The stored COMPOSITION rendered in `accept` with no copy between: the
/// canonical JSON read, typed, and written or flattened.
fn rendered(json: &[u8], accept: &str) -> Vec<u8> {
    let typed: Composition =
        openehr_its::json::from_canonical_slice(json).expect("the stored body reads typed");
    let wt = || {
        let opt = openehr_its::opt14::from_xml(&ips_opt_xml()).expect("the IPS OPT parses");
        openehr_sdt::flat::webtemplate::builder::build_web_template(&opt)
            .expect("the IPS web template builds")
    };
    match accept {
        XML | XML_V1 => {
            let ns = if accept == XML {
                openehr_its::xml::runtime::Namespace::V2
            } else {
                openehr_its::xml::runtime::Namespace::V1
            };
            openehr_its::xml::runtime::to_xml(&typed, "composition", ns)
                .expect("the IPS composition writes as XML")
                .into_bytes()
        }
        FLAT => openehr_sdt::flat::convert::rm_to_flat_text(&typed, &wt())
            .expect("the IPS composition flattens")
            .into_bytes(),
        _ => openehr_sdt::flat::convert::rm_to_structured_text(&typed, &wt())
            .expect("the IPS composition structures")
            .into_bytes(),
    }
}

/// The renderings the version copy holds.
pub(crate) fn renderings(service: &ferroehr::service::FerroEhrService) -> u64 {
    service
        .copies_held()
        .into_iter()
        .find(|(copy, _)| *copy == "object_version_rendered")
        .map(|(_, held)| held.entries)
        .expect("the copy reports its renderings")
}

#[tokio::test]
async fn a_repeated_read_serves_the_kept_rendering_byte_for_byte() {
    let (_db, _pool, service, app) = app().await;
    let (ehr, vo) = ehr_with_composition(&app).await;
    let latest = format!("{BASE}/ehr/{ehr}/composition/{vo}");
    let (status, _, json) = read(&app, &latest, "application/json").await;
    assert_eq!(status, StatusCode::OK, "the JSON read");
    service.upkeep().await;
    assert_eq!(
        renderings(&service),
        1,
        "the inflated JSON of an identity read"
    );
    let forms = [XML, XML_V1, FLAT, STRUCTURED];
    for (kept, accept) in forms.into_iter().enumerate() {
        let expected = rendered(&json, accept);
        let (status, media, first) = read(&app, &latest, accept).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{accept}: {}",
            String::from_utf8_lossy(&first)
        );
        assert!(
            first == expected,
            "{accept}: the first read is the stored body rendered"
        );
        service.upkeep().await;
        assert_eq!(
            renderings(&service),
            u64::try_from(kept + 2).expect("a count")
        );
        let (status, again, second) = read(&app, &latest, accept).await;
        assert_eq!(status, StatusCode::OK, "{accept} again");
        assert_eq!(again, media, "{accept}: the same media type");
        assert!(
            second == expected,
            "{accept}: the kept rendering is the same bytes"
        );
    }

    // A read by version id finds the renderings of the same version and digest.
    let stored: serde_json::Value = serde_json::from_slice(&json).expect("the JSON body");
    let uid = stored["uid"]["value"].as_str().expect("the version uid");
    let version = format!("{BASE}/ehr/{ehr}/composition/{uid}");
    let (status, _, by_id) = read(&app, &version, FLAT).await;
    assert_eq!(status, StatusCode::OK, "the version read");
    assert!(by_id == rendered(&json, FLAT), "the version read's FLAT");
    service.upkeep().await;
    assert_eq!(renderings(&service), 5, "no rendering is kept twice");
}
