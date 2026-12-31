// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test assertions/diagnostics/fixtures"
)]
//! The limit on how large one Web Template becomes, and what the templates of the corpus
//! take of it.
//!
//! No specification sets one: our own design. The cases compare the least limits that
//! small templates are built with.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::Path;

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::{RawOpt, create_opt};
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder::build_web_template_within;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::WebTemplate;

use super::common::{opt_dirs, opt_files};

/// A quarter of the 128 MiB that the book gives one Web Template.
const WEB_TEMPLATE_QUARTER: usize = 32 * 1024 * 1024;

/// A quarter of the 32 MiB that the book lets one operational template copy.
const COPIES_QUARTER: usize = 8 * 1024 * 1024;

/// The least limit with which `build` succeeds; one byte less is refused as too large.
fn least(build: impl Fn(usize) -> Result<WebTemplate, FlatError>) -> usize {
    let (mut refused, mut taken) = (0, 1 << 24);
    while taken - refused > 1 {
        let limit = usize::midpoint(refused, taken);
        match build(limit) {
            Ok(_) => taken = limit,
            Err(FlatError::TooLarge { limit: over }) if over == limit => refused = limit,
            Err(other) => panic!("{limit} bytes: {other:?}"),
        }
    }
    assert!(taken < 1 << 24, "the fixture is small");
    taken
}

/// A COMPOSITION with `content`, whose root has the text `text`.
fn composition(content: &str, text: &str) -> Archetype {
    let source = format!(
        "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    \
         openEHR-EHR-COMPOSITION.size.v1.0.0\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    lifecycle_state = <\"published\">\n\n\
         definition\n    COMPOSITION[id1] matches {{ content matches {{ {content} }} }}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1\"] = <text = <\"{text}\"> description = <\"Root\">>\n        >\n    >\n"
    );
    parse_artefact(&source, Dialect::Adl2).expect("the archetype parses")
}

/// The operational template of [`composition`].
fn operational(content: &str, text: &str) -> RawOpt {
    create_opt(&composition(content, text), &ArchetypeRepository::default())
        .expect("the operational template builds")
}

/// The least limit of the Web Template of `opt`.
fn least_v2_4(opt: &RawOpt) -> usize {
    least(|limit| build_web_template_v2_4(&opt.template, &opt.prohibited_attributes, limit))
}

/// A Web Template of many small nodes states more memory than its JSON text is long, and
/// what it states is the least limit it is built with.
#[test]
fn many_small_nodes_weigh_more_than_their_json() {
    let opt = operational(&named_section("n", 1_000), "Root");
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds");
    let json = serde_json::to_string(&wt).expect("the web template is written");
    assert!(
        wt.memory_bytes > 2 * json.len(),
        "{} bytes in memory, {} of JSON",
        wt.memory_bytes,
        json.len()
    );
    assert_eq!(wt.memory_bytes, least_v2_4(&opt));
}

