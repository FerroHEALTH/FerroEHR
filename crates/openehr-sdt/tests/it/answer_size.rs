// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, reason = "test assertions/fixtures")]
//! The limit on what one answer in a Simplified Format takes, and what a body that is
//! read may not multiply.
//!
//! No specification sets one: our own design.

use std::fs;

use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::flatten::flatten_composition;
use openehr_sdt::flat::room::Room;
use openehr_sdt::flat::sim::flat::{FlatText, deprecated_suffix_keys};
use openehr_sdt::flat::sim::structured::{StructuredText, parse_structured};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Value, json};

use super::common::{opt_dirs, opt_files};

/// The Web Template of a small operational template whose root has the text `text`.
fn template(text: &str) -> WebTemplate {
    let path = opt_dirs()
        .iter()
        .flat_map(|dir| opt_files(dir))
        .find(|path| path.ends_with("section_cardinality.opt"))
        .expect("the corpus holds section_cardinality.opt");
    let xml = fs::read_to_string(path).expect("a readable template");
    let mut opt = openehr_its::opt14::from_xml(&xml).expect("a template that parses");
    for term in &mut opt.definition.term_definitions {
        if term.code == opt.definition.node_id {
            term.items.insert("text".to_owned(), text.to_owned());
        }
    }
    build_web_template(&opt).expect("the web template builds")
}

/// A COMPOSITION that holds `links` links and nothing else.
fn linked(links: usize) -> Value {
    let link = json!({
        "_type": "LINK",
        "meaning": {"_type": "DV_TEXT", "value": "m"},
        "type": {"_type": "DV_TEXT", "value": "t"},
        "target": {"_type": "DV_EHR_URI", "value": "ehr:/x"},
    });
    json!({"_type": "COMPOSITION", "links": vec![link; links]})
}

fn flat(composition: &Value, wt: &WebTemplate, limit: usize) -> Result<String, FlatError> {
    let room = Room::of(limit);
    let tree = flatten_composition(composition, wt, &room)?;
    room.json(&FlatText(&tree))
}

/// Each FLAT key of a link repeats the id of the node that holds it, and each counts, so
/// the limit refuses a text that is one byte longer. STRUCTURED states the id once.
#[test]
fn a_long_id_counts_in_each_key_that_repeats_it() {
    let (links, id) = (50, 2_000);
    let wt = template(&"t".repeat(id));
    let composition = linked(links);
    let whole = flat(&composition, &wt, usize::MAX).expect("no limit");
    assert!(whole.len() > links * 3 * id, "{} bytes", whole.len());
    let refused = flat(&composition, &wt, whole.len() - 1);
    assert!(matches!(refused, Err(FlatError::TooLarge { .. })));
    // The names in the tree are taken from the same room, which none of the links has.
    let taken = flat(&composition, &wt, whole.len() + 10 * id).expect("it fits");
    assert_eq!(taken, whole);

    let room = Room::of(10 * id);
    let tree = flatten_composition(&composition, &wt, &room).expect("the tree fits");
    room.json(&StructuredText(&tree))
        .expect("STRUCTURED states the long id once");
}

/// A STRUCTURED name stands once in the body and in the key of every datum below it, so
/// the keys that are named for the log are limited.
#[test]
fn the_keys_named_for_the_log_are_limited() {
    let body = |name: &str| {
        let leaves = (0..500).map(|i| (format!("leaf_{i}"), json!([{"|unit": "mg"}])));
        json!({ name: Value::Object(leaves.collect()) })
    };
    let named = |name: &str| {
        let tree = parse_structured(&body(name)).expect("a STRUCTURED document");
        let keys = deprecated_suffix_keys(&tree);
        (keys.len(), keys.iter().map(String::len).sum::<usize>())
    };
    assert_eq!(named("root").0, 500, "a usual body has each one named");
    let (keys, bytes) = named(&"n".repeat(2_000));
    assert!(keys > 0 && bytes <= 64 * 1024, "{keys} keys, {bytes} bytes");
}
