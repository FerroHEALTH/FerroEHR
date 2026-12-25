// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test assertions/diagnostics/fixtures"
)]
//! A FLAT and a STRUCTURED read name every stored node exactly once (#8042).
//!
//! Each node both formats address gets a uid of its own, which either format
//! writes as the node's `_uid` (ITS-REST `master05-rm_mapping.adoc`
//! §LOCATABLE), so counting the uids of the document counts the nodes.

use std::collections::BTreeMap;

use openehr_rm::prelude::Composition;
use openehr_sdt::flat::convert::{rm_to_flat, rm_to_structured};
use serde_json::{Value, json};

use crate::list_families::{Carrier, code, corpus, find, link, round_trips, typed};

/// The classes a FLAT identifier addresses; the structures between them are
/// no level of it (`master04-basic_concepts.adoc` §Level Removal).
const ADDRESSED: [&str; 8] = [
    "SECTION",
    "OBSERVATION",
    "EVALUATION",
    "INSTRUCTION",
    "ACTION",
    "ADMIN_ENTRY",
    "CLUSTER",
    "ELEMENT",
];

/// Each marked node: its uid and its path.
type Marks = Vec<(String, String)>;

/// Gives every addressed node under `v` a uid, and lists the uids with the
/// path of each node, a node before the ones it holds.
fn mark(v: &mut Value, path: &str, marks: &mut Marks) {
    match v {
        Value::Object(members) => {
            let class = members.get("_type").and_then(Value::as_str).unwrap_or("");
            let mut here = path.to_owned();
            if let Some(id) = members.get("archetype_node_id").and_then(Value::as_str) {
                let name = members["name"]["value"].as_str().unwrap_or("");
                here = format!("{path}/{class}[{id},'{name}']");
                if ADDRESSED.contains(&class) || COLLAPSIBLE.contains(&class) {
                    let uid = format!("00000000-0000-4000-8000-{:012x}", marks.len());
                    marks.push((uid.clone(), here.clone()));
                    members.insert(
                        "uid".to_owned(),
                        json!({"_type": "HIER_OBJECT_ID", "value": uid}),
                    );
                }
            }
            for member in members.values_mut() {
                mark(member, &here, marks);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| mark(item, path, marks)),
        _ => {}
    }
}

/// Counts each `_uid` of a STRUCTURED document.
fn uids<'a>(v: &'a Value, under_uid: bool, count: &mut BTreeMap<&'a str, usize>) {
    match v {
        Value::Object(members) => {
            for (name, member) in members {
                uids(member, name == "_uid" || under_uid, count);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| uids(item, under_uid, count)),
        Value::String(uid) if under_uid => *count.entry(uid).or_default() += 1,
        _ => {}
    }
}

/// The classes a level of their own when the template keeps them one, and no
/// level when it does not (`master04-basic_concepts.adoc` §Level Removal), so
/// either format may leave one out and names none twice.
const COLLAPSIBLE: [&str; 3] = ["POINT_EVENT", "INTERVAL_EVENT", "ACTIVITY"];

/// The nodes `count` does not name exactly once, each with how often; a node
/// inside one that is left out is not listed again.
fn wrong(marks: &[(String, String)], count: &BTreeMap<&str, usize>) -> Vec<String> {
    let mut out = Vec::new();
    let mut absent: Vec<&str> = Vec::new();
    for (uid, path) in marks {
        let times = count.get(uid.as_str()).copied().unwrap_or(0);
        let class = path.rsplit('/').next().unwrap_or_default();
        let collapsed = times == 0 && COLLAPSIBLE.iter().any(|c| class.starts_with(c));
        if times == 1
            || collapsed
            || absent
                .iter()
                .any(|a| path.starts_with(a) && path.len() > a.len())
        {
            continue;
        }
        if times == 0 {
            absent.push(path);
        }
        out.push(format!("{times} times: {path}"));
    }
    out
}

/// Two fixtures hold content no identifier names: a tree with an empty node id,
/// and entries whose template nodes constrain nothing below them.
const UNADDRESSABLE: [&str; 2] = [
    "minimal_event.item_node_id_empty.json",
    "clinical_content_validation__full.json",
];

/// Every other corpus composition with content, its nodes marked.
fn marked() -> Vec<(Carrier, Composition, Marks)> {
    let mut out = Vec::new();
    for carrier in corpus() {
        if UNADDRESSABLE
            .iter()
            .any(|file| carrier.file.ends_with(file))
        {
            continue;
        }
        let mut document = carrier.document.clone();
        let Some(content) = document.get_mut("content") else {
            continue;
        };
        let mut marks = Vec::new();
        mark(content, "", &mut marks);
        let composition = typed(&document).expect("the marked composition is canonical");
        out.push((carrier, composition, marks));
    }
    assert!(out.len() >= 55, "expected the corpus, got {}", out.len());
    out
}

/// Both reads name each stored node once: none twice, and none left out.
#[test]
fn every_stored_node_is_named_once() {
    let mut found = Vec::new();
    for (carrier, composition, marks) in marked() {
        let flat = rm_to_flat(&composition, &carrier.template)
            .expect("the template has a path for every node");
        let mut count = BTreeMap::new();
        for (key, value) in &flat {
            if key.ends_with("/_uid") {
                *count
                    .entry(value.as_str().expect("a uid is text"))
                    .or_default() += 1;
            }
        }
        for node in wrong(&marks, &count) {
            found.push(format!("FLAT {} {node}", carrier.file));
        }
        let structured = rm_to_structured(&composition, &carrier.template)
            .expect("the template has a path for every node");
        let mut count = BTreeMap::new();
        uids(&structured, false, &mut count);
        for node in wrong(&marks, &count) {
            found.push(format!("STRUCTURED {} {node}", carrier.file));
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

/// Lists the uid of each ELEMENT under `v` with the number of its links.
fn elements(v: &Value, out: &mut Vec<(String, usize)>) {
    match v {
        Value::Object(members) => {
            if members.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
                out.push((
                    v["uid"]["value"].as_str().unwrap_or("").to_owned(),
                    v["links"].as_array().map_or(0, Vec::len),
                ));
            }
            members.values().for_each(|member| elements(member, out));
        }
        Value::Array(items) => items.iter().for_each(|item| elements(item, out)),
        _ => {}
    }
}

/// An ELEMENT keeps its uid and its one link on a round trip, whatever its
/// value: one type, several, or an interval whose bounds are nodes.
#[test]
fn every_element_keeps_its_own_attributes() {
    for (carrier, composition, _) in marked() {
        let mut document = openehr_its::json::to_canonical_value(&composition);
        link_elements(&mut document);
        let linked = typed(&document).expect("the linked composition is canonical");
        let template = &carrier.template;
        let mut sent = Vec::new();
        elements(&document["content"], &mut sent);
        sent.sort();
        for (format, read) in round_trips(&linked, template) {
            let mut kept = Vec::new();
            elements(&read["content"], &mut kept);
            kept.sort();
            assert_eq!(kept, sent, "{format} {}", carrier.file);
        }
    }
}

/// Gives every ELEMENT under `v` one link.
fn link_elements(v: &mut Value) {
    match v {
        Value::Object(members) => {
            members.values_mut().for_each(link_elements);
            if members.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
                members.insert("links".to_owned(), json!([link(0)]));
            }
        }
        Value::Array(items) => items.iter_mut().for_each(link_elements),
        _ => {}
    }
}

/// An ELEMENT without a value keeps its null flavour, also where its value
/// would be an interval whose bounds are nodes.
#[test]
fn a_null_flavoured_interval_element_is_carried() {
    let carrier = corpus()
        .into_iter()
        .find(|carrier| carrier.file.ends_with("ccta-report.example.json"))
        .expect("the corpus holds the composition");
    let mut document = carrier.document.clone();
    let element = find(&mut document, |v| {
        v["name"]["value"] == "RR-interval" && v["_type"] == "ELEMENT"
    })
    .expect("the composition holds the interval");
    let members = element.as_object_mut().expect("an object");
    members.remove("value");
    members.insert(
        "null_flavour".to_owned(),
        json!({"_type": "DV_CODED_TEXT", "value": "unknown", "defining_code": code("openehr", "253")}),
    );
    let sent = element.clone();
    let composition = typed(&document).expect("the composition is canonical");
    for (format, mut read) in round_trips(&composition, &carrier.template) {
        let kept = find(&mut read, |v| {
            v["name"]["value"] == "RR-interval" && v["_type"] == "ELEMENT"
        });
        assert_eq!(kept.as_deref(), Some(&sent), "{format}");
    }
}
