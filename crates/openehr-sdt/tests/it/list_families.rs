// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test assertions/diagnostics/fixtures"
)]
//! Every indexed `_` family of the Simplified Formats gives one list entry per
//! index, in FLAT and in STRUCTURED (ITS-REST `master05-rm_mapping.adoc`:
//! `/_link:i` is one `LINK`, `/_mapping:i` one `TERM_MAPPING`,
//! `/_other_reference_ranges:i` one `REFERENCE_RANGE`, and so on), #8024.

use std::collections::BTreeMap;

use openehr_rm::prelude::Composition;
use openehr_sdt::flat::convert::{rm_from_flat, rm_from_structured, rm_to_flat, rm_to_structured};
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Value, json};

/// The `ctx/time` default, unused where the document carries its own.
const NOW: &str = "2026-12-18T10:10:00Z";

/// One list attribute FLAT carries as an indexed `_` family.
struct Family {
    /// The RM attribute.
    attribute: &'static str,
    /// The object of a composition that holds it, when it has one.
    host: fn(&mut Value) -> Option<&mut Value>,
    /// The `i`th entry the test writes.
    entry: fn(usize, &Value) -> Value,
}

/// Every such list of a composition.
const FAMILIES: [Family; 12] = [
    Family {
        attribute: "links",
        host: |c| Some(c),
        entry: |i, _| link(i),
    },
    Family {
        attribute: "links",
        host: |c| in_content(c, is_entry),
        entry: |i, _| link(i),
    },
    Family {
        attribute: "links",
        host: |c| in_content(c, |v| is(v, "ELEMENT") && v.get("value").is_some()),
        entry: |i, _| link(i),
    },
    Family {
        attribute: "mappings",
        host: |c| element_value(c, &["DV_CODED_TEXT"]),
        entry: |i, _| mapping(i),
    },
    Family {
        attribute: "mappings",
        host: |c| element_value(c, &["DV_TEXT"]),
        entry: |i, _| mapping(i),
    },
    Family {
        attribute: "other_reference_ranges",
        host: |c| element_value(c, &["DV_QUANTITY", "DV_COUNT", "DV_PROPORTION"]),
        entry: reference_range,
    },
    Family {
        attribute: "participations",
        host: |c| c.get_mut("context").filter(|v| v.is_object()),
        entry: |i, _| participation(i),
    },
    Family {
        attribute: "other_participations",
        host: |c| in_content(c, is_entry),
        entry: |i, _| participation(i),
    },
    Family {
        attribute: "identifiers",
        host: provider,
        entry: |i, _| identifier(i),
    },
    Family {
        attribute: "originating_system_item_ids",
        host: feeder_audit,
        entry: |i, _| identifier(i),
    },
    Family {
        attribute: "feeder_system_item_ids",
        host: feeder_audit,
        entry: |i, _| identifier(i),
    },
    Family {
        attribute: "reason",
        host: |c| in_content(c, |v| is(v, "ISM_TRANSITION")),
        entry: |i, _| text(&format!("reason {i}")),
    },
];

fn is(v: &Value, class: &str) -> bool {
    v.get("_type").and_then(Value::as_str) == Some(class)
}

fn is_entry(v: &Value) -> bool {
    [
        "OBSERVATION",
        "EVALUATION",
        "INSTRUCTION",
        "ACTION",
        "ADMIN_ENTRY",
    ]
    .iter()
    .any(|class| is(v, class))
}

/// The first object under `v`, in document order, that `keep` takes.
pub(super) fn find(v: &mut Value, keep: fn(&Value) -> bool) -> Option<&mut Value> {
    if keep(v) {
        return Some(v);
    }
    match v {
        Value::Object(members) => members.values_mut().find_map(|m| find(m, keep)),
        Value::Array(items) => items.iter_mut().find_map(|m| find(m, keep)),
        _ => None,
    }
}

fn in_content(composition: &mut Value, keep: fn(&Value) -> bool) -> Option<&mut Value> {
    find(composition.get_mut("content")?, keep)
}

/// The first ELEMENT value of one of `classes` in the content.
fn element_value<'a>(composition: &'a mut Value, classes: &[&str]) -> Option<&'a mut Value> {
    fn walk<'a>(v: &'a mut Value, classes: &[&str]) -> Option<&'a mut Value> {
        let here = is(v, "ELEMENT")
            && v.get("value")
                .is_some_and(|d| classes.iter().any(|c| is(d, c)));
        if here {
            return v.get_mut("value");
        }
        match v {
            Value::Object(members) => members.values_mut().find_map(|m| walk(m, classes)),
            Value::Array(items) => items.iter_mut().find_map(|m| walk(m, classes)),
            _ => None,
        }
    }
    walk(composition.get_mut("content")?, classes)
}

