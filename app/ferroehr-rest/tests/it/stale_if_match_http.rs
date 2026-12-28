// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of an `EHR_STATUS` or a COMPOSITION whose `If-Match` names a
//! version that is no longer the newest: `412` with the newest `version_uid`
//! in `ETag` and no `Location` (ITS-REST `responses/412_EHR_STATUS.yaml` and
//! `412_COMPOSITION.yaml`, whose `Location` is deprecated), and nothing is
//! stored.

use http::{StatusCode, header};
use serde_json::Value;

use crate::common;
use crate::common::{BASE, create_ehr, etag_uid, header, send};

/// Updates `path` twice over `first` with `body`, and asserts that the second
/// update is told of the version the first one made; that version's uid.
async fn updated_once(app: &axum::Router, path: &str, first: &str, body: &Value) -> String {
    let update = || {
        common::req("PUT", format!("{BASE}/{path}"))
            .if_match(format!("\"{first}\""))
            .json(body.to_string())
            .build()
    };
    let (status, headers, said) = send(app, update()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{path}: {said}");
    let newest = etag_uid(&headers);
    assert_ne!(newest, first);

    let (status, headers, said) = send(app, update()).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{path}: {said}");
    assert_eq!(
        header(&headers, header::ETAG),
        Some(format!("W/\"{newest}\"").as_str()),
        "{path}"
    );
    assert_eq!(header(&headers, header::LOCATION), None, "{path}");
    newest
}

#[tokio::test]
async fn a_stale_update_of_an_ehr_status_is_412_with_the_newest_version() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ehr = create_ehr(&app).await;
    let path = format!("ehr/{ehr}/ehr_status");
    let read = || common::req("GET", format!("{BASE}/{path}")).build();
    let (_, mut body) = common::send_json(&app, read()).await;
    let first = body["uid"]["value"].as_str().expect("a uid").to_owned();
    body.as_object_mut().expect("an EHR_STATUS").remove("uid");

    let newest = updated_once(&app, &path, &first, &body).await;
    let (_, current) = common::send_json(&app, read()).await;
    assert_eq!(current["uid"]["value"], newest.as_str());
}

#[tokio::test]
async fn a_stale_update_of_a_composition_is_412_with_the_newest_version() {
    let (_pg, app) = common::app(common::api_config(false)).await;
    let ehr = create_ehr(&app).await;
    let template = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (status, _, said) = send(&app, template).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let body = common::ips_canonical_composition();
    let create = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .json(body.to_string())
        .build();
    let (status, headers, said) = send(&app, create).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let mut body = body;
    body.as_object_mut().expect("a COMPOSITION").remove("uid");
    let first = etag_uid(&headers);
    let object = first.split("::").next().expect("an object id");

    let path = format!("ehr/{ehr}/composition/{object}");
    let newest = updated_once(&app, &path, &first, &body).await;
    let read = common::req("GET", format!("{BASE}/{path}")).build();
    let (_, headers, _) = send(&app, read).await;
    assert_eq!(etag_uid(&headers), newest);
}
