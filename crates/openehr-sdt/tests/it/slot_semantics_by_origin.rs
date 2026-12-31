// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A slot in an OPT2 keeps the semantics of the language its defining
//! archetype was written in (#5825).
//!
//! ADL 1.4 binds a lone `include` or `exclude` list (`ADL1.4/master05-cadl.adoc`
//! §Archetype Slots); ADL 2 reads one as a recommendation and binds a
//! substantive list beside an open one (`ADL2/master04.3-cadl_complex_types.adoc`
//! §Formal Semantics of include and exclude Constraints). A 1.4 slot enters the
//! ADL 2 model with the open opposite list, so the Web Template of an OPT2 reads
//! every slot by the ADL 2 rule and a 1.4-origin slot still binds.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests \
              scoping does not reach"
)]

use std::path::{Path, PathBuf};

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::constraint::{
    SlotAssertion, SlotSemantics, WebTemplateArchetypeSlot,
};
use openehr_sdt::flat::webtemplate::model::WebTemplateNode;

const BIRTH_SUMMARY_14: &str = include_str!(
    "../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-EVALUATION.birth_summary.v0.adl"
);
const ADDRESS: &str = "openEHR-EHR-CLUSTER.address.v1";
const DEVICE: &str = "openEHR-EHR-CLUSTER.device.v1";

/// Every slot of the Web Template built from the OPT2 of `root` over `repo`.
fn slots(root: &Archetype, repo: &ArchetypeRepository) -> Vec<WebTemplateArchetypeSlot> {
    let opt = create_opt(root, repo).unwrap_or_else(|e| panic!("create_opt: {e}"));
    let wt = build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .unwrap_or_else(|e| panic!("web template: {e}"));
    let mut out = Vec::new();
    collect(&wt.tree, &mut out);
    out
}

fn collect(node: &WebTemplateNode, out: &mut Vec<WebTemplateArchetypeSlot>) {
    for attribute in &node.closed_attributes {
        out.extend(attribute.slots.iter().cloned());
    }
    for child in node.children.iter().chain(&node.alternatives) {
        collect(child, out);
    }
}

/// The birth summary's structured place-of-birth slot (`at0005`), found by its
/// `address` include.
fn place_of_birth(slots: &[WebTemplateArchetypeSlot]) -> &WebTemplateArchetypeSlot {
    slots
        .iter()
        .find(|slot| {
            slot.includes
                .iter()
                .any(|a| matches!(a, SlotAssertion::Pattern(p) if p.contains("address")))
        })
        .expect("the place-of-birth slot")
}

fn parse(src: &str, dialect: Dialect) -> Archetype {
    parse_artefact(src, dialect).unwrap_or_else(|e| panic!("parse: {e:?}"))
}

#[test]
fn a_14_root_keeps_its_lone_include_binding() {
    let slots = slots(
        &parse(BIRTH_SUMMARY_14, Dialect::Adl14),
        &ArchetypeRepository::default(),
    );
    let slot = place_of_birth(&slots);
    assert_eq!(slot.semantics, SlotSemantics::Adl2);
    assert!(
        matches!(slot.excludes.as_slice(), [SlotAssertion::Pattern(p)] if p.trim_matches('/') == ".*"),
        "the 1.4 include gained the open exclude: {slot:?}"
    );
    assert!(slot.admits("CLUSTER", ADDRESS));
    assert!(!slot.admits("CLUSTER", DEVICE));
}

/// An ADL 2 template over the CKM 1.4 birth summary, constraining nothing.
const TEMPLATE_OVER_14: &str = "\
template (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-EVALUATION.t_birth_summary.v1.0.0

specialize
    openEHR-EHR-EVALUATION.birth_summary.v0.0.1-alpha

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    EVALUATION[at0000.1]

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Templated birth summary\">
                description = <\"A template over the CKM birth summary\">
            >
        >
    >
";