/// The first entry's provider, made an identified party.
fn provider(composition: &mut Value) -> Option<&mut Value> {
    let entry = in_content(composition, is_entry)?;
    if entry
        .get("provider")
        .is_none_or(|p| !is(p, "PARTY_IDENTIFIED"))
    {
        entry["provider"] = json!({"_type": "PARTY_IDENTIFIED", "name": "Synthetic Nurse"});
    }
    entry.get_mut("provider")
}

/// The composition's feeder audit, made when it has none.
fn feeder_audit(composition: &mut Value) -> Option<&mut Value> {
    if composition.get("feeder_audit").is_none() {
        composition["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "synthetic"}
        });
    }
    composition.get_mut("feeder_audit")
}

fn text(value: &str) -> Value {
    json!({"_type": "DV_TEXT", "value": value})
}

pub(super) fn code(terminology: &str, code: &str) -> Value {
    json!({
        "_type": "CODE_PHRASE",
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology},
        "code_string": code
    })
}

pub(super) fn link(i: usize) -> Value {
    json!({
        "_type": "LINK",
        "meaning": text(&format!("meaning {i}")),
        "type": text("synthetic"),
        "target": {"_type": "DV_EHR_URI", "value": format!("ehr:tags/{i}")}
    })
}

fn mapping(i: usize) -> Value {
    json!({"_type": "TERM_MAPPING", "match": "=", "target": code("SNOMED-CT", &format!("10{i}"))})
}

fn identifier(i: usize) -> Value {
    json!({"_type": "DV_IDENTIFIER", "id": format!("SYN-{i}"), "issuer": "synthetic", "assigner": "synthetic", "type": "test"})
}

fn participation(i: usize) -> Value {
    json!({
        "_type": "PARTICIPATION",
        "function": text(&format!("function {i}")),
        "performer": {"_type": "PARTY_IDENTIFIED", "name": format!("Synthetic Nurse {i}")}
    })
}

/// A reference range over the class and the unit of `host`.
fn reference_range(i: usize, host: &Value) -> Value {
    let bound = |offset: usize| {
        let mut bound = json!({"_type": host["_type"]});
        for key in ["units", "denominator", "type"] {
            if let Some(member) = host.get(key) {
                bound[key] = member.clone();
            }
        }
        let magnitude = if is(host, "DV_PROPORTION") {
            "numerator"
        } else {
            "magnitude"
        };
        bound[magnitude] = if is(host, "DV_COUNT") {
            json!(i + offset)
        } else {
            json!(f64::from(
                u32::try_from(i + offset).expect("a small number")
            ))
        };
        bound
    };
    json!({
        "_type": "REFERENCE_RANGE",
        "meaning": text(&format!("range {i}")),
        "range": {
            "_type": "DV_INTERVAL", "lower": bound(1), "upper": bound(5),
            "lower_included": true, "upper_included": true,
            "lower_unbounded": false, "upper_unbounded": false
        }
    })
}

