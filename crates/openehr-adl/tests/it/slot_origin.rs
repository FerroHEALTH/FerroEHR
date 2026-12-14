// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An ADL 1.4 slot with a lone list enters the ADL 2 model in ADL 2's hard
//! form, the open opposite list beside it (`ADL2/master04.3-cadl_complex_types.adoc`
//! §Formal Semantics of include and exclude Constraints), so it binds as ADL 1.4
//! binds it (`ADL1.4/master05-cadl.adoc` §Archetype Slots). An ADL 2 slot is
//! held as written (#5825).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use std::path::{Path, PathBuf};

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_adl::print::print;
use openehr_adl::rules::slot_assertion_regex;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::constraint_model::archetype_slot::ArchetypeSlot;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::beom::core::assertion::Assertion;

const BIRTH_SUMMARY_14: &str = include_str!(
    "../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-EVALUATION.birth_summary.v0.adl"
);

fn slots_in(definition: &CComplexObject, out: &mut Vec<ArchetypeSlot>) {
    let CComplexObject::CComplexObject(data) = definition else {
        return;
    };
    for child in data
        .attributes
        .iter()
        .flatten()
        .flat_map(|a| a.children.iter().flatten())
    {
        match child {
            CObject::ArchetypeSlot(slot) => out.push(slot.clone()),
            CObject::CComplexObject(complex) => slots_in(complex, out),
            _ => {}
        }
    }
}

fn definition(archetype: &Archetype) -> &CComplexObject {
    match archetype {
        Archetype::AuthoredArchetype(a) => match a.as_ref() {
            AuthoredArchetype::AuthoredArchetype(d) => &d.definition,
            AuthoredArchetype::Template(t) => &t.definition,
            AuthoredArchetype::OperationalTemplate(o) => &o.definition,
        },
        Archetype::TemplateOverlay(o) => &o.definition,
    }
}

fn id_of(archetype: &Archetype) -> String {
    match archetype {
        Archetype::AuthoredArchetype(a) => match a.as_ref() {
            AuthoredArchetype::AuthoredArchetype(d) => d.archetype_id.physical_id(),
            AuthoredArchetype::Template(t) => t.archetype_id.physical_id(),
            AuthoredArchetype::OperationalTemplate(o) => o.archetype_id.physical_id(),
        },
        Archetype::TemplateOverlay(o) => panic!("not an archetype: {o:?}"),
    }
}

fn slots(archetype: &Archetype) -> Vec<ArchetypeSlot> {
    let mut out = Vec::new();
    slots_in(definition(archetype), &mut out);
    out
}

fn stated(list: Option<&[Assertion]>) -> bool {
    !list.is_none_or(<[Assertion]>::is_empty)
}

fn open(list: Option<&[Assertion]>) -> bool {
    matches!(list, Some([a]) if slot_assertion_regex(a) == Some(".*"))
}

/// The slots of `archetype` with exactly one list, open or not.
fn lone(archetype: &Archetype) -> usize {
    slots(archetype)
        .iter()
        .filter(|s| !s.is_closed && stated(s.includes.as_deref()) != stated(s.excludes.as_deref()))
        .count()
}

/// `archetype` as `repo` holds it after insertion.
fn held(archetype: Archetype) -> Archetype {
    let id = id_of(&archetype);
    let mut repo = ArchetypeRepository::default();
    repo.insert(archetype);
    repo.resolve(&id, None).expect("the held archetype").clone()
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

#[test]
fn every_ckm_14_lone_slot_list_is_held_beside_the_open_opposite_list() {
    let mut bound = 0;
    for path in corpus("../../corpus/archetypes/ckm/adl14", "adl") {
        let src = std::fs::read_to_string(&path).expect("a CKM source");
        let Ok(parsed) = parse_artefact(&src, Dialect::Adl14) else {
            continue;
        };
        let before = slots(&parsed);
        let after = slots(&held(parsed));
        assert_eq!(before.len(), after.len(), "{}", path.display());
        for (was, now) in before.iter().zip(&after) {
            match (
                stated(was.includes.as_deref()),
                stated(was.excludes.as_deref()),
            ) {
                (true, false) if !was.is_closed => {
                    assert_eq!(now.includes, was.includes, "{}", path.display());
                    assert!(open(now.excludes.as_deref()), "{}: {now:?}", path.display());
                    bound += 1;
                }
                (false, true) if !was.is_closed => {
                    assert_eq!(now.excludes, was.excludes, "{}", path.display());
                    assert!(open(now.includes.as_deref()), "{}: {now:?}", path.display());
                    bound += 1;
                }
                _ => assert_eq!(
                    now,
                    was,
                    "{}: a paired or empty slot is held as written",
                    path.display()
                ),
            }
        }
    }
    assert!(bound >= 2000, "only {bound} CKM 1.4 lone lists bound");
}

#[test]
fn every_adl_2_slot_is_held_as_written() {
    let mut lone_seen = 0;
    for path in corpus("../../corpus/archetypes/adl2/ckm-2013-12-09", "adls") {
        let src = std::fs::read_to_string(&path).expect("an ADL 2 source");
        let Ok(parsed) = parse_artefact(&src, Dialect::Adl2) else {
            continue;
        };
        let before = slots(&parsed);
        lone_seen += lone(&parsed);
        assert_eq!(slots(&held(parsed)), before, "{}", path.display());
    }
    assert!(lone_seen >= 100, "only {lone_seen} ADL 2 lone lists seen");
}

#[test]
fn the_opt2_of_a_14_archetype_prints_its_lone_include_with_the_open_exclude() {
    let root = parse_artefact(BIRTH_SUMMARY_14, Dialect::Adl14).expect("the CKM source parses");
    let opt = create_opt(&root, &ArchetypeRepository::default()).expect("create_opt");
    let printed = print(&Archetype::AuthoredArchetype(Box::new(
        AuthoredArchetype::OperationalTemplate(Box::new(opt.template)),
    )))
    .expect("print the OPT2");
    let at = printed
        .find("allow_archetype CLUSTER[at0005]")
        .expect("the place-of-birth slot");
    let rest = printed.get(at + 1..).unwrap_or_default();
    let end = rest.find("allow_archetype").unwrap_or(rest.len());
    let block = rest.get(..end).unwrap_or_default();
    assert!(block.contains("include"), "{block}");
    assert!(block.contains("exclude"), "{block}");
    assert!(
        block.contains("archetype_id/value matches {/.*/}"),
        "{block}"
    );
}
