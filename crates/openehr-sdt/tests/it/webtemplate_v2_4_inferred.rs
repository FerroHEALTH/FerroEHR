// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an ADL 2 template leaves unstated: the value of an element, which may be
//! any (ADL2 `master04.3` §"Any" Constraints), and occurrences (AOM2 `master04.5`
//! §Occurrences inferencing rules): the filler of a slot keeps the slot's, and
//! any other node takes the upper bound of its container.

#![expect(
    clippy::expect_used,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_its::json::from_canonical_value;
use openehr_rm::prelude::Composition;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, composition_to_flat,
    composition_to_structured,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::validation::{
    validate_archetype_conformance, validate_archetype_conformance_typed,
};
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Map, Value, json};

/// The head of a synthetic archetype `id`, whose definition is `definition`
/// and whose codes are `codes`.
fn archetype(id: &str, definition: &str, codes: &[&str]) -> String {
    let terms = codes
        .iter()
        .map(|code| {
            format!(
                "            [\"{code}\"] = < text = <\"{code}\"> description = <\"{code}\"> >\n"
            )
        })
        .collect::<Vec<_>>()
        .concat();
    format!(
        "archetype (adl_version=2.4.0; rm_release=1.1.0)
    {id}

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
{definition}
terminology
    term_definitions = <
        [\"en\"] = <
{terms}        >
    >
"
    )
}

/// A cluster under `items`, a cardinality of `cardinality` where one is given,
/// whose two members state no occurrences.
fn cluster(cardinality: &str) -> String {
    archetype(
        "openEHR-EHR-CLUSTER.members.v1.0.0",
        &format!(
            "    CLUSTER[at0000] matches {{
        items {cardinality}matches {{
            ELEMENT[at0001] matches {{
                value matches {{
                    DV_TEXT[at0003]
                }}
            }}
            ELEMENT[at0002] occurrences matches {{0..1}} matches {{
                value matches {{
                    DV_TEXT[at0004]
                }}
            }}
        }}
    }}
"
        ),
        &["at0000", "at0001", "at0002", "at0003", "at0004"],
    )
}

/// Builds the web template of a composition whose content slot has the
/// occurrences `slot`, filled by a section that states none.
fn filled(slot: &str) -> WebTemplate {
    let mut repo = ArchetypeRepository::default();
    let section = archetype(
        "openEHR-EHR-SECTION.adhoc.v1.0.0",
        "    SECTION[at0000]\n",
        &["at0000"],
    );
    let composition = archetype(
        "openEHR-EHR-COMPOSITION.summary.v1.0.0",
        &format!(
            "    COMPOSITION[at0000] matches {{
        content matches {{
            allow_archetype SECTION[at0002] {slot}matches {{
                include
                    archetype_id/value matches {{/.*/}}
            }}
        }}
    }}
"
        ),
        &["at0000", "at0002"],
    );
    for source in [&section, &composition] {
        repo.insert(parse_artefact(source, Dialect::Adl2).expect("the archetype parses"));
    }
    let template = archetype(
        "openEHR-EHR-COMPOSITION.t_summary.v1.0.0\n\nspecialize\n    openEHR-EHR-COMPOSITION.summary.v1",
        "    COMPOSITION[at0000.1] matches {
        content matches {
            use_archetype SECTION[at0002.1, openEHR-EHR-SECTION.adhoc.v1]
        }
    }
",
        &["at0000.1", "at0002.1"],
    )
    .replacen("archetype (", "template (", 1);
    let template = parse_artefact(&template, Dialect::Adl2).expect("the template parses");
    let opt = create_opt(&template, &repo).expect("the operational template builds");
    build_web_template_v2_4(&opt.template, &opt.prohibited_attributes)
        .expect("the web template builds")
}

/// Builds the web template of the archetype `source` alone.
fn alone(source: &str) -> WebTemplate {
    let archetype = parse_artefact(source, Dialect::Adl2).expect("the archetype parses");
    let opt = create_opt(&archetype, &ArchetypeRepository::default())
        .expect("the operational template builds");
    build_web_template_v2_4(&opt.template, &opt.prohibited_attributes)
        .expect("the web template builds")
}

