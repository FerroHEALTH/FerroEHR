// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A version stored before a rule came stays usable: it is read, it is updated by a
//! document that keeps the rule, and a sender's document that breaks it is refused
//! (#8182). Each rule that refuses what a sender writes has its row in [`RULES`]; the
//! export of such a version is held in `contribution_stored_form`. A
//! `553|incomplete|` commit stores the text it was sent (RM common master06
//! §Incomplete Content), which is how such a version comes to be.

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common;
use crate::common::{BASE, req, send};

fn coded(code: &str, value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT", "value": value,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": code }
    })
}

fn quantity(magnitude: f64) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" })
}

/// One rule, by the value of an `ELEMENT` that breaks it.
struct Rule {
    /// What the refusal of a sender's document names.
    named: &'static str,
    /// The value stored before the rule.
    before: fn() -> Value,
    /// What its canonical XML says of it.
    read_as: &'static [&'static str],
    /// The value as the rule wants it.
    kept: fn() -> Value,
}

const RULES: [Rule; 1] = [
    // BASE `interval.adoc`, ITS-JSON and ITS-XML demand both `*_unbounded` flags; each
    // follows the limit that is there.
    Rule {
        named: "lower_unbounded",
        before: || json!({ "_type": "DV_INTERVAL", "lower": quantity(1.0), "upper": quantity(2.0) }),
        read_as: &[
            "<lower_unbounded>false</lower_unbounded>",
            "<upper_unbounded>false</upper_unbounded>",
        ],
        kept: || {
            json!({ "_type": "DV_INTERVAL", "lower": quantity(1.0), "upper": quantity(2.0),
                "lower_unbounded": false, "upper_unbounded": false,
                "lower_included": true, "upper_included": true })
        },
    },
];

/// A COMPOSITION whose one value is `value`.
fn composition_of(value: &Value) -> Value {
    let phrase = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code })
    };
    json!({
        "_type": "COMPOSITION",
        "name": { "_type": "DV_TEXT", "value": "Encounter" },
        "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-COMPOSITION.encounter.v1" },
            "rm_version": "1.1.0" },
        "language": phrase("ISO_639-1", "en"),
        "territory": phrase("ISO_3166-1", "NL"),
        "category": coded("433", "event"),
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Author" },
        "content": [{
            "_type": "ADMIN_ENTRY",
            "name": { "_type": "DV_TEXT", "value": "Admin" },
            "archetype_node_id": "openEHR-EHR-ADMIN_ENTRY.admin.v1",
            "archetype_details": { "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                    "value": "openEHR-EHR-ADMIN_ENTRY.admin.v1" },
                "rm_version": "1.1.0" },
            "language": phrase("ISO_639-1", "en"),
            "encoding": phrase("IANA_character-sets", "UTF-8"),
            "subject": { "_type": "PARTY_SELF" },
            "data": { "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "Tree" },
                "archetype_node_id": "at0001",
                "items": [{ "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "Range" },
                    "archetype_node_id": "at0002",
                    "value": value }] }
        }]
    })
}

/// The value of [`composition_of`].
const VALUE: &str = "/content/0/data/items/0/value";

/// The answer to committing `data` as the one member of a CONTRIBUTION in the
/// lifecycle state `state`.
async fn contribute(app: &Router, ehr: &str, data: &Value, state: Value) -> (StatusCode, String) {
    let audit = json!({
        "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "committer" }
    });
    let body = json!({
        "versions": [{ "data": data, "lifecycle_state": state, "commit_audit": audit }],
        "audit": audit
    });
    let request = req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
        .prefer_representation()
        .json(body.to_string())
        .build();
    let (status, _headers, text) = send(app, request).await;
    (status, text)
}

#[tokio::test]
async fn a_version_stored_before_a_rule_is_read_and_updated() {
    let (_db, app) = common::app(common::api_config(false)).await;
    for rule in &RULES {
        held_to(&app, rule).await;
    }
}

/// Commits a version that breaks `rule` as it was once stored, and holds what a
/// reader and a writer get of it.
async fn held_to(app: &Router, rule: &Rule) {
    let (status, _h, text) = send(
        app,
        req("POST", format!("{BASE}/ehr"))
            .header(
                header::HeaderName::from_static("prefer"),
                "return=representation",
            )
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let ehr: Value = serde_json::from_str(&text).expect("the EHR is JSON");
    let ehr = ehr["ehr_id"]["value"]
        .as_str()
        .expect("an ehr_id")
        .to_owned();

    let sent = composition_of(&(rule.before)());
    let (status, text) = contribute(app, &ehr, &sent, coded("532", "complete")).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a sender states them: {text}"
    );
    assert!(text.contains(rule.named), "{text}");

    let (status, text) = contribute(app, &ehr, &sent, coded("553", "incomplete")).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let committed: Value = serde_json::from_str(&text).expect("the CONTRIBUTION is JSON");
    let uid = committed["versions"][0]["id"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("a version uid: {committed}"))
        .to_owned();
    let address = format!("{BASE}/ehr/{ehr}/composition/{uid}");

    let (status, _h, text) = send(app, req("GET", address.as_str()).build()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let mut stored: Value = serde_json::from_str(&text).expect("the COMPOSITION is JSON");
    assert_eq!(
        stored.pointer(VALUE),
        sent.pointer(VALUE),
        "it is stored as it was sent"
    );

    let (status, _h, xml) = send(
        app,
        req("GET", address.as_str())
            .header(header::ACCEPT, "application/xml")
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{xml}");
    for text in rule.read_as {
        assert!(xml.contains(text), "{text}: {xml}");
    }

    let container = uid.split("::").next().expect("the container id");
    let update = |body: &Value| {
        req("PUT", format!("{BASE}/ehr/{ehr}/composition/{container}"))
            .prefer_representation()
            .header(header::IF_MATCH, format!("\"{uid}\""))
            .json(body.to_string())
            .build()
    };
    let (status, _h, text) = send(app, update(&stored)).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a sender states them: {text}"
    );
    assert!(
        text.contains(rule.named) && text.contains("$.content[0].data.items[0]"),
        "the refusal names the flag and its place: {text}"
    );
    *stored.pointer_mut(VALUE).expect("the value") = (rule.kept)();
    let (status, _h, text) = send(app, update(&stored)).await;
    assert!(status.is_success(), "{status}: {text}");
}
