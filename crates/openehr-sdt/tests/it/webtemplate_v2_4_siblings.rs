// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Two `use_archetype` overlays of one archetype told apart by a fixed name get
//! their own name-qualified paths (BASE `master11-paths.adoc` §"Using a
//! Name-based Predicate").

#![expect(
    clippy::expect_used,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::navigate::Navigator;
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

/// A synthetic ad hoc SECTION with an open `items` attribute.
const SECTION: &str = "\
archetype (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-SECTION.adhoc.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    SECTION[at0000] matches {
        items matches {
            ENTRY[at0001] occurrences matches {0..*}
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000\"] = <
                text = <\"Ad hoc heading\">
                description = <\"A heading\">
            >
            [\"at0001\"] = <
                text = <\"Entry\">
                description = <\"Entry\">
            >
        >
    >
";

/// A COMPOSITION with an open content slot.
const COMPOSITION: &str = "\
archetype (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.summary.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    COMPOSITION[at0000] matches {
        content matches {
            allow_archetype SECTION[at0002] occurrences matches {0..*} matches {
                include
                    archetype_id/value matches {/.*/}
            }
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000\"] = <
                text = <\"Summary\">
                description = <\"Summary\">
            >
            [\"at0002\"] = <
                text = <\"Content\">
                description = <\"Content\">
            >
        >
    >
";

/// An overlay of the ad hoc SECTION named `name`.
fn overlay(id: &str, name: &str) -> String {
    format!(
        "----------------------------------------------------------------
template_overlay
    openEHR-EHR-SECTION.{id}.v1.0.0

specialize
    openEHR-EHR-SECTION.adhoc.v1

definition
    SECTION[at0000.1] matches {{
        name matches {{
            DV_TEXT matches {{
                value matches {{\"{name}\"}}
            }}
        }}
    }}

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"{name}\">
                description = <\"{name}\">
            >
        >
    >
"
    )
}

/// A template filling the slot with two named overlays of the ad hoc SECTION,
/// each at most once.
fn template() -> String {
    let head = "\
template (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.t_summary.v1.0.0

specialize
    openEHR-EHR-COMPOSITION.summary.v1

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    COMPOSITION[at0000.1] matches {
        content matches {
            use_archetype SECTION[at0002.1, openEHR-EHR-SECTION.t_medication.v1] occurrences matches {0..1}
            use_archetype SECTION[at0002.2, openEHR-EHR-SECTION.t_immunisations.v1] occurrences matches {0..1}
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Templated summary\">
                description = <\"Templated summary\">
            >
        >
    >
";
    format!(
        "{head}{}{}",
        overlay("t_medication", "Medication summary"),
        overlay("t_immunisations", "Immunisations")
    )
}

fn web_template() -> WebTemplate {
    built(COMPOSITION, &template())
}

/// The Web Template of `template` over the COMPOSITION archetype `composition`.
fn built(composition: &str, template: &str) -> WebTemplate {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse_artefact(SECTION, Dialect::Adl2).expect("the section parses"));
    repo.insert(parse_artefact(composition, Dialect::Adl2).expect("the composition parses"));
    let template = parse_artefact(template, Dialect::Adl2).expect("the template parses");
    let opt = create_opt(&template, &repo).expect("the operational template builds");
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the web template builds")
}

fn sections(node: &WebTemplateNode, out: &mut Vec<String>) {
    if node.rm_type == "SECTION" {
        out.push(node.aql_path.clone());
    }
    for child in &node.children {
        sections(child, out);
    }
}

/// A canonical SECTION of the ad hoc archetype named `name`.
fn section(name: &str) -> Value {
    json!({
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-SECTION.adhoc.v1" },
            "rm_version": "1.1.0"
        }
    })
}

/// A canonical COMPOSITION of the template holding `content`.
fn composition(content: &[Value]) -> Value {
    json!({
        "_type": "COMPOSITION",
        "name": { "_type": "DV_TEXT", "value": "Templated summary" },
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
        "composer": { "_type": "PARTY_SELF" },
        "content": content
    })
}

fn occurrence_errors(composition: &Value, wt: &WebTemplate) -> Vec<String> {
    validate_archetype_conformance(composition, wt)
        .into_iter()
        .filter(|m| m.kind == ValidationKind::Occurrences)
        .map(|m| format!("{}: {}", m.path, m.message))
        .collect()
}

/// Each named overlay is its own sibling, addressed by its name.
#[test]
fn same_archetype_siblings_take_name_qualified_paths() {
    let wt = web_template();
    let mut paths = Vec::new();
    sections(&wt.tree, &mut paths);
    paths.sort();
    assert_eq!(
        paths,
        [
            "/content[openEHR-EHR-SECTION.adhoc.v1,'Immunisations']",
            "/content[openEHR-EHR-SECTION.adhoc.v1,'Medication summary']",
        ]
    );
}

/// A composition holding one section of each name passes the occurrence
/// check; a second section of one name is refused.
#[test]
fn a_composition_holding_both_named_siblings_validates() {
    let wt = web_template();
    let both = composition(&[section("Medication summary"), section("Immunisations")]);
    assert_eq!(occurrence_errors(&both, &wt), Vec::<String>::new());

    let twice = composition(&[
        section("Medication summary"),
        section("Medication summary"),
        section("Immunisations"),
    ]);
    assert!(
        !occurrence_errors(&twice, &wt).is_empty(),
        "a second medication summary exceeds its occurrences"
    );
}

/// The findings on the names of `composition`.
fn name_errors(composition: &Value, wt: &WebTemplate) -> Vec<String> {
    validate_archetype_conformance(composition, wt)
        .into_iter()
        .filter(|found| found.message.contains("has a name the template"))
        .map(|found| found.message)
        .collect()
}

/// A list of strings constrains a name in ADL 2 as in ADL 1.4 (`master04.5` §List of
/// Strings): of the root, and of a section alone where no open slot takes it.
#[test]
fn a_closed_list_of_names_holds_the_root_and_a_node_alone() {
    let named = "COMPOSITION[at0000.1] matches {
        name matches {
            DV_TEXT matches {
                value matches {\"Templated summary\", \"Short summary\"}
            }
        }
";
    let alone = template()
        .replacen("COMPOSITION[at0000.1] matches {\n", named, 1)
        .replacen(
            "            use_archetype SECTION[at0002.2, openEHR-EHR-SECTION.t_immunisations.v1] occurrences matches {0..1}\n",
            "            allow_archetype SECTION[at0002] closed\n",
            1,
        );
    let alone = alone.replace(&overlay("t_immunisations", "Immunisations"), "");
    let wt = built(COMPOSITION, &alone);
    let mut right = composition(&[section("Medication summary")]);
    assert_eq!(name_errors(&right, &wt), Vec::<String>::new());
    right["name"]["value"] = json!("Short summary");
    assert_eq!(name_errors(&right, &wt), Vec::<String>::new());
    right["name"]["value"] = json!("Mine");
    let [root] = &*name_errors(&right, &wt) else {
        panic!("the root is refused once");
    };
    assert!(
        root.ends_with("'Templated summary', 'Short summary'"),
        "{root}"
    );
    let [node] = &*name_errors(&composition(&[section("Mine")]), &wt) else {
        panic!("the section is refused once");
    };
    assert!(node.ends_with(": 'Medication summary'"), "{node}");
}

/// Nodes that redefine a node of at most one are alternatives, of which "only one
/// can be applied at runtime" (AOM2 `master04.5` §VSONCO), so either overlay fills
/// a slot of one, though each is mandatory and no name tells them apart.
#[test]
fn either_of_two_overlays_fills_a_slot_of_one() {
    let mut slot = COMPOSITION.to_owned();
    for (stated, wanted) in [
        (
            "content matches {",
            "content cardinality matches {0..*; unordered} matches {",
        ),
        (
            "SECTION[at0002] occurrences matches {0..*}",
            "SECTION[at0002] occurrences matches {1..1}",
        ),
    ] {
        assert!(slot.contains(stated), "{stated}");
        slot = slot.replacen(stated, wanted, 1);
    }
    let fixed = |name: &str| {
        format!(
            " matches {{
        name matches {{
            DV_TEXT matches {{
                value matches {{\"{name}\"}}
            }}
        }}
    }}"
        )
    };
    let mut unnamed = template().replace(" occurrences matches {0..1}", "");
    for name in ["Medication summary", "Immunisations"] {
        let part = fixed(name);
        assert!(unnamed.contains(&part), "the overlay fixes {name}");
        unnamed = unnamed.replacen(&part, "", 1);
    }
    let wt = built(&slot, &unnamed);
    let mut paths = Vec::new();
    sections(&wt.tree, &mut paths);
    assert_eq!(
        paths, ["/content[openEHR-EHR-SECTION.adhoc.v1]"; 2],
        "one path for both"
    );
    let counted = |content: &[Value]| {
        validate_archetype_conformance(&composition(content), &wt)
            .into_iter()
            .map(|m| m.kind)
            .filter(|kind| matches!(kind, ValidationKind::Required | ValidationKind::Occurrences))
            .collect::<Vec<_>>()
    };
    assert_eq!(counted(&[section("Medication summary")]), []);
    assert_eq!(counted(&[section("Immunisations")]), []);
    let mut other = section("Another");
    other["archetype_node_id"] = json!("openEHR-EHR-SECTION.other.v1");
    assert_eq!(counted(&[other]), [ValidationKind::Required], "neither");
}

/// The slot stays open beside an overlay that redefines it and may occur more than
/// once (ADL2 `master09.05-spec_object_redef.adoc` §Single and Multiple
/// Specialisation), so a section under another name is the named one only as far as
/// the template demands it.
#[test]
fn a_renamed_section_beside_the_slot_is_the_named_one_only_where_demanded() {
    let one = |occurrences: &str| {
        let text = template();
        let (first, second) = (
            "use_archetype SECTION[at0002.1, openEHR-EHR-SECTION.t_medication.v1] occurrences matches {0..1}",
            "use_archetype SECTION[at0002.2, openEHR-EHR-SECTION.t_immunisations.v1] occurrences matches {0..1}",
        );
        assert!(
            text.contains(first) && text.contains(second),
            "both overlays"
        );
        let text = text
            .replace(second, "")
            .replace(first, &first.replace("0..1", occurrences))
            .replace(&overlay("t_immunisations", "Immunisations"), "");
        let stated = "content matches {";
        assert!(COMPOSITION.contains(stated), "the slot's attribute");
        let wanted = "content cardinality matches {0..*; unordered} matches {";
        built(&COMPOSITION.replacen(stated, wanted, 1), &text)
    };
    for (occurrences, names, held) in [
        ("0..2", &["Medication summary"][..], 1),
        ("0..2", &["Another"], 0),
        ("0..2", &["Medication summary", "Another"], 1),
        ("1..2", &["Another"], 1),
        ("1..2", &["Another", "A third"], 0),
        ("0..2", &["Another", "A third", "A fourth"], 0),
    ] {
        let what = format!("{occurrences}, {names:?}");
        let wt = one(occurrences);
        let slots: usize = wt
            .tree
            .closed_attributes
            .iter()
            .map(|attribute| attribute.slots.len())
            .sum();
        assert_eq!(slots, 1, "{what}: the slot stays");
        let sections: Vec<Value> = names.iter().copied().map(section).collect();
        let record = composition(&sections);
        assert_eq!(
            occurrence_errors(&record, &wt),
            Vec::<String>::new(),
            "{what}"
        );
        let path = "/content[openEHR-EHR-SECTION.adhoc.v1,'Medication summary']";
        let path = path.parse::<RmPath>().expect("a path");
        let found = Navigator::new(&wt).instances(&record, &path).len();
        assert_eq!(found, held, "{what}");
    }
}
