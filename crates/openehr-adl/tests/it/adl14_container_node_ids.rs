// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An ADL 1.4 container child with no node id: valid where it has no siblings
//! (AOM 1.4 master04 §`Node_id` and Paths), and converted to ADL 2 with a minted
//! id-code its terminology defines (AOM2 master07 §Overview, VATID).
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test assertions and fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::adl14::convert::{ConvertConfig, parse_and_convert};
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::adl14::opt::convert_opt_to_adl2;
use openehr_adl::codes::NodeCoding;
use openehr_adl::validate::bindings::NoTerminologyResolver;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::rm::ProductionRmModel;
use openehr_adl::validate::{ValidationIssue, validate_adl14_source, validate_source};
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use openehr_its::opt14;

/// A synthetic ADL 1.4 PERSON in English and Dutch whose `languages` container
/// holds `children`.
fn person(children: &str) -> String {
    format!(
        r#"archetype (adl_version=1.4)
    openEHR-DEMOGRAPHIC-PERSON.synthetic_person.v1

concept
    [at0000]

language
    original_language = <[ISO_639-1::en]>
    translations = <
        ["nl"] = <
            language = <[ISO_639-1::nl]>
            author = <
                ["name"] = <"FerroEHR test suite">
            >
        >
    >

description
    original_author = <
        ["name"] = <"FerroEHR test suite">
    >
    lifecycle_state = <"Initial">
    details = <
        ["en"] = <
            language = <[ISO_639-1::en]>
            purpose = <"Testing.">
        >
        ["nl"] = <
            language = <[ISO_639-1::nl]>
            purpose = <"Testen.">
        >
    >

definition
    PERSON[at0000] matches {{
        identities cardinality matches {{1..*; unordered}} matches {{
            PARTY_IDENTITY[at0001] occurrences matches {{1..*}} matches {{*}}
        }}
        languages existence matches {{0..1}} cardinality matches {{0..*; ordered}} matches {{
{children}
        }}
    }}

ontology
    term_definitions = <
        ["en"] = <
            items = <
                ["at0000"] = <
                    text = <"Person">
                    description = <"A synthetic person.">
                >
                ["at0001"] = <
                    text = <"Name">
                    description = <"A name of the person.">
                >
            >
        >
        ["nl"] = <
            items = <
                ["at0000"] = <
                    text = <"Persoon">
                    description = <"Een synthetische persoon.">
                >
                ["at0001"] = <
                    text = <"Naam">
                    description = <"Een naam van de persoon.">
                >
            >
        >
    >
"#
    )
}

const SOLE_CHILD: &str = "            DV_TEXT occurrences matches {0..*} matches {*}";

const TWO_SIBLINGS: &str = "            DV_TEXT occurrences matches {0..*} matches {*}
            DV_CODED_TEXT occurrences matches {0..*} matches {*}";

fn error_codes(issues: &[ValidationIssue]) -> Vec<String> {
    issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .map(|i| format!("{} at {:?}: {}", i.code.mnemonic(), i.path, i.message))
        .collect()
}

fn adl14_errors(src: &str) -> Vec<String> {
    let issues = validate_adl14_source(src, &ProductionRmModel).expect("1.4 source parses");
    error_codes(&issues)
}

fn adl2_errors(src: &str) -> Vec<String> {
    let issues = validate_source(src, None, &ProductionRmModel, &NoTerminologyResolver)
        .unwrap_or_else(|e| panic!("ADL 2 output parses: {e:?}\n{src}"));
    error_codes(&issues)
}

fn terminology(a: &Archetype) -> &ArchetypeTerminology {
    match a {
        Archetype::AuthoredArchetype(b) => match b.as_ref() {
            AuthoredArchetype::AuthoredArchetype(d) => &d.terminology,
            _ => panic!("authored archetype expected"),
        },
        Archetype::TemplateOverlay(_) => panic!("authored archetype expected"),
    }
}

