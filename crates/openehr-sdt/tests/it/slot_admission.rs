// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The public slot admission decision, `WebTemplateArchetypeSlot::admits` (AOM
//! 1.4 `ARCHETYPE_SLOT`), failing closed on a slot that cannot be evaluated.

#![expect(
    clippy::expect_used,
    reason = "fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests \
              scoping does not reach"
)]

use openehr_its::opt14;
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::constraint::{
    SlotAssertion, SlotDefect, SlotSemantics, WebTemplateArchetypeSlot,
};
use openehr_sdt::flat::webtemplate::model::WebTemplateNode;

fn slot(rm_type: &str, includes: &[&str], excludes: &[&str]) -> WebTemplateArchetypeSlot {
    WebTemplateArchetypeSlot {
        rm_type: rm_type.to_owned(),
        min: 0,
        max: -1,
        includes: includes
            .iter()
            .map(|&p| SlotAssertion::Pattern(p.to_owned()))
            .collect(),
        excludes: excludes
            .iter()
            .map(|&p| SlotAssertion::Pattern(p.to_owned()))
            .collect(),
        semantics: SlotSemantics::Adl14,
    }
}

#[test]
fn an_include_pattern_admits_the_whole_id_only() {
    let names = slot(
        "CLUSTER",
        &[r"openEHR-EHR-CLUSTER\.structured_name(-[a-zA-Z0-9_]+)*\.v1"],
        &[],
    );
    assert!(names.admits("CLUSTER", "openEHR-EHR-CLUSTER.structured_name.v1"));
    assert!(names.admits("CLUSTER", "openEHR-EHR-CLUSTER.structured_name-de.v1"));
    assert!(!names.admits("CLUSTER", "openEHR-EHR-CLUSTER.structured_name.v10"));
    assert!(!names.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
}

#[test]
fn slashes_around_a_pattern_are_dropped() {
    let address = slot("CLUSTER", &[r"/openEHR-EHR-CLUSTER\.address\.v1/"], &[]);
    assert!(address.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
}

#[test]
fn an_empty_include_list_admits_every_id_the_excludes_leave() {
    let open = slot("CLUSTER", &[], &[r"openEHR-EHR-CLUSTER\.device\.v1"]);
    assert!(open.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert!(!open.admits("CLUSTER", "openEHR-EHR-CLUSTER.device.v1"));
}

#[test]
fn a_match_all_exclude_beside_includes_leaves_the_includes_binding() {
    for all in [".*", ".+", " .* "] {
        let closed = slot("CLUSTER", &[r"openEHR-EHR-CLUSTER\.address\.v1"], &[all]);
        assert!(closed.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
        assert!(!closed.admits("CLUSTER", "openEHR-EHR-CLUSTER.person.v1"));
    }
    let shut = slot("CLUSTER", &[], &[".*"]);
    assert!(
        !shut.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"),
        "a match-all exclude with no includes admits nothing"
    );
}

#[test]
fn the_filler_type_conforms_to_the_slot_type() {
    let entries = slot("ENTRY", &[".*"], &[]);
    assert!(entries.admits("OBSERVATION", "openEHR-EHR-OBSERVATION.blood_pressure.v2"));
    assert!(!entries.admits("CLUSTER", "openEHR-EHR-CLUSTER.device.v1"));
    assert!(!entries.admits("NOT_AN_RM_CLASS", "openEHR-EHR-OBSERVATION.x.v1"));
}

#[test]
fn a_slot_type_the_rm_does_not_define_admits_nothing() {
    for rm_type in ["", "NOT_AN_RM_CLASS"] {
        let unknown = slot(rm_type, &[".*"], &[]);
        assert!(!unknown.admits("CLUSTER", "openEHR-EHR-CLUSTER.device.v1"));
        assert_eq!(
            unknown.defect(),
            Some(SlotDefect::UnknownRmType(rm_type.to_owned()))
        );
    }
}

#[test]
fn a_pattern_no_engine_compiles_fails_closed() {
    let include = slot("CLUSTER", &["("], &[]);
    assert!(!include.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert_eq!(
        include.defect(),
        Some(SlotDefect::UnreadablePattern("(".to_owned()))
    );
    let beside = slot("CLUSTER", &["(", r"openEHR-EHR-CLUSTER\.address\.v1"], &[]);
    assert!(
        beside.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"),
        "a readable include still admits what it matches"
    );
    let exclude = slot("CLUSTER", &[], &["("]);
    assert!(!exclude.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert_eq!(
        exclude.defect(),
        Some(SlotDefect::UnreadablePattern("(".to_owned()))
    );
    assert_eq!(slot("CLUSTER", &[".*"], &[]).defect(), None);
}

fn ids_slot(includes: &[&str], excludes: &[&str]) -> WebTemplateArchetypeSlot {
    let ids = |list: &[&str]| -> Vec<SlotAssertion> {
        if list.is_empty() {
            Vec::new()
        } else {
            vec![SlotAssertion::Ids(
                list.iter().map(|&id| id.to_owned()).collect(),
            )]
        }
    };
    WebTemplateArchetypeSlot {
        rm_type: "CLUSTER".to_owned(),
        min: 0,
        max: -1,
        includes: ids(includes),
        excludes: ids(excludes),
        semantics: SlotSemantics::Adl14,
    }
}

#[test]
fn a_literal_id_include_admits_that_id_only() {
    let address = ids_slot(&["openEHR-EHR-CLUSTER.address.v1"], &[]);
    assert!(address.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert!(!address.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v10"));
    assert!(!address.admits("CLUSTER", "openEHR-EHR-CLUSTER.device.v1"));
    assert_eq!(address.defect(), None);
}

#[test]
fn a_literal_id_exclude_refuses_that_id() {
    let no_device = ids_slot(&[], &["openEHR-EHR-CLUSTER.device.v1"]);
    assert!(!no_device.admits("CLUSTER", "openEHR-EHR-CLUSTER.device.v1"));
    assert!(no_device.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert_eq!(no_device.defect(), None);
}

#[test]
fn an_assertion_of_another_form_fails_closed() {
    let other = || SlotAssertion::Unsupported(Some("short_concept_name matches {/x/}".to_owned()));
    let mut include = slot("CLUSTER", &[], &[]);
    include.includes.push(other());
    assert!(!include.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert_eq!(
        include.defect(),
        Some(SlotDefect::UnsupportedAssertion(Some(
            "short_concept_name matches {/x/}".to_owned()
        )))
    );
    let mut exclude = slot("CLUSTER", &[], &[]);
    exclude.excludes.push(other());
    assert!(!exclude.admits("CLUSTER", "openEHR-EHR-CLUSTER.address.v1"));
    assert!(exclude.defect().is_some());
}

/// The vendored IDCR problem list's `at0002` include, as written.
const IDCR_PROBLEM_INCLUDE: &str =
    r"<pattern>openEHR-EHR-EVALUATION\.problem_diagnosis(-[a-zA-Z0-9_]+)*\.v1</pattern>";
const PROBLEM: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// The web template of the vendored IDCR problem list with edits to its XML.
fn idcr_edited(edits: &[(&str, &str)]) -> WebTemplateNode {
    let path = crate::common::service_corpus_dir().join("knowledge/IDCR Problem List.v1.opt");
    let mut xml = std::fs::read_to_string(&path).expect("read the IDCR corpus OPT");
    for (from, to) in edits {
        assert!(xml.contains(from), "the IDCR OPT carries {from:?}");
        xml = xml.replacen(from, to, 1);
    }
    let opt = opt14::from_xml(&xml).expect("the edited OPT parses");
    build_web_template(&opt)
        .expect("the edited OPT builds")
        .tree
}

fn find_slot_where<'a>(
    node: &'a WebTemplateNode,
    pick: &dyn Fn(&WebTemplateArchetypeSlot) -> bool,
) -> Option<&'a WebTemplateArchetypeSlot> {
    node.closed_attributes
        .iter()
        .flat_map(|attribute| &attribute.slots)
        .find(|slot| pick(slot))
        .or_else(|| {
            node.children
                .iter()
                .find_map(|child| find_slot_where(child, pick))
        })
}

#[test]
fn loading_keeps_a_literal_id_include() {
    let list = format!("<list>{PROBLEM}</list>");
    let tree = idcr_edited(&[(IDCR_PROBLEM_INCLUDE, &list)]);
    let literal = SlotAssertion::Ids(vec![PROBLEM.to_owned()]);
    let slot = find_slot_where(&tree, &|slot| slot.includes == [literal.clone()])
        .expect("the literal-id include is kept");
    assert!(slot.admits("EVALUATION", PROBLEM));
    assert!(!slot.admits(
        "EVALUATION",
        "openEHR-EHR-EVALUATION.problem_diagnosis-x.v1"
    ));
    assert!(!slot.admits(
        "EVALUATION",
        "openEHR-EHR-EVALUATION.adverse_reaction_risk.v1"
    ));
}

#[test]
fn loading_keeps_a_literal_id_exclude() {
    let list = format!("<list>{PROBLEM}</list>");
    let tree = idcr_edited(&[
        (
            "<includes>\n          <expression",
            "<excludes>\n          <expression",
        ),
        (IDCR_PROBLEM_INCLUDE, &list),
        (
            "</includes>\n      </children>",
            "</excludes>\n      </children>",
        ),
    ]);
    let literal = SlotAssertion::Ids(vec![PROBLEM.to_owned()]);
    let slot = find_slot_where(&tree, &|slot| slot.excludes == [literal.clone()])
        .expect("the literal-id exclude is kept");
    assert!(!slot.admits("EVALUATION", PROBLEM));
}

#[test]
fn loading_refuses_a_slot_assertion_of_another_form() {
    let FlatError::UnevaluableSlot { defect, .. } = idcr_refusal(
        "<item xsi:type=\"xsd:string\">archetype_id/value</item>",
        "<item xsi:type=\"xsd:string\">short_concept_name</item>",
    ) else {
        panic!("an assertion on another reference refuses the template as an unevaluable slot");
    };
    assert_eq!(defect, SlotDefect::UnsupportedAssertion(None));
}

/// The refusal of the vendored IDCR problem list with one edit to its XML.
fn idcr_refusal(from: &str, to: &str) -> FlatError {
    let path = crate::common::service_corpus_dir().join("knowledge/IDCR Problem List.v1.opt");
    let xml = std::fs::read_to_string(&path).expect("read the IDCR corpus OPT");
    let edited = xml.replacen(from, to, 1);
    let opt = opt14::from_xml(&edited).expect("the edited OPT parses");
    build_web_template(&opt).expect_err("the edited OPT is refused")
}

#[test]
fn loading_refuses_a_slot_pattern_no_engine_compiles() {
    let include = r"openEHR-EHR-EVALUATION\.problem_diagnosis(-[a-zA-Z0-9_]+)*\.v1";
    let FlatError::UnevaluableSlot { path, defect } = idcr_refusal(
        &format!("<pattern>{include}</pattern>"),
        "<pattern>(</pattern>",
    ) else {
        panic!("an unreadable include refuses the template as an unevaluable slot");
    };
    assert_eq!(path, "/content", "the refusal names the slot's attribute");
    assert_eq!(defect, SlotDefect::UnreadablePattern("(".to_owned()));
}

#[test]
fn loading_refuses_a_slot_type_the_rm_does_not_define() {
    let FlatError::UnevaluableSlot { defect, .. } = idcr_refusal(
        "<children xsi:type=\"ARCHETYPE_SLOT\">\n        <rm_type_name>EVALUATION</rm_type_name>",
        "<children xsi:type=\"ARCHETYPE_SLOT\">\n        <rm_type_name>NOT_AN_RM_CLASS</rm_type_name>",
    ) else {
        panic!("an unknown slot type refuses the template");
    };
    assert_eq!(
        defect,
        SlotDefect::UnknownRmType("NOT_AN_RM_CLASS".to_owned())
    );
}

/// No vendored OPT carries a slot that cannot be evaluated.
#[test]
fn every_vendored_template_has_evaluable_slots() {
    for dir in crate::common::opt_dirs() {
        for path in crate::common::opt_files(&dir) {
            let Ok(xml) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(opt) = opt14::from_xml(&xml) else {
                continue;
            };
            if let Err(e @ FlatError::UnevaluableSlot { .. }) = build_web_template(&opt) {
                panic!("{}: {e}", path.display());
            }
        }
    }
}

/// The IDCR problem list keeps the `at0002` slot of its section open to the
/// problem/diagnosis family only.
#[test]
fn the_idcr_problem_slot_admits_its_family_only() {
    let path = crate::common::service_corpus_dir().join("knowledge/IDCR Problem List.v1.opt");
    let xml = std::fs::read_to_string(&path).expect("read the IDCR corpus OPT");
    let opt = opt14::from_xml(&xml).expect("the IDCR OPT parses");
    let wt = build_web_template(&opt).expect("build the IDCR web template");
    let pattern = r"openEHR-EHR-EVALUATION\.problem_diagnosis(-[a-zA-Z0-9_]+)*\.v1";
    let problem = find_slot(&wt.tree, pattern).expect("the problem/diagnosis slot");
    assert!(problem.admits("EVALUATION", "openEHR-EHR-EVALUATION.problem_diagnosis.v1"));
    assert!(problem.admits(
        "EVALUATION",
        "openEHR-EHR-EVALUATION.problem_diagnosis-xx.v1"
    ));
    assert!(!problem.admits(
        "EVALUATION",
        "openEHR-EHR-EVALUATION.adverse_reaction_risk.v1"
    ));
    assert!(!problem.admits("CLUSTER", "openEHR-EHR-EVALUATION.problem_diagnosis.v1"));
}

fn find_slot<'a>(node: &'a WebTemplateNode, include: &str) -> Option<&'a WebTemplateArchetypeSlot> {
    node.closed_attributes
        .iter()
        .flat_map(|attribute| &attribute.slots)
        .find(|slot| {
            slot.includes
                .iter()
                .any(|p| *p == SlotAssertion::Pattern(include.to_owned()))
        })
        .or_else(|| {
            node.children
                .iter()
                .find_map(|child| find_slot(child, include))
        })
}
