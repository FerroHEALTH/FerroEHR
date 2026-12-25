// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The occurrences an ADL 2 template leaves unstated (AOM2 `master04.5`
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
use openehr_sdt::flat::convert::composition_to_flat;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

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
    assert_eq!(missing(&stored), 1, "a new version needs its section");
    stored["content"] = json!([{
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": "at0002.1" },
        "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1"
    }]);
    assert_eq!(missing(&stored), 0);
}
