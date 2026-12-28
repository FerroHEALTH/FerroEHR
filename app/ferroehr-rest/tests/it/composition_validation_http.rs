// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the COMPOSITION semantic-validation response —
//! the `422` an RM class-invariant violation produces, driven through the
//! assembled router over a **real** `FerroEhrService` on a real `PostgreSQL`.
//!
//! Wire oracle: ITS-REST 1.1.0
//! `specifications/responses/422.yaml` ("content could be
//! converted to a COMPOSITION, but there are semantic validation errors"),
//! answered as RFC 9457 problem details whose `errors` member, the additional
//! detail a `Prefer: return=representation` request receives
//! (`Requests_and_responses.md` §HTTP status codes), lists the violations. The RM rule under test is `data_structures` §ELEMENT
//! `Inv_null_flavour_indicated`.

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common;
use crate::common::{etag_uid, ips_canonical_composition, ips_opt_xml, send};

const BASE: &str = "/ferroehr/rest/openehr/v1";

/// A fresh EHR with the IPS operational template uploaded.
async fn app_with_template() -> (testkit::TestDb, Router, String) {
    let (pg, app) = common::test_router().await;
    let (status, h, body) = send(&app, common::req("POST", format!("{BASE}/ehr")).build()).await;
    assert_eq!(status, StatusCode::CREATED, "ehr create: {body}");
    let ehr_id = etag_uid(&h);

    let (status, _h, body) = send(
        &app,
        common::req("POST", format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(ips_opt_xml())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    (pg, app, ehr_id)
}

/// Strip the `value` of the first ELEMENT that has one, leaving no
/// `null_flavour` behind — the shape RM `data_structures` §ELEMENT
/// `Inv_null_flavour_indicated` forbids.
fn strip_first_element_value(v: &mut Value) -> bool {
    match v {
        Value::Object(map) => {
            if map.get("_type").and_then(Value::as_str) == Some("ELEMENT")
                && map.get("null_flavour").is_none()
                && map.remove("value").is_some()
            {
                return true;
            }
            let keys: Vec<String> = map.keys().cloned().collect();
            keys.into_iter()
                .any(|k| map.get_mut(&k).is_some_and(strip_first_element_value))
        }
        Value::Array(items) => items.iter_mut().any(strip_first_element_value),
        _ => false,
    }
}

/// A COMPOSITION holding an ELEMENT with neither `value` nor `null_flavour`
/// violates RM `data_structures` §ELEMENT:
///
/// > `Inv_null_flavour_indicated`: `is_null() xor null_flavour = Void`
/// > (`RM/docs/UML/classes/org.openehr.rm.data_structures.element.adoc`)
///
/// The commit is a `422` (ITS-REST `responses/422.yaml`: converts,
/// but does not validate) whose problem details carry the violation in
/// `errors`, keyed by the offending RM path and naming the
/// invariant — so the client learns which node is wrong and why, instead of
/// the element being silently dropped.
#[tokio::test]
async fn composition_with_a_value_less_element_is_422_naming_the_invariant() {
    let (_pg, app, ehr_id) = app_with_template().await;

    let mut broken = ips_canonical_composition();
    assert!(
        strip_first_element_value(&mut broken),
        "the IPS composition carries a valued ELEMENT to empty"
    );

    let (status, _h, body) = send(
        &app,
        common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
            .prefer_representation()
            .json(broken.to_string())
            .build(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "an RM-invalid ELEMENT must not commit: {body}"
    );

    let error: Value = serde_json::from_str(&body).expect("the 422 carries problem details");
    assert!(
        error["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("#validation-failed")),
        "{body}"
    );
    let entries = error["errors"]
        .as_array()
        .expect("the problem lists its violations in errors");
    let named = entries
        .iter()
        .find(|e| {
            e["detail"]
                .as_str()
                .is_some_and(|d| d.contains("Inv_null_flavour_indicated"))
        })
        .unwrap_or_else(|| panic!("no entry names the invariant: {entries:?}"));
    assert!(
        named["path"].is_string(),
        "each errors entry is `{{path, detail}}`, got {named:?}"
    );
}

/// An operational template whose `ITEM_TREE.items` holds one object
/// constraint of RM type `slot` at `at0004` (AM ADL 1.4 `C_OBJECT`
/// `rm_type_name`), the shape of the CNF item type narrowing case.
pub(crate) fn item_narrowing_opt(template_id: &str, uid: &str, slot: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<template xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns="http://schemas.openehr.org/v1">
  <language><terminology_id><value>ISO_639-1</value></terminology_id><code_string>en</code_string></language>
  <description><original_author id="Original Author">CNF corpus</original_author><lifecycle_state>Initial</lifecycle_state><details><language><terminology_id><value>ISO_639-1</value></terminology_id><code_string>en</code_string></language><purpose>CNF content constraint template</purpose></details></description>
  <uid><value>{uid}</value></uid>
  <template_id><value>{template_id}</value></template_id>
  <concept>CNF content constraint</concept>
  <definition>
    <rm_type_name>COMPOSITION</rm_type_name>
    <occurrences><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></occurrences>
    <node_id>at0000</node_id>
    <attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>category</rm_attribute_name><existence><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></existence><children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>DV_CODED_TEXT</rm_type_name><occurrences><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></occurrences><node_id /><attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>defining_code</rm_attribute_name><existence><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></existence><children xsi:type="C_CODE_PHRASE"><rm_type_name>CODE_PHRASE</rm_type_name><occurrences><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></occurrences><node_id /><terminology_id><value>openehr</value></terminology_id><code_list>433</code_list></children></attributes></children></attributes>
    
    <attributes xsi:type="C_MULTIPLE_ATTRIBUTE"><rm_attribute_name>content</rm_attribute_name><existence><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>0</lower><upper>1</upper></existence><children xsi:type="C_ARCHETYPE_ROOT"><rm_type_name>EVALUATION</rm_type_name><occurrences><lower_included>true</lower_included><lower_unbounded>false</lower_unbounded><upper_unbounded>true</upper_unbounded><lower>0</lower></occurrences><node_id>at0000</node_id><attributes xsi:type="C_SINGLE_ATTRIBUTE"><rm_attribute_name>data</rm_attribute_name><existence><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></existence><children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>ITEM_TREE</rm_type_name><occurrences><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper></occurrences><node_id>at0003</node_id><attributes xsi:type="C_MULTIPLE_ATTRIBUTE"><rm_attribute_name>items</rm_attribute_name><existence><lower_included>true</lower_included><upper_included>true</upper_included><lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded><lower>0</lower><upper>1</upper></existence><children xsi:type="C_COMPLEX_OBJECT"><rm_type_name>{slot}</rm_type_name><occurrences><lower_included>true</lower_included><lower_unbounded>false</lower_unbounded><upper_unbounded>true</upper_unbounded><lower>0</lower></occurrences><node_id>at0004</node_id></children><cardinality><is_ordered>false</is_ordered><is_unique>false</is_unique><interval><lower_included>true</lower_included><lower_unbounded>false</lower_unbounded><upper_unbounded>true</upper_unbounded><lower>0</lower></interval></cardinality></attributes></children></attributes><archetype_id><value>openEHR-EHR-EVALUATION.minimal.v1</value></archetype_id><term_definitions code="at0000"><items id="description">unknown</items><items id="text">Minimal</items></term_definitions><term_definitions code="at0003"><items id="description">@ internal @</items><items id="text">structure</items></term_definitions><term_definitions code="at0004"><items id="description">@ internal @</items><items id="text">item</items></term_definitions></children><cardinality><is_ordered>false</is_ordered><is_unique>false</is_unique><interval><lower_included>true</lower_included><lower_unbounded>false</lower_unbounded><upper_unbounded>true</upper_unbounded><lower>0</lower></interval></cardinality></attributes>
    <archetype_id><value>openEHR-EHR-COMPOSITION.minimal.v1</value></archetype_id>
    <template_id><value>{template_id}</value></template_id>
    <term_definitions code="at0000"><items id="description">unknown</items><items id="text">Minimal</items></term_definitions>
  </definition>
</template>
"#
    )
}

/// A COMPOSITION of `template_id` whose `ITEM_TREE` holds `item`.
pub(crate) fn item_narrowing_composition(template_id: &str, item: &Value) -> Value {
    serde_json::json!({
        "_type": "COMPOSITION",
        "name": { "_type": "DV_TEXT", "value": "Minimal" },
        "archetype_node_id": "openEHR-EHR-COMPOSITION.minimal.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-COMPOSITION.minimal.v1" },
            "template_id": { "_type": "TEMPLATE_ID", "value": template_id },
            "rm_version": "1.1.0"
        },
        "language": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" }, "code_string": "en" },
        "territory": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" }, "code_string": "NL" },
        "category": { "_type": "DV_CODED_TEXT", "value": "persistent",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" }, "code_string": "433" } },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "Composer" },
        "content": [{
            "_type": "EVALUATION",
            "name": { "_type": "DV_TEXT", "value": "Minimal" },
            "archetype_node_id": "openEHR-EHR-EVALUATION.minimal.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EVALUATION.minimal.v1" },
                "rm_version": "1.1.0"
            },
            "language": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" }, "code_string": "en" },
            "encoding": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_character-sets" }, "code_string": "UTF-8" },
            "subject": { "_type": "PARTY_SELF" },
            "data": {
                "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "archetype_node_id": "at0003",
                "items": [item]
            }
        }]
    })
}