/// The first node whose archetype path holds `part`.
fn node<'t>(of: &'t WebTemplateNode, part: &str) -> Option<&'t WebTemplateNode> {
    if of.aql_path.contains(part) {
        return Some(of);
    }
    of.children.iter().find_map(|child| node(child, part))
}

/// The bounds of the first node whose archetype path holds `part`.
fn bounds(wt: &WebTemplate, part: &str) -> (Option<i32>, i32) {
    let found = node(&wt.tree, part).expect("the node is served");
    (found.min, found.max)
}

/// The filler states none, so it occurs as often as its slot may.
#[test]
fn a_filler_keeps_the_occurrences_of_its_slot() {
    for (slot, expected) in [
        ("occurrences matches {0..*} ", (Some(0), -1)),
        ("occurrences matches {0..1} ", (Some(0), 1)),
        ("occurrences matches {1..1} ", (Some(1), 1)),
        ("occurrences matches {0..3} ", (Some(0), 3)),
        // Neither states any: COMPOSITION.content is 0..* in the reference model.
        ("", (Some(0), -1)),
    ] {
        assert_eq!(
            bounds(&filled(slot), "openEHR-EHR-SECTION.adhoc.v1"),
            expected,
            "{slot}"
        );
    }
}

/// A member that states none takes the upper bound of its container, and a
/// value under a single attribute occurs once.
#[test]
fn a_member_takes_the_upper_bound_of_its_container() {
    for (cardinality, most) in [
        ("cardinality matches {0..*; unordered} ", -1),
        ("cardinality matches {1..4; unordered} ", 4),
        ("", -1),
    ] {
        let wt = alone(&cluster(cardinality));
        assert_eq!(bounds(&wt, "at0001"), (Some(0), most), "{cardinality}");
        assert_eq!(bounds(&wt, "at0002"), (Some(0), 1), "a stated one stands");
    }
}

/// A second section goes in where the slot takes many, and is refused where it
/// takes one.
#[test]
fn a_second_entry_is_judged_by_the_slot() {
    let section = json!({
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": "at0002.1" },
        "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-SECTION.adhoc.v1" },
            "rm_version": "1.1.0"
        }
    });
    let two = json!({
        "_type": "COMPOSITION",
        "name": { "_type": "DV_TEXT", "value": "at0000.1" },
        "archetype_node_id": "openEHR-EHR-COMPOSITION.summary.v1",
        "content": [section, section]
    });
    let too_many = |wt: &WebTemplate, composition: &Value| {
        validate_archetype_conformance(composition, wt)
            .into_iter()
            .filter(|m| m.kind == ValidationKind::Occurrences)
            .count()
    };
    assert_eq!(too_many(&filled("occurrences matches {0..*} "), &two), 0);
    assert_eq!(too_many(&filled(""), &two), 0);
    assert_eq!(too_many(&filled("occurrences matches {0..1} "), &two), 1);
}

/// A record stored without the filler of a mandatory slot stays readable, and
/// the check of a new version names what is missing.
#[test]
fn a_record_without_a_mandatory_filler_is_read_and_a_new_version_is_held_to_it() {
    let wt = filled("occurrences matches {1..1} ");
    let mut stored: Value = json!({
        "_type": "COMPOSITION",
        "name": { "_type": "DV_TEXT", "value": "at0000.1" },
        "archetype_node_id": "openEHR-EHR-COMPOSITION.summary.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-COMPOSITION.summary.v1" },
            "template_id": { "_type": "TEMPLATE_ID", "value": "t_summary" },
            "rm_version": "1.1.0"
        },
        "language": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" }, "code_string": "en" },
        "territory": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" }, "code_string": "NL" },
        "category": {
            "_type": "DV_CODED_TEXT", "value": "event",
            "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" }, "code_string": "433" }
        },
        "composer": { "_type": "PARTY_SELF" }
    });
    let read = composition_to_flat(&stored, &wt).expect("the stored record is written as FLAT");
    assert!(!read.is_empty(), "{read:?}");
    let missing = |composition: &Value| {
        validate_archetype_conformance(composition, &wt)
            .into_iter()
            .filter(|m| m.kind == ValidationKind::Required)
            .count()
    };
    // The template leaves the existence of `content` to the reference model, which
    // lets it be absent; a container that is there needs its section.
    assert_eq!(missing(&stored), 0, "an absent container asks for nothing");
    stored["content"] = json!([{
        "_type": "EVALUATION",
        "name": { "_type": "DV_TEXT", "value": "another entry" },
        "archetype_node_id": "openEHR-EHR-EVALUATION.other.v1"
    }]);
    assert_eq!(missing(&stored), 1, "a new version needs its section");
    // The typed model, which a commit is read into, has no empty list: it reads
    // one as absent. A bare JSON value keeps it as a container that is there.
    stored["content"] = json!([]);
    assert_eq!(missing(&stored), 1, "an empty list of a JSON value");
    let typed = from_canonical_value::<Composition>(&stored).expect("the record is typed");
    let found = validate_archetype_conformance_typed(&typed, &wt);
    assert!(
        found.iter().all(|m| m.kind != ValidationKind::Required),
        "{found:?}"
    );
    stored["content"] = json!([{
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": "at0002.1" },
        "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1"
    }]);
    assert_eq!(missing(&stored), 0);
}