#[test]
fn a_sole_container_child_needs_no_node_id_under_adl14() {
    let errors = adl14_errors(&person(SOLE_CHILD));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn an_id_less_container_child_with_a_sibling_still_refuses_vcoid() {
    let errors = adl14_errors(&person(TWO_SIBLINGS));
    assert!(
        errors.iter().any(|e| e.starts_with("VCOID")),
        "two id-less siblings must refuse VCOID, got {errors:?}"
    );
}

#[test]
fn an_adl2_container_child_without_a_node_id_refuses_vcoid() {
    let mut log = ConversionLog::default();
    let converted = parse_and_convert(&person(SOLE_CHILD), &ConvertConfig::default(), &mut log)
        .expect("convert");
    let printed = openehr_adl::print::print(&converted).expect("print");
    let stripped = printed.replacen("DV_TEXT[at2]", "DV_TEXT", 1);
    assert_ne!(stripped, printed, "the minted node is at2:\n{printed}");
    let errors = adl2_errors(&stripped);
    assert!(
        errors.iter().any(|e| e.starts_with("VCOID")),
        "an ADL 2 node with no id must refuse VCOID, got {errors:?}"
    );
}

#[test]
fn the_minted_container_code_is_defined_in_every_language() {
    for coding in [NodeCoding::At, NodeCoding::Id] {
        let cfg = ConvertConfig {
            coding,
            ..ConvertConfig::default()
        };
        let mut log = ConversionLog::default();
        let converted = parse_and_convert(&person(SOLE_CHILD), &cfg, &mut log).expect("convert");
        let minted = match coding {
            NodeCoding::At => "at2",
            NodeCoding::Id => "id3",
        };
        let terms = &terminology(&converted).term_definitions;
        let en = terms["en"].get(minted).expect("an English term");
        assert_eq!(en.text, "Person: languages");
        assert_eq!(en.description, "Person: languages (DV_TEXT)");
        let nl = terms["nl"].get(minted).expect("a Dutch term");
        assert_eq!(nl.text, "Persoon: languages");

        let printed = openehr_adl::print::print(&converted).expect("print");
        assert!(
            printed.contains(&format!("DV_TEXT[{minted}]")),
            "{coding:?}: {printed}"
        );
        let errors = adl2_errors(&printed);
        assert!(errors.is_empty(), "{coding:?}: {errors:?}\n{printed}");
    }
}

#[test]
fn an_opt_root_with_an_id_less_container_child_converts_valid() {
    let path = format!(
        "{}/../../corpus/fixtures/opt/valid/person.v2.opt",
        env!("CARGO_MANIFEST_DIR")
    );
    let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let anchor = "    <attributes xsi:type=\"C_MULTIPLE_ATTRIBUTE\">\n      <rm_attribute_name>relationships</rm_attribute_name>";
    let languages = r#"    <attributes xsi:type="C_MULTIPLE_ATTRIBUTE">
      <rm_attribute_name>languages</rm_attribute_name>
      <existence>
        <lower_included>true</lower_included>
        <upper_included>true</upper_included>
        <lower_unbounded>false</lower_unbounded>
        <upper_unbounded>false</upper_unbounded>
        <lower>0</lower>
        <upper>1</upper>
      </existence>
      <children xsi:type="C_COMPLEX_OBJECT">
        <rm_type_name>DV_TEXT</rm_type_name>
        <occurrences>
          <lower_included>true</lower_included>
          <lower_unbounded>false</lower_unbounded>
          <upper_unbounded>true</upper_unbounded>
          <lower>0</lower>
        </occurrences>
        <node_id/>
      </children>
      <cardinality>
        <is_ordered>true</is_ordered>
        <is_unique>false</is_unique>
        <interval>
          <lower_included>true</lower_included>
          <lower_unbounded>false</lower_unbounded>
          <upper_unbounded>true</upper_unbounded>
          <lower>0</lower>
        </interval>
      </cardinality>
    </attributes>
"#;
    assert!(
        xml.contains(anchor),
        "the fixture's relationships attribute"
    );
    let xml = xml.replacen(anchor, &format!("{languages}{anchor}"), 1);
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse OPT: {e:?}"));
    let time = "2026-12-17T09:00:00Z".parse().expect("a valid timestamp");
    let conversion = convert_opt_to_adl2(&opt, time).expect("convert");
    let root = conversion.roots.first().expect("the PERSON root");
    assert!(
        root.adl2.contains("Person: languages"),
        "the minted code's term:\n{}",
        root.adl2
    );
    let errors = adl2_errors(&root.adl2);
    assert!(errors.is_empty(), "{errors:?}\n{}", root.adl2);
}