/// An item whose RM type conforms to none of the object constraints of its
/// attribute is a template validation failure, `422`, in both directions:
/// AM ADL 1.4 `aom14.c_object.adoc` `rm_type_name`, "Reference model type
/// that this node corresponds to", and `responses/422.yaml`, "the underlying
/// template ... is not validating the supplied resource".
#[tokio::test]
async fn an_item_of_a_type_the_template_does_not_allow_is_422() {
    let element = serde_json::json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "item" },
        "archetype_node_id": "at0004",
        "value": { "_type": "DV_TEXT", "value": "x" }
    });
    let cluster = serde_json::json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "item" },
        "archetype_node_id": "at0004",
        "items": [{
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "inner" },
            "archetype_node_id": "at0005",
            "value": { "_type": "DV_TEXT", "value": "x" }
        }]
    });
    let (_pg, app) = common::test_router().await;
    let (status, h, body) = send(&app, common::req("POST", format!("{BASE}/ehr")).build()).await;
    assert_eq!(status, StatusCode::CREATED, "ehr create: {body}");
    let ehr_id = etag_uid(&h);
    let cases = [
        (
            "cnf.tpl.item_narrowing_cluster",
            "5c2f1a6e-3b8d-4f0a-9e71-0d5b7c2a4e10",
            "CLUSTER",
            &element,
            &cluster,
        ),
        (
            "cnf.tpl.item_narrowing_element",
            "8e4d2b7f-6c1a-4d3e-b9f0-2a7c5e1d3f20",
            "ELEMENT",
            &cluster,
            &element,
        ),
    ];
    for (template_id, uid, slot, refused, admitted) in cases {
        let (status, _h, body) = send(
            &app,
            common::req("POST", format!("{BASE}/definition/template/adl1.4"))
                .header(header::CONTENT_TYPE, "application/xml")
                .body(item_narrowing_opt(template_id, uid, slot))
                .build(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "OPT upload {template_id}: {body}"
        );
        for (item, expected) in [
            (admitted, StatusCode::CREATED),
            (refused, StatusCode::UNPROCESSABLE_ENTITY),
        ] {
            let composition = item_narrowing_composition(template_id, item);
            let (status, _h, body) = send(
                &app,
                common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
                    .json(composition.to_string())
                    .build(),
            )
            .await;
            assert_eq!(
                status, expected,
                "{slot} slot, {} committed: {body}",
                item["_type"]
            );
        }
    }
}