/// A SECTION with the fixed name `name` over `below` empty SECTIONs.
fn named_section(name: &str, below: usize) -> String {
    let mut items = String::new();
    for id in 0..below {
        write!(items, "SECTION[id{}] ", id + 10).expect("a String write");
    }
    format!(
        "SECTION[id2] matches {{
            name matches {{ DV_TEXT[id3] matches {{ value matches {{\"{name}\"}} }} }}
            items matches {{ {items} }}
        }}"
    )
}

/// The path of every node below a named one repeats the name.
#[test]
fn a_fixed_name_counts_in_the_path_of_each_node_below_it() {
    let below = 40;
    let long = "n".repeat(2_000);
    let short = least_v2_4(&operational(&named_section("n", below), "Root"));
    let taken = least_v2_4(&operational(&named_section(&long, below), "Root"));
    assert!(
        taken - short > below * (long.len() - 1),
        "{taken} bytes with the long name, {short} with the short one"
    );
}

/// The id of every node repeats the id of the root, which is made of its text.
#[test]
fn a_text_counts_in_the_id_of_each_node_below_it() {
    let below = 40;
    let long = "t".repeat(2_000);
    let short = least_v2_4(&operational(&named_section("n", below), "t"));
    let taken = least_v2_4(&operational(&named_section("n", below), &long));
    assert!(
        taken - short > below * (long.len() - 1),
        "{taken} bytes with the long text, {short} with the short one"
    );
}

/// The Web Template of an OPT 1.4 counts the same way.
#[test]
fn a_text_of_an_opt_1_4_counts_in_the_ids_below_it() {
    let path = opt_dirs()
        .iter()
        .flat_map(|dir| opt_files(dir))
        .find(|path| path.ends_with("section_cardinality.opt"))
        .expect("the corpus holds section_cardinality.opt");
    let xml = fs::read_to_string(path).expect("a readable template");
    let mut opt = openehr_its::opt14::from_xml(&xml).expect("a template that parses");
    let of = |opt: &_| least(|limit| build_web_template_within(opt, limit));
    let short = of(&opt);
    let long = "t".repeat(2_000);
    for term in &mut opt.definition.term_definitions {
        if term.code == opt.definition.node_id {
            term.items.insert("text".to_owned(), long.clone());
        }
    }
    let taken = of(&opt);
    // One SECTION at least stands below the root, and each node states its id three times.
    assert!(
        taken - short > 6 * long.len(),
        "{taken} bytes with the long text, {short} with the short one"
    );
}

/// The templates of the corpus that the reader takes, the largest known one among them,
/// take less than a quarter of either limit: of the Web Template, and of the copies with
/// every archetype counted each time it fills a node. The converter gives an archetype
/// once for each node it fills.
#[test]
fn the_templates_of_the_corpus_leave_three_quarters_free() {
    let (mut read, mut filled) = (0_usize, 0_usize);
    let mut dirs = opt_dirs();
    dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates"));
    for path in dirs.iter().flat_map(|dir| opt_files(dir)) {
        let Ok(xml) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(opt) = openehr_its::opt14::from_xml(&xml) else {
            continue;
        };
        let built = build_web_template_within(&opt, WEB_TEMPLATE_QUARTER);
        assert!(
            !matches!(built, Err(FlatError::TooLarge { .. })),
            "{} takes more than a quarter of the limit",
            path.display()
        );
        read += 1;
        let Ok(converted) =
            openehr_adl::adl14::opt::convert_opt_to_adl2(&opt, jiff::Timestamp::UNIX_EPOCH)
        else {
            continue;
        };
        filled += converted.structure.len();
        let copied: usize = converted
            .roots
            .iter()
            .filter_map(|root| {
                let archetype = parse_artefact(&root.adl2, Dialect::Adl2).ok()?;
                let bytes = serde_json::to_vec(&archetype).ok()?.len();
                Some(bytes)
            })
            .sum();
        assert!(
            copied < COPIES_QUARTER,
            "{} copies {copied} bytes",
            path.display()
        );
    }
    assert!(read > 400, "the corpus was read: {read}");
    assert!(
        filled > read,
        "the archetypes that fill a node were found: {filled}"
    );
}

/// A template that fills as many nodes with the archetypes of a large template of the corpus
/// as that one does, one of them 68 times, compiles with a quarter of the limit: the compiler
/// counts an archetype once for each node it fills.
#[test]
fn the_archetypes_of_a_large_template_compile_within_a_quarter() {
    let path = opt_dirs()
        .iter()
        .flat_map(|dir| opt_files(dir))
        .find(|path| path.ends_with("clinical-summary-events.opt"))
        .expect("the corpus holds clinical-summary-events.opt");
    let xml = fs::read_to_string(path).expect("a readable template");
    let opt = openehr_its::opt14::from_xml(&xml).expect("a template that parses");
    let converted = openehr_adl::adl14::opt::convert_opt_to_adl2(&opt, jiff::Timestamp::UNIX_EPOCH)
        .expect("the template converts");
    // Of the forms an archetype has in the template, the longest stands for all.
    let mut longest: BTreeMap<&str, &str> = BTreeMap::new();
    for root in &converted.roots {
        let held = longest.entry(&root.archetype_id).or_default();
        if root.adl2.len() > held.len() {
            *held = &root.adl2;
        }
    }
    let mut repo = ArchetypeRepository::default().with_max_copied_bytes(COPIES_QUARTER);
    for source in longest.into_values() {
        repo.insert(parse_artefact(source, Dialect::Adl2).expect("a converted root parses"));
    }
    let mut content = String::new();
    for (at, fill) in converted.structure.iter().enumerate() {
        let id = &fill.child_archetype_id;
        let class = id.split(['-', '.']).nth(2);
        let class = class.expect("an archetype id names its class");
        write!(content, "use_archetype {class}[id{}, {id}] ", at + 2).expect("a String write");
    }
    assert!(
        converted.structure.len() > 150,
        "the template fills many nodes"
    );
    create_opt(&composition(&content, "Root"), &repo).expect("the operational template builds");
}

/// An operational template of 1 000 nodes with a text and a description for each in 30
/// languages leaves three quarters free, and every node has them all.
#[test]
fn a_template_in_thirty_languages_leaves_three_quarters_free() {
    let languages: Vec<String> = ('a'..='c')
        .flat_map(|a| ('a'..='j').map(move |b| format!("{a}{b}")))
        .collect();
    let (mut content, mut definitions) = (String::new(), String::new());
    for id in 2..1_002 {
        write!(content, "SECTION[id{id}] ").expect("a String write");
    }
    for language in &languages {
        write!(definitions, "[\"{language}\"] = <").expect("a String write");
        for id in 1..1_002 {
            write!(
                definitions,
                "[\"id{id}\"] = <text = <\"Heading {id} in {language}\"> \
                 description = <\"What stands below the heading {id}\">> "
            )
            .expect("a String write");
        }
        definitions.push_str("> ");
    }
    let source = format!(
        "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    \
         openEHR-EHR-COMPOSITION.languages.v1.0.0\n\n\
         language\n    original_language = <[ISO_639-1::aa]>\n\n\
         description\n    lifecycle_state = <\"published\">\n\n\
         definition\n    COMPOSITION[id1] matches {{ content matches {{ {content} }} }}\n\n\
         terminology\n    term_definitions = < {definitions} >\n"
    );
    let archetype = parse_artefact(&source, Dialect::Adl2).expect("the archetype parses");
    let repo = ArchetypeRepository::default().with_max_copied_bytes(COPIES_QUARTER);
    let opt = create_opt(&archetype, &repo).expect("the operational template builds");
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        WEB_TEMPLATE_QUARTER,
    )
    .expect("the web template builds");
    let children = wt.tree.children.iter();
    let headings: Vec<_> = children.filter(|node| node.rm_type == "SECTION").collect();
    assert_eq!(headings.len(), 1_000);
    for heading in headings {
        assert_eq!(heading.localized_names.len(), languages.len());
        assert_eq!(heading.localized_descriptions.len(), languages.len());
    }
}

/// `f` on a thread with a stack of `mebibytes`.
fn on_a_stack<T: Send + 'static>(mebibytes: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(mebibytes << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("join")
}

/// The deepest operational template the engine makes becomes a Web Template on the engine's
/// stack, and is written, copied, exemplified and dropped on the 16 MiB of a server thread.
#[test]
fn the_deepest_template_is_served_on_the_stack_of_a_server_thread() {
    // The root is one level more, and the innermost node another.
    let levels = openehr_lang::nesting::MAX_NESTING_DEPTH - 8;
    let wt = on_a_stack(256, move || {
        let mut content = String::new();
        for level in 0..levels {
            write!(
                content,
                "SECTION[id{}] occurrences matches {{1..1}} matches {{ items matches {{ ",
                level + 2
            )
            .expect("a String write");
        }
        content.push_str("EVALUATION[id9000] ");
        content.push_str(&"} } ".repeat(levels));
        let opt = operational(&content, "Root");
        build_web_template_v2_4(
            &opt.template,
            &opt.prohibited_attributes,
            MAX_TEMPLATE_BYTES,
        )
        .expect("the web template builds")
    });
    on_a_stack(16, move || {
        let text = serde_json::to_string(&wt).expect("the web template is written");
        assert!(text.len() > levels, "every level is written");
        let copy = wt.clone();
        drop(wt);
        // Whether so deep a template has an example is not the question: the walk ends.
        drop(example_composition(&copy, DetailLevel::Required));
    });
}

/// A COMPOSITION of `levels` nested SECTIONs, each with the occurrences `occurrences` gives
/// its level, around the entry `entry`.
fn nested_sections(
    levels: usize,
    occurrences: impl Fn(usize) -> &'static str,
    entry: &str,
) -> WebTemplate {
    let mut content = String::new();
    for level in 0..levels {
        let (id, occurs) = (level + 2, occurrences(level));
        write!(
            content,
            "SECTION[id{id}] occurrences matches {{{occurs}}} matches {{ items matches {{ "
        )
        .expect("a String write");
    }
    content.push_str(entry);
    content.push(' ');
    content.push_str(&"} } ".repeat(levels));
    let opt = operational(&content, "Root");
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds")
}

/// Nodes that hold no value give an example none, at every detail level and however
/// optional and mandatory ones alternate.
#[test]
fn nested_nodes_without_a_value_have_an_example() {
    on_a_stack(256, || {
        for (even, odd) in [("1..1", "1..1"), ("0..1", "1..1"), ("0..1", "0..1")] {
            let occurs = move |level: usize| if level.is_multiple_of(2) { even } else { odd };
            let wt = nested_sections(100, occurs, "EVALUATION[id9000]");
            for level in [
                DetailLevel::Required,
                DetailLevel::Medium,
                DetailLevel::Complete,
            ] {
                let example = example_composition(&wt, level).expect("the example builds");
                assert_eq!(example["_type"], "COMPOSITION", "{even} {odd} {level:?}");
            }
        }
    });
}

/// A `Complete` example holds each repeating node twice, so nested ones go over what one
/// example holds: it is refused, and the other levels are served.
#[test]
fn the_example_of_nested_repeating_nodes_is_limited() {
    const ENTRY: &str = "EVALUATION[id9000] matches { data matches { ITEM_TREE[id9001] matches { \
                         items matches { ELEMENT[id9002] matches { value matches { \
                         DV_TEXT[id9003] } } } } } }";
    on_a_stack(256, || {
        let wt = nested_sections(60, |_| "0..*", ENTRY);
        for level in [DetailLevel::Required, DetailLevel::Medium] {
            example_composition(&wt, level).expect("the example builds");
        }
        let refused = example_composition(&wt, DetailLevel::Complete);
        assert!(
            matches!(
                &refused,
                Err(FlatError::ExampleTooLarge { of: "bytes", .. })
            ),
            "{refused:?}"
        );
    });
}

/// The most memory this process held so far, in KiB; `None` where the system has no
/// `/proc/self/status`.
fn peak_kib() -> Option<usize> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// A Web Template at a limit of 8 MiB is refused with less than 64 MiB more held, so one at
/// 128 MiB stays under 1 GiB with all its working copies.
#[test]
fn a_refused_web_template_holds_a_bounded_amount() {
    let opt = operational(&named_section(&"n".repeat(20_000), 1_000), "Root");
    let before = peak_kib();
    let limit = 8 * 1024 * 1024;
    let refused = build_web_template_v2_4(&opt.template, &opt.prohibited_attributes, limit);
    assert!(matches!(refused, Err(FlatError::TooLarge { .. })));
    if let (Some(before), Some(after)) = (before, peak_kib()) {
        assert!(after - before < 64 * 1024, "{} KiB more", after - before);
    }
}

/// A FLAT document of 10 000 filled nodes is read with less than 40 MiB more held, so one
/// of the most nodes a document may have, 25 times as many, stays under 1 GiB.
#[test]
fn a_flat_document_holds_a_bounded_amount_for_each_node() {
    let mut text = String::from("{");
    for i in 0..10_000 {
        let comma = if i == 0 { "" } else { "," };
        write!(text, "{comma}\"a/b:{i}|value\":\"text\"").expect("a String write");
    }
    text.push('}');
    let before = peak_kib();
    let read = openehr_sdt::flat::sim::flat::parse_flat_text(text.as_bytes())
        .expect("JSON")
        .expect("a FLAT document");
    if let (Some(before), Some(after)) = (before, peak_kib()) {
        assert!(after - before < 40 * 1024, "{} KiB more", after - before);
    }
    assert_eq!(read.children.len(), 1, "one root");
}