/// One corpus composition with its template, and what each format gives back
/// for it as it stands.
pub(super) struct Carrier {
    pub(super) file: String,
    pub(super) document: Value,
    pub(super) template: WebTemplate,
    read: [(&'static str, Value); 2],
}

/// The corpus compositions whose template builds a web template.
pub(super) fn corpus() -> Vec<Carrier> {
    let mut templates: BTreeMap<String, WebTemplate> = BTreeMap::new();
    for path in crate::typed_conformance_parity::opts() {
        let built = std::fs::read_to_string(&path)
            .ok()
            .and_then(|xml| openehr_its::opt14::from_xml(&xml).ok())
            .and_then(|opt| openehr_sdt::flat::webtemplate::builder::build_web_template(&opt).ok());
        if let Some(template) = built {
            templates
                .entry(template.template_id.clone())
                .or_insert(template);
        }
    }
    crate::typed_validation_parity::compositions()
        .into_iter()
        .filter_map(|(file, document)| {
            let composition = typed(&document)?;
            let id = composition
                .archetype_details
                .as_ref()?
                .template_id
                .as_ref()?;
            let template = templates.get(&id.value)?.clone();
            let canonical = openehr_its::json::to_canonical_value(&composition);
            let (document, _) = crate::common::held_by(&canonical, &template);
            let composition = typed(&document)?;
            Some(Carrier {
                file,
                document,
                read: round_trips(&composition, &template),
                template,
            })
        })
        .collect()
}

pub(super) fn typed(document: &Value) -> Option<Composition> {
    openehr_its::json::from_canonical_value(document).ok()
}

/// `document` through FLAT and through STRUCTURED, each named.
pub(super) fn round_trips(
    document: &Composition,
    template: &WebTemplate,
) -> [(&'static str, Value); 2] {
    let flat = rm_to_flat(document, template).expect("the FLAT form holds it all");
    let flat = rm_from_flat(&flat, template, NOW).expect("the FLAT form reads back");
    let structured =
        rm_to_structured(document, template).expect("the STRUCTURED form holds it all");
    let structured =
        rm_from_structured(&structured, template, NOW).expect("the STRUCTURED form reads back");
    [
        ("FLAT", openehr_its::json::to_canonical_value(&flat)),
        (
            "STRUCTURED",
            openehr_its::json::to_canonical_value(&structured),
        ),
    ]
}

/// Whether both formats give back `carrier`'s first entry and its host of
/// `family` as they stand, so what differs after an edit is the family alone.
fn carries(family: &Family, carrier: &Carrier) -> bool {
    let mut sent = carrier.document.clone();
    let entry = |v: &mut Value| in_content(v, is_entry).map(|e| e["archetype_node_id"].take());
    let first = entry(&mut sent.clone());
    let Some(host) = (family.host)(&mut sent) else {
        return false;
    };
    carrier.read.iter().all(|(_, read)| {
        entry(&mut read.clone()) == first
            && (family.host)(&mut read.clone()).as_deref() == Some(&*host)
    })
}

/// Writes the entries `order` names into the family's host of `document`, and
/// asserts that both formats give them back, in number, order and content.
fn assert_kept(family: &Family, order: &[usize], carrier: &Carrier) {
    let mut edited = carrier.document.clone();
    let host = (family.host)(&mut edited).expect("the host stands");
    let entries: Vec<Value> = order.iter().map(|i| (family.entry)(*i, host)).collect();
    host[family.attribute] = Value::Array(entries);
    let before = typed(&edited).expect("the edited composition is canonical");
    let mut sent = openehr_its::json::to_canonical_value(&before);
    let sent = (family.host)(&mut sent).expect("the host stands")[family.attribute].take();
    for (format, mut read) in round_trips(&before, &carrier.template) {
        let kept = (family.host)(&mut read).map(|host| host[family.attribute].take());
        assert_eq!(
            kept.as_ref(),
            Some(&sent),
            "{format}: {} of {}",
            family.attribute,
            carrier.file
        );
    }
}

/// One entry gives one, two give two in their order, and two equal ones the
/// client sent stay two.
#[test]
fn each_index_of_a_family_is_one_entry() {
    let corpus = corpus();
    for family in &FAMILIES {
        let one = corpus
            .iter()
            .find(|carrier| carries(family, carrier))
            .unwrap_or_else(|| panic!("no corpus composition carries {}", family.attribute));
        for order in [&[0][..], &[0, 1], &[0, 0], &[0, 1, 0]] {
            assert_kept(family, order, one);
        }
    }
}

/// The same over every corpus composition that carries the family.
#[test]
fn every_corpus_composition_keeps_the_entries_of_each_family() {
    let corpus = corpus();
    assert!(
        corpus.len() >= 60,
        "expected the corpus, got {}",
        corpus.len()
    );
    for family in &FAMILIES {
        for carrier in corpus.iter().filter(|carrier| carries(family, carrier)) {
            assert_kept(family, &[0, 1, 0], carrier);
        }
    }
}

/// Asserts that each family list of `before` has its length in `after`, at
/// every place both hold.
fn assert_lengths(before: &Value, after: &Value, path: &str) {
    match (before, after) {
        (Value::Object(before), Value::Object(after)) => {
            for (name, member) in after {
                let sent = before.get(name);
                if FAMILIES.iter().any(|family| family.attribute == name) && member.is_array() {
                    assert_eq!(
                        sent.and_then(Value::as_array).map_or(0, Vec::len),
                        member.as_array().map_or(0, Vec::len),
                        "{path}/{name}"
                    );
                }
                if let Some(sent) = sent {
                    assert_lengths(sent, member, &format!("{path}/{name}"));
                }
            }
        }
        (Value::Array(before), Value::Array(after)) if before.len() == after.len() => {
            for (i, (sent, member)) in before.iter().zip(after).enumerate() {
                assert_lengths(sent, member, &format!("{path}[{i}]"));
            }
        }
        _ => {}
    }
}

/// The corpus as it is stored gains no entry in any family list.
#[test]
fn a_round_trip_of_the_corpus_adds_no_entry() {
    for carrier in corpus() {
        for (format, read) in &carrier.read {
            assert_lengths(
                &carrier.document,
                read,
                &format!("{format} {}", carrier.file),
            );
        }
    }
}
