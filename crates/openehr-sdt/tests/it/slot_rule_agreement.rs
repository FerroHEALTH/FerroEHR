// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The OPT 1.4 writer and the composition validator admit the same fillers
//! into one 1.4 slot, since both decide by `openehr_its::adl14_slot::admits`.
//!
//! The slot is the CKM birth summary's place-of-birth `CLUSTER` slot with its
//! assertions replaced per case; the writer's verdict is whether it builds a
//! template that fills the slot, the validator's is the Web Template slot of
//! the template the writer builds with the slot left open.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests \
              scoping does not reach"
)]

use std::path::Path;

use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_base::v1_3::base_types::terminology::code_phrase::CodePhrase;
use openehr_its::opt14::types::{Archetype, ArchetypeSlot, CAttribute, CObject};
use openehr_its::opt14_writer::{
    ArchetypeLibrary, ArchetypeUse, SlotFill, TemplateDefinition, WriteError, build,
};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::constraint::{SlotAssertion, WebTemplateArchetypeSlot};
use openehr_sdt::flat::webtemplate::model::WebTemplateNode;

const BIRTH_SUMMARY: &str = "openEHR-EHR-EVALUATION.birth_summary.v0";
const ADDRESS: &str = "openEHR-EHR-CLUSTER.address.v1";
const DEVICE: &str = "openEHR-EHR-CLUSTER.device.v1";
const SLOT_NODE: &str = "at0005";
const SLOT_PATH: &str = "/data[at0001]/items[at0005]";
const ADDRESS_PATTERN: &str = r"openEHR-EHR-CLUSTER\.address\.v1";
const DEVICE_PATTERN: &str = r"openEHR-EHR-CLUSTER\.device\.v1";

fn ckm_archetype(id: &str) -> Archetype {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/archetypes/ckm/xml")
        .join(format!("{id}.xml"));
    let xml =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    openehr_its::xml::runtime::from_xml(&xml).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn assertion(tag: &str, pattern: &str) -> String {
    format!(
        "<{tag}><expression xsi:type=\"EXPR_BINARY_OPERATOR\"><type>Boolean</type>\
         <operator>2007</operator><precedence_overridden>false</precedence_overridden>\
         <left_operand xsi:type=\"EXPR_LEAF\"><type>String</type>\
         <item xsi:type=\"xsd:string\">archetype_id/value</item>\
         <reference_type>attribute</reference_type></left_operand>\
         <right_operand xsi:type=\"EXPR_LEAF\"><type>C_STRING</type>\
         <item xsi:type=\"C_STRING\"><pattern>{pattern}</pattern></item>\
         <reference_type>constraint</reference_type></right_operand></expression></{tag}>"
    )
}

fn slot(includes: &[&str], excludes: &[&str]) -> ArchetypeSlot {
    let xml = format!(
        "<children xmlns=\"http://schemas.openehr.org/v1\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:type=\"ARCHETYPE_SLOT\">\
         <rm_type_name>CLUSTER</rm_type_name><occurrences><lower_included>true</lower_included>\
         <lower_unbounded>false</lower_unbounded><upper_unbounded>true</upper_unbounded>\
         <lower>0</lower></occurrences><node_id>{SLOT_NODE}</node_id>{}{}</children>",
        includes
            .iter()
            .map(|p| assertion("includes", p))
            .collect::<String>(),
        excludes
            .iter()
            .map(|p| assertion("excludes", p))
            .collect::<String>()
    );
    openehr_its::xml::runtime::from_xml(&xml).expect("a well-formed slot")
}

fn replace_slot(attributes: &mut [CAttribute], replacement: &ArchetypeSlot) {
    for attribute in attributes {
        let children = match attribute {
            CAttribute::CMultipleAttribute(a) => &mut a.children,
            CAttribute::CSingleAttribute(a) => &mut a.children,
        };
        for child in children.iter_mut() {
            match child {
                CObject::ArchetypeSlot(s) if s.node_id == SLOT_NODE => {
                    *child = CObject::ArchetypeSlot(replacement.clone());
                }
                CObject::CComplexObject(o) => replace_slot(&mut o.attributes, replacement),
                _ => {}
            }
        }
    }
}

fn library(includes: &[&str], excludes: &[&str]) -> ArchetypeLibrary {
    let mut root = ckm_archetype(BIRTH_SUMMARY);
    replace_slot(&mut root.definition.attributes, &slot(includes, excludes));
    [root, ckm_archetype(ADDRESS), ckm_archetype(DEVICE)]
        .into_iter()
        .collect()
}

fn archetype_use(id: &str) -> ArchetypeUse {
    ArchetypeUse::new(ArchetypeId {
        value: id.to_owned(),
    })
}

fn template(root: ArchetypeUse) -> TemplateDefinition {
    TemplateDefinition {
        template_id: TemplateId {
            value: "Slot rule".to_owned(),
        },
        concept: "Slot rule".to_owned(),
        language: CodePhrase {
            terminology_id: TerminologyId {
                value: "ISO_639-1".to_owned(),
            },
            code_string: "en".to_owned(),
            preferred_term: None,
        },
        description: None,
        uid: None,
        root,
    }
}

fn writer_admits(library: &ArchetypeLibrary, filler: &str) -> bool {
    let mut root = archetype_use(BIRTH_SUMMARY);
    root.fills.push(SlotFill {
        path: SLOT_PATH.to_owned(),
        occurrences: None,
        filler: archetype_use(filler),
    });
    match build(&template(root), library) {
        Ok(_) => true,
        Err(WriteError::SlotRefusesFiller { .. }) => false,
        Err(other) => panic!("the writer fails for another reason: {other}"),
    }
}

fn find_slot<'a>(
    node: &'a WebTemplateNode,
    includes: &[SlotAssertion],
    excludes: &[SlotAssertion],
) -> Option<&'a WebTemplateArchetypeSlot> {
    node.closed_attributes
        .iter()
        .flat_map(|attribute| &attribute.slots)
        .find(|slot| slot.includes == includes && slot.excludes == excludes)
        .or_else(|| {
            node.children
                .iter()
                .find_map(|child| find_slot(child, includes, excludes))
        })
}