const NOW: &str = "2026-12-01T09:00:00Z";

/// A composition of one instruction with a tree of three elements: one that
/// says nothing of its value, one that prohibits it, and one with a text. The
/// template constrains when the instruction expires.
fn instruction() -> WebTemplate {
    alone(&archetype(
        "openEHR-EHR-COMPOSITION.order.v1.0.0",
        "    COMPOSITION[at0000] matches {
        content matches {
            INSTRUCTION[at0001] matches {
                expiry_time matches {
                    DV_DATE_TIME[at0007]
                }
                protocol matches {
                    ITEM_TREE[at0002] matches {
                        items matches {
                            ELEMENT[at0003] occurrences matches {0..1}
                            ELEMENT[at0004] occurrences matches {0..1} matches {
                                value existence matches {0}
                            }
                            ELEMENT[at0005] occurrences matches {0..1} matches {
                                value matches {
                                    DV_TEXT[at0006]
                                }
                            }
                        }
                    }
                }
            }
        }
    }
",
        &[
            "at0000", "at0001", "at0002", "at0003", "at0004", "at0005", "at0006", "at0007",
        ],
    ))
}

/// A FLAT document of [`instruction`] with `pairs`.
fn order(wt: &WebTemplate, pairs: &[(String, Value)]) -> Map<String, Value> {
    let entry = &node(&wt.tree, "at0001").expect("the entry").full_id;
    let mut doc = Map::new();
    for (key, value) in [
        ("ctx/language", "en"),
        ("ctx/territory", "NL"),
        ("ctx/composer_name", "Dr. Ada Synthetic"),
    ] {
        doc.insert(key.to_owned(), json!(value));
    }
    doc.insert(format!("{entry}/narrative"), json!("synthetic"));
    doc.extend(pairs.iter().cloned());
    doc
}

/// An element that says nothing of its value takes any, and is served as its
/// OPT 1.4 twin is; one whose value is prohibited is left out.
#[test]
fn an_element_that_leaves_its_value_open_is_served() {
    let wt = instruction();
    assert_eq!(bounds(&wt, "at0003"), (Some(0), 1), "its own occurrences");
    let element = node(&wt.tree, "at0003").expect("the open element");
    assert_eq!(element.rm_type, "ELEMENT");
    for expected in ["DV_TEXT", "DV_QUANTITY", "DV_DATE_TIME", "DV_BOOLEAN"] {
        assert!(
            element.children.iter().any(|c| c.rm_type == expected),
            "{expected} is offered"
        );
    }
    assert!(node(&wt.tree, "at0004").is_none(), "no value, no node");
}

