// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, reason = "test assertions/fixtures")]
//! The limit on the texts one build copies: what a template states once for all instances
//! of a node, and what `ctx/` states once for all entries.
//!
//! No specification sets one: our own design.

use std::fmt::Write;

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_sdt::flat::convert::{
    submitted_composition_from_flat, submitted_composition_from_tree, submitted_rm_from_tree,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::room::{MAX_REPEATED_BYTES, MAX_TEMPLATE_BYTES, Room};
use openehr_sdt::flat::sim::flat::parse_flat;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use serde_json::{Map, Value, json};

const NOW: &str = "2026-11-18T10:00:00Z";

/// How long each repeated text is.
const LONG: usize = 100_000;

/// A name of [`LONG`] whose id in a key is short: no character of it stands in an id.
fn long_name() -> String {
    "!".repeat(LONG)
}

/// How many copies of a text of [`LONG`] go over the limit.
const TOO_MANY: usize = MAX_REPEATED_BYTES.div_ceil(LONG) + 1;

/// The Web Template of a COMPOSITION with `content`, whose nodes have the texts `terms`.
fn web_template(content: &str, terms: &[(&str, &str)]) -> WebTemplate {
    let mut defined = String::new();
    for (code, text) in [("id1", "Root")].iter().chain(terms) {
        writeln!(
            defined,
            "[\"{code}\"] = <text = <\"{text}\"> description = <\"{code}\">>"
        )
        .expect("a String write");
    }
    let source = format!(
        "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    \
         openEHR-EHR-COMPOSITION.texts.v1.0.0\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    lifecycle_state = <\"published\">\n\n\
         definition\n    COMPOSITION[id1] matches {{ content matches {{ {content} }} }}\n\n\
         terminology\n    term_definitions = <\n [\"en\"] = <\n {defined} >\n >\n"
    );
    let artefact = parse_artefact(&source, Dialect::Adl2).expect("the archetype parses");
    let opt = create_opt(&artefact, &ArchetypeRepository::default())
        .expect("the operational template builds");
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds")
}

/// A repeating EVALUATION with one count.
const ENTRY: &str = "EVALUATION[id2] occurrences matches {0..*} matches { data matches { \
                     ITEM_TREE[id3] matches { items matches { ELEMENT[id4] matches { value \
                     matches { DV_COUNT[id5] } } } } } }";

/// The key of the count of an [`ENTRY`] below `node`, the index of a repeating node as `{}`.
fn key_of_the_count(node: &WebTemplateNode) -> Option<String> {
    let own = if node.is_repeating() {
        format!("{}:{{}}", node.id)
    } else {
        node.id.clone()
    };
    if node.rm_type == "DV_COUNT" {
        return Some(own);
    }
    let below = node.children.iter().find_map(key_of_the_count)?;
    Some(format!("{own}/{below}"))
}

/// A FLAT document of `count` instances of the one [`ENTRY`] of `wt`, with the context `ctx`.
fn document(wt: &WebTemplate, count: usize, ctx: &[(&str, Value)]) -> Map<String, Value> {
    let key = key_of_the_count(&wt.tree).expect("the template has a count");
    let mut flat: Map<String, Value> = (0..count)
        .map(|index| (key.replace("{}", &index.to_string()), json!(1)))
        .collect();
    for (name, value) in [
        ("ctx/language", json!("en")),
        ("ctx/territory", json!("NL")),
        ("ctx/composer_name", json!("A Tester")),
    ]
    .iter()
    .chain(ctx)
    {
        flat.insert((*name).to_owned(), value.clone());
    }
    flat
}

/// Whether `result` is refused for the texts it repeats.
fn repeats_too_much<T>(result: &Result<T, FlatError>) -> bool {
    matches!(result, Err(FlatError::TooLarge { limit }) if *limit == MAX_REPEATED_BYTES)
}

/// The name of a node stands in each of its instances, however short its id in the key is.
#[test]
fn the_name_of_a_node_counts_in_each_of_its_instances() {
    let wt = web_template(ENTRY, &[("id2", &long_name())]);
    let few = submitted_composition_from_flat(&document(&wt, 2, &[]), &wt, NOW);
    let built = few.expect("two instances build");
    assert_eq!(built["content"].as_array().map(Vec::len), Some(2));
    let many = submitted_composition_from_flat(&document(&wt, TOO_MANY, &[]), &wt, NOW);
    assert!(repeats_too_much(&many));
}

/// What `ctx/` states for every entry is copied into each entry.
#[test]
fn a_text_of_the_context_counts_in_each_entry() {
    let wt = web_template(ENTRY, &[]);
    let ctx = [("ctx/provider_name", json!("n".repeat(LONG)))];
    let tree = |count| parse_flat(&document(&wt, count, &ctx)).expect("the document parses");
    submitted_rm_from_tree(&tree(2), &wt, NOW).expect("two instances build");
    let many = submitted_rm_from_tree(&tree(TOO_MANY), &wt, NOW);
    assert!(repeats_too_much(&many));
}

/// The documents of one CONTRIBUTION share one room.
#[test]
fn documents_that_share_a_room_are_limited_together() {
    let wt = web_template(ENTRY, &[("id2", &long_name())]);
    let tree = parse_flat(&document(&wt, 2, &[])).expect("the document parses");
    let names = Room::of(3 * LONG);
    let first = submitted_composition_from_tree(&tree, &wt, NOW, &names);
    first.expect("the first document has room");
    let second = submitted_composition_from_tree(&tree, &wt, NOW, &names);
    assert!(matches!(second, Err(FlatError::TooLarge { .. })));
}

/// The nested repeating SECTIONs `levels` around `entry`, the innermost with the id `id2`.
fn nested(levels: usize, entry: &str) -> String {
    let mut content = String::new();
    for level in (0..levels).rev() {
        write!(
            content,
            "SECTION[id{}] occurrences matches {{0..*}} matches {{ items matches {{ ",
            level + 100
        )
        .expect("a String write");
    }
    format!("{content}{entry}{}", " } }".repeat(levels))
}

/// An example repeats a name as often as it repeats the node.
#[test]
fn the_names_of_an_example_are_limited() {
    let wt = web_template(&nested(9, ENTRY), &[("id2", &long_name())]);
    for level in [DetailLevel::Required, DetailLevel::Medium] {
        example_composition(&wt, level).expect("the example builds");
    }
    let refused = example_composition(&wt, DetailLevel::Complete);
    assert!(
        matches!(
            &refused,
            Err(FlatError::ExampleTooLarge { limit, .. }) if *limit == MAX_REPEATED_BYTES
        ),
        "{:?}",
        refused.err()
    );
}

/// The walk of an example goes over all children of a node for each of its instances, also
/// over those that give nothing.
#[test]
fn the_walk_of_an_example_is_limited() {
    let mut entries = ENTRY.to_owned();
    for id in 0..2_200 {
        write!(entries, " EVALUATION[id{}]", id + 10_000).expect("a String write");
    }
    let wt = web_template(&nested(11, &entries), &[]);
    for level in [DetailLevel::Required, DetailLevel::Medium] {
        example_composition(&wt, level).expect("the example builds");
    }
    let refused = example_composition(&wt, DetailLevel::Complete);
    assert!(
        matches!(
            &refused,
            Err(FlatError::ExampleTooLarge { of, .. }) if of.contains("steps")
        ),
        "{:?}",
        refused.err()
    );
}
