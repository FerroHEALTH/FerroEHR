// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An OPT2 over an ADL 1.4 archetype as published states the occurrences ADL 1.4
//! leaves to its default (`ADL1.4/master05-cadl.adoc` §Occurrences: "The default
//! occurrences, if none is mentioned, is `{1..1}`"), for every CKM archetype.

#![allow(
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use std::path::Path;

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;

/// Adds to `silent` the path of each container child under `node` that states no
/// occurrences, and returns how many container children there are.
fn container_children(node: &CComplexObject, path: &str, silent: &mut Vec<String>) -> usize {
    let attributes = match node {
        CComplexObject::CComplexObject(d) => d.attributes.as_deref(),
        CComplexObject::CArchetypeRoot(r) => r.attributes.as_deref(),
    };
    let mut count = 0;
    for attribute in attributes.unwrap_or_default() {
        for child in attribute.children.as_deref().unwrap_or_default() {
            let (id, stated) = match child {
                CObject::CComplexObject(CComplexObject::CComplexObject(d)) => {
                    (&d.node_id, d.occurrences.is_some())
                }
                CObject::CComplexObject(CComplexObject::CArchetypeRoot(r)) => {
                    (&r.node_id, r.occurrences.is_some())
                }
                CObject::ArchetypeSlot(s) => (&s.node_id, s.occurrences.is_some()),
                _ => continue,
            };
            let here = format!("{path}/{}[{id}]", attribute.rm_attribute_name);
            if attribute.cardinality.is_some() {
                count += 1;
                if !stated {
                    silent.push(here.clone());
                }
            }
            if let CObject::CComplexObject(complex) = child {
                count += container_children(complex, &here, silent);
            }
        }
    }
    count
}

#[test]
fn an_opt_over_a_published_14_archetype_states_every_default_occurrences() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/archetypes/ckm/adl14");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|x| x == "adl"))
        .collect();
    files.sort();
    let (mut built, mut children, mut silent) = (0, 0, Vec::new());
    for file in files {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let source = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("read {name}: {e}"));
        // An archetype the 1.4 parser refuses is pinned by the CKM pack's own gate.
        let Ok(archetype) = parse_artefact(&source, Dialect::Adl14) else {
            continue;
        };
        let Ok(opt) = create_opt(&archetype, &ArchetypeRepository::default()) else {
            continue;
        };
        built += 1;
        let mut found = Vec::new();
        children += container_children(&opt.template.definition, "", &mut found);
        silent.extend(found.into_iter().map(|path| format!("{name}: {path}")));
    }
    assert!(built > 500, "{built} archetypes");
    assert!(children > 5000, "{children} container children");
    assert!(
        silent.is_empty(),
        "{} silent:\n{}",
        silent.len(),
        silent.join("\n")
    );
}