fn validator_admits(
    library: &ArchetypeLibrary,
    includes: &[&str],
    excludes: &[&str],
    filler: &str,
) -> bool {
    let opt = build(&template(archetype_use(BIRTH_SUMMARY)), library)
        .expect("the template with the slot open builds");
    let web_template = build_web_template(&opt).expect("the Web Template builds");
    let patterns = |list: &[&str]| -> Vec<SlotAssertion> {
        list.iter()
            .map(|p| SlotAssertion::Pattern((*p).to_owned()))
            .collect()
    };
    find_slot(&web_template.tree, &patterns(includes), &patterns(excludes))
        .expect("the Web Template keeps the slot")
        .admits("CLUSTER", filler)
}

/// One case: its name, the include and exclude patterns, and whether the
/// slot admits the address and the device.
type Case = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    bool,
    bool,
);

const CASES: &[Case] = &[
    ("lone include", &[ADDRESS_PATTERN], &[], true, false),
    ("lone exclude", &[], &[ADDRESS_PATTERN], false, true),
    (
        "include with open exclude",
        &[ADDRESS_PATTERN],
        &[".*"],
        true,
        false,
    ),
    (
        "open include with exclude",
        &[".*"],
        &[ADDRESS_PATTERN],
        false,
        true,
    ),
    (
        "two substantive lists",
        &[ADDRESS_PATTERN],
        &[DEVICE_PATTERN],
        true,
        false,
    ),
];

#[test]
fn the_writer_and_the_validator_admit_the_same_fillers() {
    for &(case, includes, excludes, address, device) in CASES {
        let library = library(includes, excludes);
        for (filler, expected) in [(ADDRESS, address), (DEVICE, device)] {
            let written = writer_admits(&library, filler);
            let validated = validator_admits(&library, includes, excludes, filler);
            assert_eq!(written, expected, "{case}: the writer on {filler}");
            assert_eq!(validated, expected, "{case}: the validator on {filler}");
        }
    }
}
