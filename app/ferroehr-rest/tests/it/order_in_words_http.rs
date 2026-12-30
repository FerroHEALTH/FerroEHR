// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An order that has only its narrative is stored, and one whose description
//! holds something but not what the template makes mandatory is refused, at
//! every door of a commit (#8687).
//!
//! `INSTRUCTION.activities` and `ITEM_TREE.items` may be absent in the template
//! (existence `0..1`), and occurrences are asked of a container that is there
//! (ADL 1.4 `master05-cadl.adoc` §Existence; AOM 1.4
//! `master04-constraint_model_package.adoc` §existence).

use std::path::Path;

use axum::Router;
use http::{StatusCode, header};
use openehr_its::xml::runtime::{Namespace, to_xml};
use openehr_rm::prelude::Composition;
use openehr_sdt::flat::convert::{composition_to_flat, composition_to_structured};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Value, json};

use crate::common::{self, BASE, req, send};

const FLAT: &str = "application/openehr.wt.flat+json";
const STRUCTURED: &str = "application/openehr.wt.structured+json";

/// An order template: its file under `corpus/`, and the node its description
/// must hold.
struct Order {
    file: &'static str,
    mandatory: &'static str,
}

/// A referral with `ACTIVITY[at0001]` `1..*` and "Service requested",
/// `ELEMENT[at0121]` `1..1`.
const REFERRAL: Order = Order {
    file: "templates/openehr-sdk-go/testkit/corpus/templates/Referral Request.v1.opt",
    mandatory: "at0121",
};

/// A prescription whose medicine is `ELEMENT[at0001]` `1..1`.
const PRESCRIPTION: Order = Order {
    file: "fixtures/service/knowledge/operational_templates/prescription.opt",
    mandatory: "at0001",
};

impl Order {
    fn template(&self) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus")
            .join(self.file);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }
}

/// Calls `change` with each object of class `rm_type` under `value`.
fn each(value: &mut Value, rm_type: &str, change: &dyn Fn(&mut Value)) {
    if value["_type"] == rm_type {
        change(value);
    }
    match value {
        Value::Array(members) => members.iter_mut().for_each(|m| each(m, rm_type, change)),
        Value::Object(members) => members.values_mut().for_each(|m| each(m, rm_type, change)),
        _ => {}
    }
}

/// `order` with only the narrative of each instruction.
fn in_words(order: &Value) -> Value {
    let mut order = order.clone();
    each(&mut order, "INSTRUCTION", &|instruction| {
        let own = instruction.as_object_mut().expect("an INSTRUCTION");
        own.remove("activities")
            .expect("the example has activities");
        assert!(own.contains_key("narrative"), "the example has a narrative");
    });
    order
}

/// `order` with `change` made to the items of each activity's description.
fn with_items(order: &Value, change: &dyn Fn(&mut Value)) -> Value {
    let mut order = order.clone();
    each(&mut order, "ACTIVITY", &|activity| {
        change(&mut activity["description"]);
    });
    order
}

/// `order` without the node `id` of each activity, whose description keeps its
/// other items.
fn without(order: &Value, id: &str) -> Value {
    with_items(order, &|description| {
        let items = description["items"].as_array_mut().expect("items");
        let before = items.len();
        items.retain(|item| item["archetype_node_id"] != id);
        assert!(items.len() < before, "the example holds {id}");
        assert!(!items.is_empty(), "the example holds more than {id}");
    })
}

/// The bodies of `order` a client can send, each with its form and its route
/// below the EHR.
fn bodies(order: &Value, wt: &WebTemplate) -> Vec<(&'static str, &'static str, String)> {
    let typed: Composition = openehr_its::json::from_canonical_value(order).expect("a COMPOSITION");
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
    };
    let audit = json!({ "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Clinician" } });
    let contribution = json!({ "audit": audit, "versions": [{
        "lifecycle_state": coded("532", "complete"),
        "commit_audit": audit,
        "data": order }] });
    vec![
        ("composition", "application/json", order.to_string()),
        (
            "composition",
            "application/xml",
            to_xml(&typed, "composition", Namespace::V2).expect("canonical XML"),
        ),
        (
            "composition",
            FLAT,
            json!(composition_to_flat(order, wt).expect("it flattens")).to_string(),
        ),
        (
            "composition",
            STRUCTURED,
            json!(composition_to_structured(order, wt).expect("it structures")).to_string(),
        ),
        ("contribution", "application/json", contribution.to_string()),
    ]
}

/// Commits the example of `order` whole, in words alone, without its mandatory
/// node, and with an empty description, through every door.
async fn assert_every_door(order: &Order) {
    let xml = order.template();
    let opt = openehr_its::opt14::from_xml(&xml).expect("the template parses");
    let wt = build_web_template(&opt).expect("the Web Template builds");
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = common::create_ehr(&app).await;
    let upload = req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(xml)
        .build();
    let (status, _h, text) = send(&app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");

    let mut whole = example_composition(&wt, DetailLevel::Complete).expect("the example builds");
    // The example names the referral's annotations with a plain text, which the
    // template refuses; the whole `other_context` is optional.
    let context = whole["context"].as_object_mut().expect("a context");
    context.remove("other_context");
    let absent = |description: &mut Value| {
        let own = description.as_object_mut().expect("a description");
        own.remove("items").expect("the example has items");
    };
    let rows = [
        ("whole", whole.clone(), StatusCode::CREATED),
        ("in words alone", in_words(&whole), StatusCode::CREATED),
        (
            "without the mandatory node",
            without(&whole, order.mandatory),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "with no items in its description",
            with_items(&whole, &absent),
            StatusCode::CREATED,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, body, expected) in rows {
        for (route, form, body) in bodies(&body, &wt) {
            let (status, text) = commit(&app, &ehr, route, form, &wt, body).await;
            let named = status != StatusCode::UNPROCESSABLE_ENTITY
                || (text.contains(&format!("/items[{}", order.mandatory))
                    && text.contains("mandatory node is missing (occurrences 1..)"));
            if status != expected || !named {
                wrong.push(format!(
                    "{what}, {route} as {form}: expected {expected}, answered {status}: {text}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The status and body of sending `body` as `form` to `route` of the EHR.
async fn commit(
    app: &Router,
    ehr: &str,
    route: &str,
    form: &str,
    wt: &WebTemplate,
    body: String,
) -> (StatusCode, String) {
    let request = req("POST", format!("{BASE}/ehr/{ehr}/{route}"))
        .prefer_representation()
        .header(header::CONTENT_TYPE, form)
        .header(
            header::HeaderName::from_static("openehr-template-id"),
            &wt.template_id,
        )
        .body(body)
        .build();
    let (status, _h, text) = send(app, request).await;
    (status, text)
}

#[tokio::test]
async fn a_referral_in_words_alone_is_stored() {
    assert_every_door(&REFERRAL).await;
}

#[tokio::test]
async fn a_prescription_that_names_no_medicine_is_refused_beside_another_item() {
    assert_every_door(&PRESCRIPTION).await;
}
