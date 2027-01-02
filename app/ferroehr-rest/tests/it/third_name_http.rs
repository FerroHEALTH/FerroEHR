// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A node under the id of siblings that all have a fixed name, whose own name
//! is none of theirs, is refused by each route that commits it
//! (AOM 1.4 `c_attribute.adoc`, `any_allowed`).

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common::{self, BASE, etag_uid, send};
use crate::composition_validation_http::{item_narrowing_composition, item_narrowing_opt};

/// The template every case commits under.
const TEMPLATE: &str = "third_name.v1";

/// The template with a "First" and a "Second" element of one id, each a count of
/// zero to ten.
fn template() -> String {
    template_of(&["First", "Second"], "")
}

/// The template with one element "First" of its id, itself named "Report" or "Letter".
fn template_of_one() -> String {
    template_of(&["First"], "<list>Report</list><list>Letter</list>")
}

/// The template with an element for each of `elements`, its root held to the names `root`.
fn template_of(elements: &[&str], root: &str) -> String {
    let once = "<lower_included>true</lower_included><upper_included>true</upper_included>\
                <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
                <lower>1</lower><upper>1</upper>";
    let single = |attribute: &str, child: String| {
        format!(
            r#"<attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>{attribute}</rm_attribute_name><existence>{once}</existence>{child}</attributes>"#
        )
    };
    let object = |rm_type: &str, inner: String| {
        format!(
            r#"<children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>{rm_type}</rm_type_name><occurrences>{once}</occurrences><node_id />{inner}</children>"#
        )
    };
    let primitive = |rm_type: &str, item: String| {
        format!(
            r#"<children xsi:type="C_PRIMITIVE_OBJECT"><rm_type_name>{rm_type}</rm_type_name><occurrences>{once}</occurrences><node_id />{item}</children>"#
        )
    };
    let ten = once.replace(
        "<lower>1</lower><upper>1</upper>",
        "<lower>0</lower><upper>10</upper>",
    );
    let range = format!(r#"<item xsi:type="C_INTEGER"><range>{ten}</range></item>"#);
    let count = object("DV_COUNT", single("magnitude", primitive("INTEGER", range)));
    let named = |list: &str| {
        let text = format!(r#"<item xsi:type="C_STRING">{list}</item>"#);
        single(
            "name",
            object("DV_TEXT", single("value", primitive("STRING", text))),
        )
    };
    let constrained = |name: &str| {
        let name = named(&format!("<list>{name}</list>"));
        format!("{name}{}", single("value", count.clone()))
    };
    let opt = item_narrowing_opt(TEMPLATE, "6f0b7a0e-3c1d-4a55-9d0e-51c2a7be8272", "ELEMENT");
    let start = opt
        .find(r#"<children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>ELEMENT<"#)
        .expect("the element");
    let end = "<node_id>at0004</node_id></children>";
    let (before, rest) = opt.split_at(start);
    let (element, after) = rest.split_once(end).expect("the element's end");
    let sibling = |name: &&str| {
        format!(
            "{element}<node_id>at0004</node_id>{}</children>",
            constrained(name)
        )
    };
    let siblings: String = elements.iter().map(sibling).collect();
    let opt = format!("{before}{siblings}{after}");
    if root.is_empty() {
        return opt;
    }
    let first = r#"<attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>category<"#;
    opt.replacen(first, &format!("{}{first}", named(root)), 1)
}

/// A COMPOSITION with one element named `name` that counts `magnitude`.
fn composition(name: &str, magnitude: i64) -> Value {
    item_narrowing_composition(
        TEMPLATE,
        &json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": name },
            "archetype_node_id": "at0004",
            "value": { "_type": "DV_COUNT", "magnitude": magnitude },
        }),
    )
}

/// A fresh EHR beside the uploaded `template`.
async fn app_with(template: String) -> (testkit::TestDb, Router, String) {
    let (pg, app) = common::test_router().await;
    let (status, h, body) = send(&app, common::req("POST", format!("{BASE}/ehr")).build()).await;
    assert_eq!(status, StatusCode::CREATED, "ehr create: {body}");
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(template)
        .build();
    let (status, _h, body) = send(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    (pg, app, etag_uid(&h))
}

#[tokio::test]
async fn a_composition_with_a_node_under_a_third_name_is_refused() {
    let (_pg, app, ehr) = app_with(template()).await;
    for (name, magnitude, expected) in [
        ("Second", 5, StatusCode::CREATED),
        ("Second", 99, StatusCode::UNPROCESSABLE_ENTITY),
        ("Other", 5, StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .json(composition(name, magnitude).to_string())
            .build();
        let (status, _h, body) = send(&app, commit).await;
        assert_eq!(status, expected, "{name} {magnitude}: {body}");
    }
}

#[tokio::test]
async fn a_contribution_with_a_node_under_a_third_name_is_refused() {
    let (_pg, app, ehr) = app_with(template()).await;
    let coded = |code: &str, value: &str| {
        json!({
            "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code,
            },
        })
    };
    let audit = json!({
        "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "test" },
    });
    for (name, magnitude, expected) in [
        ("Second", 5, StatusCode::CREATED),
        ("Second", 99, StatusCode::UNPROCESSABLE_ENTITY),
        ("Other", 5, StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let body = json!({
            "versions": [{
                "data": composition(name, magnitude),
                "lifecycle_state": coded("532", "complete"),
                "commit_audit": audit,
            }],
            "audit": audit,
        });
        let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
            .json(body.to_string())
            .build();
        let (status, _h, body) = send(&app, commit).await;
        assert_eq!(status, expected, "{name} {magnitude}: {body}");
    }
}

/// A new version, a draft too, is held to the same.
#[tokio::test]
async fn an_update_with_a_node_under_a_third_name_is_refused() {
    let (_pg, app, ehr) = app_with(template()).await;
    let create = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .json(composition("Second", 5).to_string())
        .build();
    let (status, h, body) = send(&app, create).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let version = etag_uid(&h);
    let object = version.split("::").next().expect("an object id");
    for state in ["532", "553"] {
        let update = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
            .header(header::IF_MATCH, format!("\"{version}\""))
            .header("prefer", "return=representation")
            .header(
                "openehr-version",
                format!("lifecycle_state.code_string=\"{state}\""),
            )
            .json(composition("Other", 5).to_string())
            .build();
        let (status, _h, body) = send(&app, update).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{state}: {body}");
        assert!(body.contains("'First', 'Second'"), "{state}: {body}");
    }
}

/// A closed list of names holds a node alone under its id and the composition itself (ADL 1.4
/// `master05-cadl.adoc` §List of Strings; AOM 1.4 `c_string.adoc`, `list_open`), in a commit
/// and in a new version, a draft too. The answer names the allowed names.
#[tokio::test]
async fn a_name_outside_a_closed_list_is_refused_for_a_node_alone_and_the_root() {
    let (_pg, app, ehr) = app_with(template_of_one()).await;
    let record = |root: &str, element: &str| {
        let mut record = composition(element, 5);
        record["name"]["value"] = json!(root);
        record.to_string()
    };
    let mut version = String::new();
    for (root, element, allowed) in [
        ("Report", "First", None),
        ("Letter", "First", None),
        ("Report", "Other", Some("'First'")),
        ("Other", "First", Some("'Report', 'Letter'")),
    ] {
        let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .header("prefer", "return=representation")
            .json(record(root, element))
            .build();
        let (status, h, body) = send(&app, commit).await;
        let Some(allowed) = allowed else {
            assert_eq!(status, StatusCode::CREATED, "{root} {element}: {body}");
            version = etag_uid(&h);
            continue;
        };
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{root} {element}: {body}"
        );
        assert!(body.contains(allowed), "{root} {element}: {body}");
        let object = version.split("::").next().expect("an object id");
        for state in ["532", "553"] {
            let update = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
                .header(header::IF_MATCH, format!("\"{version}\""))
                .header("prefer", "return=representation")
                .header(
                    "openehr-version",
                    format!("lifecycle_state.code_string=\"{state}\""),
                )
                .json(record(root, element))
                .build();
            let (status, _h, body) = send(&app, update).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{state}: {body}");
            assert!(body.contains(allowed), "{state}: {body}");
        }
    }
}
