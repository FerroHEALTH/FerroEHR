// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION committed as canonical XML is stored with all the text its
//! document holds, and one that says something twice is refused. ITS-REST
//! `docs/overview/Resources.md` §XML Format: a payload "MUST conform to the
//! published XSDs"; XML 1.0 §2.7: a CDATA section holds character data.

use axum::Router;
use http::{StatusCode, header};
use serde_json::Value;

use crate::common;
use crate::common::{BASE, etag_uid, ips_canonical_composition, ips_opt_xml, send};

/// The `context/setting` value of the IPS composition, as its XML writes it.
const SETTING: &str = "<value>other care</value>";

/// A server with the IPS template, one EHR, and the IPS composition as the
/// canonical XML the server itself serves for it.
async fn served_as_xml() -> (testkit::TestDb, Router, String, String) {
    let (pg, app) = common::app(common::api_config(false)).await;
    let ehr_id = common::create_ehr(&app).await;
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(ips_opt_xml())
        .build();
    let (status, _h, body) = send(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");

    let uri = format!("{BASE}/ehr/{ehr_id}/composition");
    let commit = common::req("POST", uri.clone())
        .json(ips_canonical_composition().to_string())
        .build();
    let (status, headers, body) = send(&app, commit).await;
    assert_eq!(status, StatusCode::CREATED, "JSON commit: {body}");
    let xml = read(&app, &uri, &etag_uid(&headers), "application/xml").await;
    assert!(xml.contains(SETTING), "the fixture names its setting");
    (pg, app, uri, xml)
}

/// The representation of the version `uid` in `accept`.
async fn read(app: &Router, uri: &str, uid: &str, accept: &str) -> String {
    let get = common::req("GET", format!("{uri}/{uid}"))
        .accept(accept)
        .build();
    let (status, _h, body) = send(app, get).await;
    assert_eq!(status, StatusCode::OK, "{accept}: {body}");
    body
}

/// Commits `xml` as canonical XML.
async fn commit(app: &Router, uri: &str, xml: String) -> (StatusCode, http::HeaderMap, String) {
    let post = common::req("POST", uri.to_owned())
        .header(header::CONTENT_TYPE, "application/xml")
        .body(xml)
        .build();
    send(app, post).await
}

#[tokio::test]
async fn text_in_a_cdata_section_is_stored_and_served() {
    let (_pg, app, uri, xml) = served_as_xml().await;
    let written = xml.replacen(SETTING, "<value>other<![CDATA[ care]]></value>", 1);
    let (status, headers, body) = commit(&app, &uri, written).await;
    assert_eq!(status, StatusCode::CREATED, "XML commit: {body}");
    let uid = etag_uid(&headers);

    let served = read(&app, &uri, &uid, "application/xml").await;
    assert!(served.contains(SETTING), "the XML keeps the whole text");
    let served: Value =
        serde_json::from_str(&read(&app, &uri, &uid, "application/json").await).unwrap();
    assert_eq!(served["context"]["setting"]["value"], "other care");
}

/// A refused document stores nothing, and its refusal names the element and
/// never the text.
#[tokio::test]
async fn a_repeated_element_loose_text_and_an_undeclared_attribute_are_refused() {
    let (_pg, app, uri, xml) = served_as_xml().await;
    for (written, named) in [
        (format!("{SETTING}<value>home</value>"), "value"),
        (format!("{SETTING}loose words"), "DV_CODED_TEXT"),
        (
            SETTING.replacen("<value>", "<value comment=\"loose words\">", 1),
            "the attribute comment",
        ),
    ] {
        let (status, _h, body) = commit(&app, &uri, xml.replacen(SETTING, &written, 1)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains(named), "{body}");
        assert!(!body.contains("loose words"), "{body}");
    }
}
