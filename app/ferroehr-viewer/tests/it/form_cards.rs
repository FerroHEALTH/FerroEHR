// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The cards of a form: one per entry under its sections (RM 1.2.0 `ehr`,
//! `SECTION` and `ENTRY`), over the fields, the order and the keys the
//! template gives, and every refusal of a posted form at once.

#![expect(
    clippy::panic_in_result_fn,
    reason = "an assertion states a case and a Result carries what the case needs"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use app::cdr::compose::FlatDocument;
use app::preferences::Locale;
use app::views::form::Form;
use app::views::form::cards::Group;
use app::views::form::refusal::{Refusal, Unwritten};
use openehr_sdt::flat::form::form_fields;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};

/// The operational templates of the corpus folder `folder`, in name order.
fn templates(folder: &str) -> Result<Vec<PathBuf>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/templates")
        .join(folder);
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ending| ending == "opt") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn web_template(path: &Path) -> Result<WebTemplate> {
    let opt = openehr_its::opt14::from_xml(&std::fs::read_to_string(path)?)?;
    Ok(build_web_template(&opt)?)
}

/// The International Patient Summary of the CKM.
fn patient_summary() -> Result<WebTemplate> {
    let files = templates("ckm")?;
    let path = files
        .iter()
        .find(|path| path.ends_with("international-patient-summary.opt"))
        .context("the template")?;
    web_template(path)
}

/// The FLAT keys of the fields a form of `wt` asks, in the template's order,
/// read from the template alone: every field outside the attributes the
/// context block writes, the lower bound of an interval before its upper one.
fn keys_of(wt: &WebTemplate) -> Vec<String> {
    let root = &wt.tree;
    let written_apart: Vec<String> = root
        .children
        .iter()
        .filter(|node| {
            ["/category", "/language", "/territory", "/composer"].contains(&node.aql_path.as_str())
        })
        .map(|node| format!("{}/{}", root.id, node.flat_segment()))
        .collect();
    let mut keys: Vec<String> = form_fields(wt)
        .into_iter()
        .map(|field| field.key)
        .filter(|key| {
            !written_apart
                .iter()
                .any(|node| key == node || key.starts_with(&format!("{node}/")))
        })
        .collect();
    for at in 1..keys.len() {
        if let Some([first, second]) = keys.get_mut(at.saturating_sub(1)..=at)
            && let Some(interval) = first.strip_suffix("/upper")
            && second.strip_suffix("/lower") == Some(interval)
        {
            std::mem::swap(first, second);
        }
    }
    keys
}

/// Adds each node below `node`, whose FLAT key is `key`, to `found`.
fn gather<'w>(
    node: &'w WebTemplateNode,
    key: &str,
    found: &mut BTreeMap<String, &'w WebTemplateNode>,
) {
    for child in &node.children {
        let key = format!("{key}/{}", child.flat_segment());
        gather(child, &key, found);
        found.insert(key, child);
    }
}

/// Holds the form of `wt` to the fields of the template, and each of its cards
/// to one item in its own sections.
fn holds_to_the_template(wt: &WebTemplate) -> Result<()> {
    let form = Form::of(wt);
    let asked: Vec<&str> = form
        .groups
        .iter()
        .flat_map(|group| &group.fields)
        .map(|field| field.key.as_str())
        .collect();
    ensure!(asked == keys_of(wt), "other fields or another order");

    let mut nodes = BTreeMap::new();
    gather(&wt.tree, &wt.tree.id, &mut nodes);
    let mut seen = BTreeSet::new();
    for group in &form.groups {
        ensure!(seen.insert(&group.key), "{} has two cards", group.key);
        let node = nodes.get(&group.key).context("the item of a card")?;
        ensure!(node.rm_type != "SECTION", "{} is a section", group.key);
        let around: Vec<&String> = nodes
            .iter()
            .filter(|(key, node)| {
                node.rm_type == "SECTION" && group.key.starts_with(&format!("{key}/"))
            })
            .map(|(key, _)| key)
            .collect();
        let named: Vec<&String> = group.sections.iter().map(|section| &section.key).collect();
        ensure!(named == around, "{} stands in {around:?}", group.key);
        for field in &group.fields {
            let key = &field.key;
            ensure!(
                *key == group.key || key.starts_with(&format!("{}/", group.key)),
                "{key} is on the card of {}",
                group.key
            );
            for input in field.inputs.iter().chain(&field.status) {
                let suffix = input.suffix.as_ref();
                let written =
                    suffix.map_or_else(|| key.clone(), |suffix| format!("{key}|{suffix}"));
                ensure!(input.key == written, "{key} writes {}", input.key);
            }
        }
    }
    Ok(())
}