/// Empty the `events` of the first HISTORY in `v`.
fn empty_first_history_events(v: &mut Value) -> bool {
    match v {
        Value::Object(map) => {
            if map.get("_type").and_then(Value::as_str) == Some("HISTORY")
                && map.contains_key("events")
            {
                map.insert("events".to_owned(), Value::Array(Vec::new()));
                return true;
            }
            map.values_mut().any(empty_first_history_events)
        }
        Value::Array(items) => items.iter_mut().any(empty_first_history_events),
        _ => false,
    }
}

/// Put a `summary` beside the empty `events` of the first HISTORY in `v`.
fn summarise_first_empty_history(v: &mut Value) -> bool {
    match v {
        Value::Object(map) => {
            if map.get("events") == Some(&json!([])) {
                map.insert(
                    "summary".to_owned(),
                    json!({ "_type": "ITEM_TREE", "archetype_node_id": "at0077",
                        "name": { "_type": "DV_TEXT", "value": "Summary" } }),
                );
                return true;
            }
            map.values_mut().any(summarise_first_empty_history)
        }
        Value::Array(items) => items.iter_mut().any(summarise_first_empty_history),
        _ => false,
    }
}

/// RM `data_structures` `history.adoc`, `Events_valid`: a HISTORY has an event or
/// a `summary`. One with `events: []` and no `summary` breaks it, so the commit
/// is `422` and the EHR holds no composition.
#[tokio::test]
async fn a_history_with_neither_an_event_nor_a_summary_is_422() {
    let (_pg, app, ehr_id) = app_with_template().await;
    let mut broken = ips_canonical_composition();
    assert!(
        empty_first_history_events(&mut broken),
        "the IPS composition carries a HISTORY"
    );
    let (status, _h, body) = send(
        &app,
        common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
            .prefer_representation()
            .json(broken.to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("Events_valid"), "names the rule: {body}");

    let query = json!({
        "q": format!(
            "SELECT c/uid/value FROM EHR e[ehr_id/value='{ehr_id}'] CONTAINS COMPOSITION c"
        )
    });
    let (status, _h, body) = send(
        &app,
        common::req("POST", format!("{BASE}/query/aql"))
            .json(query.to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result: Value = serde_json::from_str(&body).expect("a result set");
    assert_eq!(result["rows"], json!([]), "nothing committed: {body}");
}

/// The same HISTORY with a `summary` satisfies `Events_valid`, so the refusal
/// of the commit, if any, is no longer that rule's.
#[test]
fn a_summary_makes_a_history_without_an_event_valid() {
    let mut composition = ips_canonical_composition();
    assert!(empty_first_history_events(&mut composition));
    let broken = |composition: &Value| {
        openehr_sdt::rm_instance::validate_rm_and_terminology(composition, "COMPOSITION")
            .iter()
            .any(|found| found.message.contains("Events_valid"))
    };
    assert!(broken(&composition));
    assert!(summarise_first_empty_history(&mut composition));
    assert!(!broken(&composition));
}

/// A SECTION named `name`, holding `items`.
fn section(name: &str, items: Option<Value>) -> Value {
    let mut section = json!({
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1",
    });
    if let Some(items) = items {
        section["items"] = json!([items]);
    }
    section
}

/// The IPS composition with `content` its one content item.
fn with_content(content: Value) -> Value {
    let mut composition = ips_canonical_composition();
    composition["content"] = Value::Array(vec![content]);
    composition
}

/// Commits `body` as `content_type`; the status and the body of the answer.
async fn commit(
    app: &Router,
    ehr_id: &str,
    content_type: &str,
    body: String,
) -> (StatusCode, String) {
    let (status, _h, answer) = send(
        app,
        common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
            .header(header::CONTENT_TYPE, content_type)
            .body(body)
            .build(),
    )
    .await;
    (status, answer)
}

/// The readers' one nesting limit, in RM objects.
fn limit() -> usize {
    usize::try_from(openehr_base::nesting::MAX_RM_NESTING).unwrap()
}

/// A COMPOSITION nested deeper than the RM readers' one limit
/// (`openehr_base::nesting::MAX_RM_NESTING`) cannot be read, so its commit in
/// canonical JSON is a `400` naming the limit (ITS-REST overview
/// `Requests_and_responses.md` §HTTP status codes: content that "could not be
/// parsed"), never a `422`.
#[tokio::test]
async fn a_json_composition_nested_past_the_limit_is_400_naming_it() {
    let (_pg, app, ehr_id) = app_with_template().await;
    let mut deepest = section("deepest", None);
    for _ in 0..limit() {
        deepest = section("level", Some(deepest));
    }
    let (status, body) = commit(
        &app,
        &ehr_id,
        "application/json",
        with_content(deepest).to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.contains("RM object nesting exceeds the 48-level limit"),
        "{body}"
    );
}

/// The same limit holds a canonical-XML commit to a `400` naming it. The
/// document is built from the server's own XML of a three-level SECTION chain,
/// its middle SECTION repeated past the limit.
#[tokio::test]
async fn an_xml_composition_nested_past_the_limit_is_400_naming_it() {
    let (_pg, app, ehr_id) = app_with_template().await;
    let chain = with_content(section(
        "level",
        Some(section("level", Some(section("deepest", None)))),
    ));
    let typed: openehr_rm::prelude::Composition =
        openehr_its::json::from_canonical_value(&chain).unwrap();
    let xml = openehr_its::xml::runtime::to_xml(
        &typed,
        "composition",
        openehr_its::xml::runtime::Namespace::V2,
    )
    .unwrap();
    let content = xml.find("<content").unwrap();
    let middle = content + xml[content..].find("<items").unwrap();
    let last = middle + 1 + xml[middle + 1..].find("<items").unwrap();
    let closed = last + xml[last..].find("</items>").unwrap() + "</items>".len();
    let deep = format!(
        "{}{}{}{}{}",
        &xml[..middle],
        xml[middle..last].repeat(limit()),
        &xml[last..closed],
        "</items>".repeat(limit() - 1),
        &xml[closed..],
    );
    let (status, body) = commit(&app, &ehr_id, "application/xml", deep).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body.contains("RM object nesting exceeds the 48-level limit"),
        "{body}"
    );
}