/// What the open element holds goes to FLAT and STRUCTURED and back.
#[test]
fn a_value_of_an_open_element_comes_back() {
    let wt = instruction();
    let element = node(&wt.tree, "at0003").expect("the open element");
    let part = |rm_type: &str, suffix: &str| {
        let child = element.children.iter().find(|c| c.rm_type == rm_type);
        format!("{}{suffix}", child.expect("the type is offered").full_id)
    };
    for (rm_type, pairs) in [
        ("DV_TEXT", vec![(part("DV_TEXT", ""), json!("synthetic"))]),
        ("DV_COUNT", vec![(part("DV_COUNT", ""), json!(3))]),
        ("DV_BOOLEAN", vec![(part("DV_BOOLEAN", ""), json!(true))]),
        (
            "DV_QUANTITY",
            vec![
                (part("DV_QUANTITY", "|magnitude"), json!(2.5)),
                (part("DV_QUANTITY", "|units"), json!("mg")),
            ],
        ),
    ] {
        let record = composition_from_flat(&order(&wt, &pairs), &wt, NOW)
            .unwrap_or_else(|e| panic!("{rm_type}: {e}"));
        assert_eq!(
            record.pointer("/content/0/protocol/items/0/value/_type"),
            Some(&json!(rm_type))
        );
        let flat = composition_to_flat(&record, &wt).expect("the record goes to FLAT");
        let structured = composition_to_structured(&record, &wt).expect("and to STRUCTURED");
        assert_eq!(
            composition_from_flat(&flat, &wt, NOW).expect("FLAT comes back"),
            record
        );
        assert_eq!(
            composition_from_structured(&structured, &wt, NOW).expect("STRUCTURED comes back"),
            record
        );
    }
}

/// A value of a type the simplified formats have no path for is as valid in an
/// open element as any other.
#[test]
fn an_open_element_takes_a_type_it_offers_no_path_for() {
    let wt = instruction();
    let text = node(&wt.tree, "at0003")
        .and_then(|e| e.children.iter().find(|c| c.rm_type == "DV_TEXT"))
        .expect("a text is offered");
    let doc = order(&wt, &[(text.full_id.clone(), json!("synthetic"))]);
    let mut record = composition_from_flat(&doc, &wt, NOW).expect("the document builds");
    let count = |n: i32| json!({ "_type": "DV_COUNT", "magnitude": n });
    record["content"][0]["protocol"]["items"][0]["value"] = json!({
        "_type": "DV_INTERVAL",
        "lower": count(1),
        "upper": count(2),
        "lower_included": true,
        "upper_included": true,
        "lower_unbounded": false,
        "upper_unbounded": false
    });
    let found: Vec<_> = validate_archetype_conformance(&record, &wt)
        .into_iter()
        .filter(|m| m.kind == ValidationKind::WrongType)
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

/// Simplified Formats master04 §Field Identifiers: `_` is for an attribute "not
/// in template", so one stated at its node and as its family has two values.
#[test]
fn an_attribute_at_its_node_and_as_its_family_is_refused() {
    let wt = instruction();
    let entry = &node(&wt.tree, "at0001").expect("the entry").full_id;
    let node_key = node(&wt.tree, "/expiry_time")
        .expect("the node")
        .full_id
        .clone();
    let family = format!("{entry}/_expiry_time");
    let language = |key: &str| {
        [
            (format!("{entry}/{key}|code"), json!("nl")),
            (format!("{entry}/{key}|terminology"), json!("ISO_639-1")),
        ]
    };
    let at = json!("2026-12-31T00:00:00Z");
    for alone in [&node_key, &family] {
        composition_from_flat(&order(&wt, &[(alone.clone(), at.clone())]), &wt, NOW)
            .unwrap_or_else(|e| panic!("{alone} alone is read: {e}"));
    }
    let both = [(node_key.clone(), at.clone()), (family.clone(), at)];
    let pair = [language("language"), language("_language")].concat();
    for (pairs, keys) in [
        (&both[..], [node_key, family]),
        (
            &*pair,
            [format!("{entry}/language"), format!("{entry}/_language")],
        ),
    ] {
        // An index the document leaves out is the first, which the refusal states.
        let plain = |key: &str| key.replace(":0", "");
        match composition_from_flat(&order(&wt, pairs), &wt, NOW) {
            Err(FlatError::TwoValues { first, second, .. }) => {
                assert_eq!([plain(&first), plain(&second)], keys.map(|k| plain(&k)));
            }
            other => panic!("{keys:?}: the second value is refused, got {other:?}"),
        }
    }
}