/// An ADL 2 archetype over the CKM 1.4 birth summary that restates the
/// place-of-birth slot with a lone include of its own.
const RESTATED_OVER_14: &str = "\
archetype (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-EVALUATION.birth_summary-restated.v1.0.0

specialize
    openEHR-EHR-EVALUATION.birth_summary.v0.0.1-alpha

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    EVALUATION[at0000.1] matches {
        /data[at0001]/items matches {
            allow_archetype CLUSTER[at0005] matches {
                include
                    archetype_id/value matches {/openEHR-EHR-CLUSTER\\.address(-[a-zA-Z0-9_]+)*\\.v1/}
            }
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Restated birth summary\">
                description = <\"The birth summary with its place of birth restated\">
            >
        >
    >
";

fn birth_summary_repository() -> ArchetypeRepository {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse(BIRTH_SUMMARY_14, Dialect::Adl14));
    repo
}

#[test]
fn a_14_slot_inherited_by_an_adl_2_template_stays_binding() {
    let slots = slots(
        &parse(TEMPLATE_OVER_14, Dialect::Adl2),
        &birth_summary_repository(),
    );
    let slot = place_of_birth(&slots);
    assert!(slot.admits("CLUSTER", ADDRESS));
    assert!(!slot.admits("CLUSTER", DEVICE));
}

#[test]
fn an_adl_2_child_restating_a_14_slot_with_a_lone_include_gets_a_recommendation() {
    let slots = slots(
        &parse(RESTATED_OVER_14, Dialect::Adl2),
        &birth_summary_repository(),
    );
    let slot = place_of_birth(&slots);
    assert!(slot.excludes.is_empty(), "{slot:?}");
    assert!(slot.admits("CLUSTER", ADDRESS));
    assert!(slot.admits("CLUSTER", DEVICE));
}

/// An ADL 2 composition with a lone-include slot (`id2`) and the same include
/// beside an open exclude (`id3`).
const ADL2_SLOTS: &str = r#"archetype (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.slot_origin_probe.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <"unmanaged">

definition
    COMPOSITION[id1] matches {
        content cardinality matches {0..*; unordered} matches {
            allow_archetype OBSERVATION[id2] matches {
                include
                    archetype_id/value matches {/openEHR-EHR-OBSERVATION\.alpha\.v1/}
            }
            allow_archetype OBSERVATION[id3] matches {
                include
                    archetype_id/value matches {/openEHR-EHR-OBSERVATION\.alpha\.v1/}
                exclude
                    archetype_id/value matches {/.*/}
            }
        }
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <text = <"Slot origin probe">; description = <"A composition with two slots">>
            ["id2"] = <text = <"Recommended">; description = <"A lone include">>
            ["id3"] = <text = <"Binding">; description = <"An include beside an open exclude">>
        >
    >
"#;

#[test]
fn an_adl_2_lone_include_recommends_and_a_paired_include_binds() {
    let slots = slots(
        &parse(ADL2_SLOTS, Dialect::Adl2),
        &ArchetypeRepository::default(),
    );
    let (lone, paired): (Vec<_>, Vec<_>) = slots.iter().partition(|s| s.excludes.is_empty());
    let [lone] = lone.as_slice() else {
        panic!("one lone slot: {slots:?}");
    };
    let [paired] = paired.as_slice() else {
        panic!("one paired slot: {slots:?}");
    };
    let beta = "openEHR-EHR-OBSERVATION.beta.v1";
    assert!(lone.admits("OBSERVATION", beta));
    assert!(paired.admits("OBSERVATION", "openEHR-EHR-OBSERVATION.alpha.v1"));
    assert!(!paired.admits("OBSERVATION", beta));
}

/// An archetype id of `rm_type` that no slot pattern of the corpora names.
fn stranger(rm_type: &str) -> String {
    format!("zz-ZZZ-{rm_type}.slot_origin_stranger.v99")
}

fn files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            files(&path, extension, out);
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
}

fn corpus(relative: &str, extension: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(relative),
        extension,
        &mut out,
    );
    out.sort();
    out
}

