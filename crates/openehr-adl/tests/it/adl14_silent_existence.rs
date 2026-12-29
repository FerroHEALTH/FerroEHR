// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an ADL 1.4 archetype that states no `existence` means, read off the CKM
//! pack, which holds each archetype as ADL 1.4 and as AM 1.4 XML.
//!
//! `ADL1.4/master05-cadl.adoc` §Existence gives `{1..1}` as the default. The AM
//! 1.4 XML has to state every existence (`Archetype.xsd` `C_ATTRIBUTE`), and it
//! writes the reference model's, which a commit against an operational template
//! is held to as well. `openehr-adl` states nothing, so an ADL 2 reader takes
//! the reference model's too.

#![allow(
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use openehr_adl::adl14::convert::{ConvertConfig, parse_and_convert};
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_its::opt14::types::{Archetype as Published, CAttribute, CObject as PublishedObject};
use openehr_rm::v1_2::model;

/// One attribute an archetype constrains.
struct Silent {
    class: String,
    attribute: String,
}

/// The attributes of `archetype` whose existence is not stated, by path.
fn silent_attributes(archetype: &Archetype) -> BTreeMap<String, Silent> {
    let mut out = BTreeMap::new();
    let definition = match archetype {
        Archetype::AuthoredArchetype(authored) => match authored.as_ref() {
            AuthoredArchetype::AuthoredArchetype(a) => &a.definition,
            AuthoredArchetype::Template(t) => &t.definition,
            AuthoredArchetype::OperationalTemplate(o) => &o.definition,
        },
        Archetype::TemplateOverlay(_) => return out,
    };
    collect(definition, "", &mut out);
    out
}

fn collect(node: &CComplexObject, path: &str, out: &mut BTreeMap<String, Silent>) {
    let (class, attributes) = match node {
        CComplexObject::CComplexObject(d) => (&d.rm_type_name, &d.attributes),
        CComplexObject::CArchetypeRoot(r) => (&r.rm_type_name, &r.attributes),
    };
    for attribute in attributes.iter().flatten() {
        let here = format!("{path}/{}", attribute.rm_attribute_name);
        if attribute.existence.is_none() {
            out.insert(
                here.clone(),
                Silent {
                    class: class.clone(),
                    attribute: attribute.rm_attribute_name.clone(),
                },
            );
        }
        for (index, child) in attribute.children.iter().flatten().enumerate() {
            if let CObject::CComplexObject(complex) = child {
                collect(complex, &format!("{here}[{index}]"), out);
            }
        }
    }
}

/// The least existence `attributes` state, by the paths of [`collect`].
fn published(attributes: &[CAttribute], path: &str, out: &mut BTreeMap<String, i32>) {
    for attribute in attributes {
        let (name, existence, children) = match attribute {
            CAttribute::CSingleAttribute(a) => (&a.rm_attribute_name, &a.existence, &a.children),
            CAttribute::CMultipleAttribute(a) => (&a.rm_attribute_name, &a.existence, &a.children),
        };
        let here = format!("{path}/{name}");
        out.insert(here.clone(), existence.lower.unwrap_or(0));
        for (index, child) in children.iter().enumerate() {
            if let PublishedObject::CComplexObject(node) = child {
                published(&node.attributes, &format!("{here}[{index}]"), out);
            }
        }
    }
}

/// The ADL 1.4 files of the CKM pack, each with its XML.
fn pack() -> Vec<(PathBuf, PathBuf)> {
    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/archetypes/ckm");
    let dir = pack.join("adl14");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|x| x == "adl"))
        .map(|path| {
            let name = path.with_extension("xml");
            let name = name.file_name().unwrap_or_default();
            let twin = pack.join("xml").join(name);
            (path, twin)
        })
        .collect();
    files.sort();
    files
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[test]
fn a_silent_existence_is_the_reference_models_in_every_published_archetype() {
    let (mut archetypes, mut silent_on_optional, mut compared) = (0, 0, 0);
    let mut by_attribute: BTreeMap<String, usize> = BTreeMap::new();
    let mut differing = Vec::new();
    for (adl, xml) in pack() {
        // What the parser or the XML codec refuses is pinned by the pack's own gates.
        let Ok(archetype) = parse_artefact(&read(&adl), Dialect::Adl14) else {
            continue;
        };
        let Ok(twin) = openehr_its::xml::runtime::from_xml::<Published>(&read(&xml)) else {
            continue;
        };
        archetypes += 1;
        let mut stated = BTreeMap::new();
        published(&twin.definition.attributes, "", &mut stated);
        let mut names: Vec<String> = Vec::new();
        for (path, silent) in silent_attributes(&archetype) {
            let Some(declared) = model::attribute(&silent.class, &silent.attribute) else {
                continue;
            };
            let attribute = format!("{}.{}", silent.class, silent.attribute);
            if !declared.is_mandatory && !names.contains(&attribute) {
                names.push(attribute.clone());
            }
            let Some(least) = stated.get(&path) else {
                continue;
            };
            compared += 1;
            if (*least >= 1) != declared.is_mandatory {
                differing.push(attribute);
            }
        }
        silent_on_optional += usize::from(!names.is_empty());
        for name in names {
            *by_attribute.entry(name).or_default() += 1;
        }
    }
    println!(
        "{archetypes} archetypes, {silent_on_optional} silent on an attribute the reference \
         model makes optional, {compared} silences compared, {} published otherwise",
        differing.len()
    );
    for (name, count) in &by_attribute {
        println!("  {name}: {count}");
    }
    let mut others: BTreeMap<String, usize> = BTreeMap::new();
    for name in differing {
        *others.entry(name).or_default() += 1;
    }
    assert!(archetypes > 1200, "{archetypes} archetypes");
    assert!(silent_on_optional > 1000, "{silent_on_optional} silent");
    assert!(compared > 10_000, "{compared} compared");
    assert_eq!(others, BTreeMap::new(), "published otherwise");
}

/// The conversion to ADL 2 leaves a silence a silence, as an archetype held
/// unconverted does.
#[test]
fn the_conversion_states_no_existence_an_archetype_leaves_out() {
    let source = "openEHR-EHR-INSTRUCTION.medication_order.v3.adl";
    let path = pack()
        .into_iter()
        .map(|(adl, _)| adl)
        .find(|adl| adl.ends_with(source))
        .unwrap_or_else(|| panic!("the pack holds {source}"));
    let source = read(&path);
    let held = parse_artefact(&source, Dialect::Adl14).unwrap_or_else(|e| panic!("parse: {e:?}"));
    let converted = parse_and_convert(
        &source,
        &ConvertConfig::default(),
        &mut ConversionLog::default(),
    )
    .unwrap_or_else(|e| panic!("convert: {e}"));
    for archetype in [held, converted] {
        let silent = silent_attributes(&archetype);
        for attribute in ["/activities", "/protocol"] {
            assert!(silent.contains_key(attribute), "{attribute} is stated");
        }
    }
}