#[test]
fn a_form_keeps_the_fields_of_its_template_in_their_order() -> Result<()> {
    for path in templates("")?.into_iter().chain(templates("ckm")?) {
        let at = || path.display().to_string();
        holds_to_the_template(&web_template(&path).with_context(at)?).with_context(at)?;
    }
    Ok(())
}

/// The CKM library: a form fills a composition, and most of its templates are of
/// a section or an entry alone.
#[test]
fn a_form_of_each_template_of_the_ckm_library_keeps_its_fields() -> Result<()> {
    let mut held = 0_usize;
    for path in templates("ckm/full")? {
        // Two sections of the library are no valid template, as `openehr-sdt` tests.
        let Ok(wt) = web_template(&path) else {
            continue;
        };
        if wt.tree.rm_type != "COMPOSITION" {
            continue;
        }
        holds_to_the_template(&wt).with_context(|| path.display().to_string())?;
        held += 1;
    }
    ensure!(held >= 70, "{held} templates");
    Ok(())
}

/// The names of the cards of `form` in the section `section`.
fn names<'f>(form: &'f Form, section: &str) -> Vec<&'f str> {
    let in_it = |group: &&Group| {
        let mut sections = group.sections.iter();
        sections.any(|around| around.name == section)
    };
    form.groups
        .iter()
        .filter(in_it)
        .map(|group| group.name.as_str())
        .collect()
}

#[test]
fn a_problem_and_its_exclusion_stand_on_cards_of_their_own() -> Result<()> {
    let form = Form::blank(&patient_summary()?);
    assert_eq!(
        names(&form, "Problem List"),
        [
            "Problem/Diagnosis",
            "Exclusion - global",
            "Absence of information"
        ]
    );
    for group in form
        .groups
        .iter()
        .filter(|group| !group.sections.is_empty())
    {
        assert!(!group.required, "the template asks for no {}", group.name);
    }
    let asked = |name: &str| {
        let mut sections = form.groups.iter().flat_map(|group| &group.sections);
        sections
            .find(|section| section.name == name)
            .map(|section| section.required)
    };
    assert_eq!(asked("Problem List"), Some(true));
    assert_eq!(asked("Immunizations"), Some(false));
    Ok(())
}

/// Each value the form refuses is named, wherever it stands, and one it takes
/// is not.
#[test]
fn every_refused_value_is_named_at_once() -> Result<()> {
    let form = Form::blank(&patient_summary()?);
    let input = |entry: &str, end: &str| {
        form.groups
            .iter()
            .filter(|group| group.name == entry)
            .flat_map(|group| &group.fields)
            .filter(|field| field.locked.is_none())
            .flat_map(|field| &field.inputs)
            .map(|input| input.key.clone())
            .find(|key| key.ends_with(end))
            .with_context(|| format!("{entry} asks no {end}"))
    };
    let (weight, temperature, unit, rate) = (
        input("Body weight", "|magnitude")?,
        input("Body temperature", "|magnitude")?,
        input("Body temperature", "|units")?,
        input("Pulse/Heart beat", "|magnitude")?,
    );
    let mut values = BTreeMap::from([
        (weight.clone(), Some(String::from("heavy"))),
        (temperature, Some(String::from("37.5"))),
        (unit.clone(), Some(String::from("Cel"))),
        (rate.clone(), Some(String::from("fast"))),
    ]);
    let refused = |key: String| Unwritten::Value {
        key,
        refusal: Refusal::Decimal,
    };
    assert_eq!(
        form.document_or_refusals(&values, &FlatDocument::new(), Locale::En),
        Err(vec![refused(weight.clone()), refused(rate.clone())])
    );
    // NOTE: RM 1.2.0 `DV_QUANTITY.units` is 1..1: a number without its unit is refused with the rest.
    values.remove(&unit);
    let unasked = Unwritten::Value {
        key: unit,
        refusal: Refusal::Required,
    };
    assert_eq!(
        form.document_or_refusals(&values, &FlatDocument::new(), Locale::En),
        Err(vec![refused(weight), refused(rate), unasked])
    );
    Ok(())
}

#[test]
fn a_key_of_no_input_is_refused_alone() -> Result<()> {
    let form = Form::blank(&patient_summary()?);
    let values = BTreeMap::from([(String::from("other/key"), Some(String::from("text")))]);
    assert_eq!(
        form.document_or_refusals(&values, &FlatDocument::new(), Locale::En),
        Err(vec![Unwritten::Unknown])
    );
    Ok(())
}