/// Whether the slot names a set of archetypes: a substantive include list.
fn substantive_include(slot: &WebTemplateArchetypeSlot) -> bool {
    !slot.includes.is_empty()
        && !slot
            .includes
            .iter()
            .any(|a| matches!(a, SlotAssertion::Pattern(p) if matches!(p.trim_matches('/'), ".*" | ".+")))
}

/// Every slot of an OPT2 built from a CKM 1.4 archetype gives the verdict the
/// 1.4 rule gives, read by the ADL 2 rule, and most refuse a stranger.
#[test]
fn every_ckm_14_slot_keeps_its_14_verdict_in_an_opt2() {
    let (mut judged, mut refused) = (0, 0);
    for path in corpus("../../corpus/archetypes/ckm/adl14", "adl") {
        let src = std::fs::read_to_string(&path).expect("a CKM source");
        let Ok(root) = parse_artefact(&src, Dialect::Adl14) else {
            continue;
        };
        let Ok(opt) = create_opt(&root, &ArchetypeRepository::default()) else {
            continue;
        };
        let Ok(wt) = build_web_template_v2_4(
            &opt.template,
            &opt.prohibited_attributes,
            MAX_TEMPLATE_BYTES,
        ) else {
            continue;
        };
        let mut found = Vec::new();
        collect(&wt.tree, &mut found);
        for slot in &found {
            let stranger = stranger(&slot.rm_type);
            let as_14 = WebTemplateArchetypeSlot {
                semantics: SlotSemantics::Adl14,
                ..slot.clone()
            };
            let verdict = slot.admits(&slot.rm_type, &stranger);
            assert_eq!(
                verdict,
                as_14.admits(&slot.rm_type, &stranger),
                "{}: the ADL 2 reading departs from the 1.4 one: {slot:?}",
                path.display()
            );
            judged += 1;
            refused += usize::from(!verdict);
        }
    }
    assert!(judged >= 2000, "only {judged} CKM 1.4 slots judged");
    assert!(
        refused >= 1500,
        "only {refused} CKM 1.4 slots refused a stranger"
    );
}

#[test]
fn every_adl_2_lone_include_recommends_and_every_paired_include_binds() {
    let (mut lone, mut paired) = (0, 0);
    for path in corpus("../../corpus/archetypes/adl2/ckm-2013-12-09", "adls") {
        let src = std::fs::read_to_string(&path).expect("an ADL 2 source");
        let Ok(root) = parse_artefact(&src, Dialect::Adl2) else {
            continue;
        };
        let Ok(opt) = create_opt(&root, &ArchetypeRepository::default()) else {
            continue;
        };
        let Ok(wt) = build_web_template_v2_4(
            &opt.template,
            &opt.prohibited_attributes,
            MAX_TEMPLATE_BYTES,
        ) else {
            continue;
        };
        let mut found = Vec::new();
        collect(&wt.tree, &mut found);
        for slot in found.iter().filter(|s| substantive_include(s)) {
            let admitted = slot.admits(&slot.rm_type, &stranger(&slot.rm_type));
            if slot.excludes.is_empty() {
                assert!(
                    admitted,
                    "{}: a lone include recommends: {slot:?}",
                    path.display()
                );
                lone += 1;
            } else if slot
                .excludes
                .iter()
                .all(|a| matches!(a, SlotAssertion::Pattern(p) if p.trim_matches('/') == ".*"))
            {
                assert!(
                    !admitted,
                    "{}: a paired include binds: {slot:?}",
                    path.display()
                );
                paired += 1;
            }
        }
    }
    assert!(lone >= 100, "only {lone} lone ADL 2 includes judged");
    assert!(paired >= 50, "only {paired} paired ADL 2 includes judged");
}
