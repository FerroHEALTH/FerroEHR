// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a new version of a composition keeps: opened in the form of its
//! template and saved untouched it is the composition that was read, and a
//! changed field changes its own value and nothing else.
//!
//! The compositions are the CKM examples of the corpus, and one per template
//! of a single data type, built from the template with every part the form
//! does not draw put beside its values.

#![expect(
    clippy::disallowed_types,
    reason = "the comparison is of canonical JSON trees of any RM class"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "an assertion states a case and a Result carries what the case needs"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use app::cdr::compose::{FlatDocument, FlatValue};
use app::preferences::Locale;
use app::views::edited::{EditedComposition, Unsaved};
use app::views::form::precision::Precision;
use app::views::form::refusal::{Refusal, Unwritten};
use app::views::form::unlisted::Unlisted;
use app::views::form::{Field, Form, Input, LockReason, Locked};
use openehr_its::json::{from_canonical_value, to_canonical_value};
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::model::is_a;
use openehr_sdt::flat::convert::{rm_from_flat, rm_to_flat};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::form::form_fields;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::{
    WebTemplate, WebTemplateInputType, WebTemplateNode, WebTemplateRange,
};
use openehr_sdt::rm_instance::{ValidationKind, validate_composition_typed};
use serde_json::{Value, json};

/// The time the forms of these tests are opened.
const NOW: &str = "2026-12-22T10:00:00Z";

/// The posted form: each input's text, by its FLAT key.
type Values = BTreeMap<String, Option<String>>;

/// The files of the corpus folder `folder` whose name ends in `ending`, in
/// name order.
fn corpus(folder: &str, ending: &str) -> Result<Vec<PathBuf>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/templates")
        .join(folder);
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.to_string_lossy().ends_with(ending) {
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

fn composition(value: &Value) -> Result<Composition> {
    Ok(from_canonical_value(value)?)
}

/// The form as the page posts it when nobody touched it.
fn untouched(edited: &EditedComposition) -> Values {
    edited
        .filled()
        .into_iter()
        .map(|(key, text)| (key, Some(text)))
        .collect()
}

/// Every field of the form of `edited`.
fn fields(edited: &EditedComposition) -> impl Iterator<Item = &Field> {
    edited.form().groups.iter().flat_map(|group| &group.fields)
}

/// Whether the template takes whole numbers alone in `field`, in one unit at
/// least.
fn takes_whole(field: &Field) -> bool {
    let whole = |precision: Option<Precision>| precision.is_some_and(|taken| taken.max == Some(0));
    field.inputs.iter().any(|input| {
        whole(input.precision) || input.choices.iter().any(|choice| whole(choice.precision))
    })
}

/// A text for `input` other than the one it holds, `None` when its list has
/// no other.
fn another(field: &Field, input: &Input, held: Option<&str>) -> Option<String> {
    if !input.choices.is_empty() {
        let mut others = input.choices.iter().map(|choice| &choice.value);
        return others.find(|value| Some(value.as_str()) != held).cloned();
    }
    let texts = match input.kind {
        WebTemplateInputType::Boolean => ["true", "false"],
        WebTemplateInputType::Integer | WebTemplateInputType::Count => ["7", "8"],
        WebTemplateInputType::Decimal | WebTemplateInputType::Quantity if takes_whole(field) => {
            ["7", "8"]
        }
        WebTemplateInputType::Decimal | WebTemplateInputType::Quantity => ["7.5", "8.5"],
        WebTemplateInputType::Date => ["2020-02-03", "2020-02-04"],
        WebTemplateInputType::Time => ["10:11:12", "10:11:13"],
        WebTemplateInputType::Datetime => ["2020-02-03T10:11:12Z", "2020-02-03T10:11:13Z"],
        _ if field.rm_type == "DV_EHR_URI" => ["ehr:tree/a", "ehr:tree/b"],
        _ if field.rm_type == "DV_URI" => ["https://example.org/a", "https://example.org/b"],
        _ => ["changed", "changed again"],
    };
    let other = texts.into_iter().find(|text| Some(*text) != held);
    other.map(str::to_owned)
}

/// `values` with another text in the first filled input of `field` that
/// takes one, `None` when none does. A field with a value its template does
/// not allow takes no other change before that value.
fn changed(field: &Field, values: &Values) -> Option<Values> {
    let refused = field.unlisted.as_ref().map(|unlisted| &unlisted.key);
    let mut inputs = field
        .inputs
        .iter()
        .filter(|input| refused.is_none_or(|key| *key == input.key));
    inputs.find_map(|input| {
        let held = values.get(&input.key).and_then(Option::as_deref)?;
        let mut next = values.clone();
        next.insert(input.key.clone(), Some(another(field, input, Some(held))?));
        Some(next)
    })
}

/// `values` with a text in each input of the blank `field`, its free text
/// beside a code left out; `None` for a field that holds a value.
fn filled(field: &Field, values: &Values) -> Option<Values> {
    if field
        .inputs
        .iter()
        .any(|input| values.contains_key(&input.key))
    {
        return None;
    }
    let mut next = values.clone();
    for input in &field.inputs {
        if input.suffix.as_deref() != Some("other") {
            next.insert(input.key.clone(), another(field, input, None));
        }
    }
    Some(next)
}

/// `values` with `field` cleared.
fn cleared(field: &Field, values: &Values) -> Values {
    let mut next = values.clone();
    for input in field.inputs.iter().chain(&field.status) {
        next.insert(input.key.clone(), None);
    }
    next
}

/// Every place where `left` and `right` differ, as JSON pointers.
fn differences(left: &Value, right: &Value, at: &str, found: &mut Vec<String>) {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            for name in left
                .keys()
                .chain(right.keys().filter(|name| !left.contains_key(*name)))
            {
                let at = format!("{at}/{name}");
                match (left.get(name), right.get(name)) {
                    (Some(left), Some(right)) => differences(left, right, &at, found),
                    _ => found.push(at),
                }
            }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
            for (index, (left, right)) in left.iter().zip(right).enumerate() {
                differences(left, right, &format!("{at}/{index}"), found);
            }
        }
        _ if left == right => {}
        _ => found.push(at.to_owned()),
    }
}

/// The pointer of the element `place` lies in, `None` for one in none.
fn element_at(tree: &Value, place: &str) -> Option<String> {
    let mut at = place;
    while let Some((above, _)) = at.rsplit_once('/') {
        at = above;
        if tree.pointer(at)?.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
            return Some(at.to_owned());
        }
    }
    None
}

/// The elements of `tree`, each as its canonical text, in document order.
fn elements(tree: &Value, found: &mut Vec<String>) {
    if tree.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
        found.push(tree.to_string());
    }
    match tree {
        Value::Object(members) => members.values().for_each(|below| elements(below, found)),
        Value::Array(entries) => entries.iter().for_each(|below| elements(below, found)),
        _ => {}
    }
}

/// Holds `next`, a version of `stored` with one field changed, to a change
/// of the value of one element, or of one attribute of an entry or an event.
fn holds_to_one_value(stored: &Value, next: &Value) -> Result<()> {
    let mut places = Vec::new();
    differences(stored, next, "", &mut places);
    let first = places.first().context("nothing changed")?;
    let value = match element_at(stored, first) {
        Some(element) => format!("{element}/value"),
        None => first
            .rsplit_once('/')
            .map_or_else(String::new, |(above, _)| above.to_owned()),
    };
    ensure!(
        places
            .iter()
            .all(|place| place == &value || place.starts_with(&format!("{value}/"))),
        "changed {places:?}"
    );
    Ok(())
}

/// The events and entries of `tree`, each as its class, name and time.
fn holders(tree: &Value, found: &mut Vec<String>) {
    let class = tree
        .get("_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if is_a(class, "ENTRY") || is_a(class, "EVENT") {
        let text = |at: &str| tree.pointer(at).and_then(Value::as_str).unwrap_or_default();
        found.push(format!(
            "{class} {} {}",
            text("/name/value"),
            text("/time/value")
        ));
    }
    match tree {
        Value::Object(members) => members.values().for_each(|below| holders(below, found)),
        Value::Array(entries) => entries.iter().for_each(|below| holders(below, found)),
        _ => {}
    }
}

/// Holds `emptied`, the version of `stored` with `field` of the form `edited`
/// cleared, to every entry and event of `stored`, and to taking the value of
/// the field again.
fn refill(
    edited: &EditedComposition,
    field: &Field,
    emptied: &Value,
    stored: &Value,
    wt: &WebTemplate,
) -> Result<()> {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    holders(stored, &mut before);
    holders(emptied, &mut after);
    ensure!(before == after, "cleared, and an entry or an event is gone");
    let again = EditedComposition::open(&composition(emptied)?, wt, NOW, Locale::En)
        .context("cleared, and it does not open again")?;
    let next = again
        .next(&untouched(&again), wt)
        .context("cleared, and then saved untouched")?;
    ensure!(
        to_canonical_value(&next) == *emptied,
        "cleared, and then saved untouched"
    );
    // Nobody can give a value again that the template refuses.
    if field.unlisted.is_some() {
        return Ok(());
    }
    // A field without a stored value has no status to take.
    let mut values = untouched(edited);
    if let Some(status) = &field.status {
        values.remove(&status.key);
    }
    let next = match again.next(&values, wt) {
        // The version holds more decimals than its template takes, and nobody types those.
        Err(Unsaved::Form(Unwritten::Value {
            refusal: Refusal::Precision,
            ..
        })) => return Ok(()),
        next => next.context("cleared, and it takes no value again")?,
    };
    let filled = EditedComposition::open(&next, wt, NOW, Locale::En)?.filled();
    for input in &field.inputs {
        ensure!(
            filled.get(&input.key) == edited.filled().get(&input.key),
            "cleared, and filled again with another value"
        );
    }
    Ok(())
}

/// Which fields of a form a test changes and clears.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Each of them.
    Every,
    /// The first of each data type, where every field of the corpus takes
    /// minutes.
    OnePerType,
}

/// Holds `next`, a version with one blank field filled, to every element of
/// the version before it, `before`, in their order, and to opening again.
fn adds_one_value(before: &[String], next: &Value, wt: &WebTemplate) -> Result<()> {
    let mut after = Vec::new();
    elements(next, &mut after);
    let mut now = after.iter();
    ensure!(
        before.iter().all(|held| now.any(|element| element == held)),
        "filled, and another element changed, moved or went"
    );
    EditedComposition::open(&composition(next)?, wt, NOW, Locale::En)
        .context("filled, and it does not open again")?;
    Ok(())
}

/// Whether the version holds a value `field` shows.
fn has_value(field: &Field, values: &Values) -> bool {
    let locked = field.locked.as_ref();
    locked.is_some_and(|locked| !locked.texts.is_empty())
        || field
            .inputs
            .iter()
            .any(|input| values.contains_key(&input.key))
}

/// Holds the fill of a field whose element has its value in the field
/// `holder`: `filled` is refused, and with `holder` cleared it changes the
/// value of that element alone.
fn switch_kind(
    edited: &EditedComposition,
    holder: &str,
    filled: &Values,
    stored: &Value,
    wt: &WebTemplate,
) -> Result<()> {
    ensure!(
        matches!(
            edited.next(filled, wt),
            Err(Unsaved::Form(Unwritten::Value {
                refusal: Refusal::Taken,
                ..
            }))
        ),
        "filled over a value of another kind"
    );
    let holder = fields(edited)
        .find(|field| field.key == holder)
        .context("the field that holds the value")?;
    if holder.locked.is_some() {
        return Ok(());
    }
    let next = edited.next(&cleared(holder, filled), wt)?;
    holds_to_one_value(stored, &to_canonical_value(&next))?;
    EditedComposition::open(&next, wt, NOW, Locale::En)
        .context("switched, and it does not open again")?;
    Ok(())
}

/// Opens `stored`, saves it untouched, then changes and clears each field on
/// its own, and holds each next version to its own change. A composition that does not
/// open fails with its name and the reason.
fn hold(name: &str, stored: &Value, wt: &WebTemplate, scope: Scope) -> Result<()> {
    let edited = EditedComposition::open(&composition(stored)?, wt, NOW, Locale::En)
        .with_context(|| format!("{name} does not open"))?;
    let values = untouched(&edited);
    let next = edited.next(&values, wt).with_context(|| name.to_owned())?;
    assert_eq!(to_canonical_value(&next), *stored, "{name} untouched");
    let mut before = Vec::new();
    elements(stored, &mut before);
    let mut seen = BTreeSet::new();
    let mut failed = Vec::new();
    for field in fields(&edited).filter(|field| field.locked.is_none()) {
        let held = field
            .inputs
            .iter()
            .any(|input| values.contains_key(&input.key));
        if scope == Scope::OnePerType && !seen.insert((held, &field.rm_type)) {
            continue;
        }
        if let Err(error) = hold_field(&edited, field, &values, &before, stored, wt) {
            failed.push(format!("{name} {}: {error:#}", field.key));
        }
    }
    all_hold(&failed)
}

/// Fails with each of `failed` on a line, so that one run names them all.
fn all_hold(failed: &[String]) -> Result<()> {
    ensure!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

/// Changes, fills or clears `field` of `stored`, whose untouched form posts
/// `values` and whose elements are `before`.
fn hold_field(
    edited: &EditedComposition,
    field: &Field,
    values: &Values,
    before: &[String],
    stored: &Value,
    wt: &WebTemplate,
) -> Result<()> {
    if let Some(values) = changed(field, values) {
        holds_to_one_value(stored, &to_canonical_value(&edited.next(&values, wt)?))?;
    }
    if let Some(filled) = filled(field, values) {
        let holds = |key: &&String| {
            fields(edited).any(|other| other.key == **key && has_value(other, values))
        };
        match field.other_kinds.iter().find(holds) {
            None => {
                let next = match edited.next(&filled, wt) {
                    // The entry the value brings asks for what only its sender can say.
                    Err(Unsaved::Form(Unwritten::Value {
                        key,
                        refusal: Refusal::Required,
                    })) if is_statement(&key) => {
                        edited.next(&with_statements(edited.form(), &filled), wt)
                    }
                    next => next,
                };
                adds_one_value(before, &to_canonical_value(&next?), wt)?;
            }
            Some(holder) => switch_kind(edited, holder, &filled, stored, wt)?,
        }
    }
    if field
        .inputs
        .iter()
        .any(|input| values.contains_key(&input.key))
    {
        let next = match edited.next(&cleared(field, values), wt) {
            Ok(next) => to_canonical_value(&next),
            // A value the reference model asks is not cleared.
            Err(Unsaved::Form(Unwritten::Value {
                refusal: Refusal::Required,
                ..
            })) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut after = Vec::new();
        elements(&next, &mut after);
        let mut left = before.iter();
        ensure!(
            after.iter().all(|element| left.any(|held| held == element))
                && before.len() <= after.len() + 1,
            "cleared more than itself"
        );
        refill(edited, field, &next, stored, wt)?;
    }
    Ok(())
}

/// Holds the CKM examples of the corpus, each of which opens, to `scope` of
/// their fields.
fn hold_examples(scope: Scope) -> Result<()> {
    let files = corpus("ckm", ".example.json")?;
    assert!(files.len() >= 16, "the CKM examples of the corpus");
    for path in &files {
        let template = path.to_string_lossy().replace(".example.json", ".opt");
        let example: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        // As the reference model writes it, which is what a CDR answers.
        let stored = to_canonical_value(&composition(&example)?);
        hold(
            &template,
            &stored,
            &web_template(Path::new(&template))?,
            scope,
        )?;
    }
    Ok(())
}

#[test]
fn a_stored_composition_changes_only_where_the_form_does() -> Result<()> {
    hold_examples(Scope::OnePerType)
}

/// Each CKM example saved untouched is the one that was read, in a language
/// that writes a decimal comma too.
#[test]
fn a_stored_number_stays_in_each_language() -> Result<()> {
    let mut numbers = 0;
    for path in corpus("ckm", ".opt")? {
        let wt = web_template(&path)?;
        let example = example_composition(&wt, DetailLevel::Complete)?;
        let typed = composition(&example)?;
        for locale in Locale::ALL {
            let edited = EditedComposition::open(&typed, &wt, NOW, locale)?;
            let values = untouched(&edited);
            let next = edited.next(&values, &wt)?;
            assert_eq!(to_canonical_value(&next), to_canonical_value(&typed));
            if locale == Locale::Nl {
                let texts = values.iter().filter(|(key, _)| key.ends_with("|magnitude"));
                numbers += texts
                    .filter(|(_, text)| text.as_deref().is_some_and(|text| text.contains(',')))
                    .count();
            }
        }
    }
    assert!(
        numbers > 0,
        "the examples hold a number with a decimal mark"
    );
    Ok(())
}

/// A number the form shows has every digit the version holds, so a form saved
/// untouched changes none of them and keeps the precision beside it.
#[test]
fn a_small_number_is_shown_whole_and_stays_with_its_precision() -> Result<()> {
    for (magnitude, precision, text) in [
        (0.0004, 4, "0.0004"),
        (0.000_000_1, 7, "0.0000001"),
        (1.234_567_89, -1, "1.23456789"),
        (5.0, 1, "5.0"),
        (7.5, 2, "7.50"),
        (96.0, 0, "96"),
    ] {
        let (stored, wt) = with_first_element("/quantity_open.opt", |element| {
            element["value"] = json!({
                "_type": "DV_QUANTITY",
                "magnitude": magnitude,
                "precision": precision,
                "units": "mm[Hg]",
            });
        })?;
        for locale in Locale::ALL {
            let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, locale)?;
            let values = untouched(&edited);
            let written = if locale == Locale::Nl {
                text.replace('.', ",")
            } else {
                text.to_owned()
            };
            ensure!(
                values
                    .values()
                    .any(|value| value.as_deref() == Some(written.as_str())),
                "the form shows {written}"
            );
            assert_eq!(to_canonical_value(&edited.next(&values, &wt)?), stored);
        }
    }
    Ok(())
}

/// Puts beside every value of `tree` what the form does not draw: another
/// participation of each entry, a link and a feeder audit of each element, and of its value a mapping, a
/// hyperlink, a status and the ranges and statuses its class has.
fn with_hidden_parts(tree: &mut Value) {
    if tree.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
        tree["links"] = json!([{
            "_type": "LINK",
            "meaning": {"_type": "DV_TEXT", "value": "follows"},
            "type": {"_type": "DV_TEXT", "value": "problem"},
            "target": {"_type": "DV_EHR_URI", "value": "ehr:tree/x"},
        }]);
        tree["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {
                "_type": "FEEDER_AUDIT_DETAILS",
                "system_id": "example.lab",
            },
        });
        if let Some(value) = tree.get_mut("value") {
            hide_in(value);
        }
        return;
    }
    if tree.get("other_participations").is_none() && tree.get("subject").is_some() {
        tree["other_participations"] = json!([{
            "_type": "PARTICIPATION",
            "function": {"_type": "DV_TEXT", "value": "witness"},
            "time": {
                "_type": "DV_INTERVAL",
                "lower": {"_type": "DV_DATE_TIME", "value": NOW},
                "lower_included": true,
                "upper_included": false,
                "lower_unbounded": false,
                "upper_unbounded": true,
            },
            "performer": {"_type": "PARTY_IDENTIFIED", "name": "Sam Example"},
        }]);
    }
    match tree {
        Value::Object(members) => members.values_mut().for_each(with_hidden_parts),
        Value::Array(entries) => entries.iter_mut().for_each(with_hidden_parts),
        _ => {}
    }
}

/// Renames every element of `tree`. It is for a template that tells no two
/// elements apart by their name alone: a renamed one of those is any of them.
fn with_other_names(tree: &mut Value) {
    if tree.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
        tree["name"] = json!({"_type": "DV_TEXT", "value": "A name of its own"});
    }
    match tree {
        Value::Object(members) => members.values_mut().for_each(with_other_names),
        Value::Array(entries) => entries.iter_mut().for_each(with_other_names),
        _ => {}
    }
}

/// Adds to the data value `value` the optional parts its class has.
fn hide_in(value: &mut Value) {
    let bare = value.clone();
    match bare
        .get("_type")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "DV_TEXT" | "DV_CODED_TEXT" => {
            value["mappings"] = json!([{
                "_type": "TERM_MAPPING",
                "match": "=",
                "target": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "ICD10"},
                    "code_string": "J45",
                },
            }]);
            value["hyperlink"] = json!({"_type": "DV_URI", "value": "https://example.org/x"});
        }
        "DV_QUANTITY" | "DV_COUNT" | "DV_PROPORTION" | "DV_DURATION" | "DV_DATE"
        | "DV_DATE_TIME" | "DV_TIME" => {
            value["magnitude_status"] = json!("<");
            hide_order(value, &bare);
        }
        "DV_ORDINAL" | "DV_SCALE" => hide_order(value, &bare),
        _ => {}
    }
}

/// Adds the `normal_status` and the `normal_range` of an ordered `value`.
fn hide_order(value: &mut Value, bare: &Value) {
    value["normal_status"] = json!({
        "_type": "CODE_PHRASE",
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_normal_statuses"},
        "code_string": "L",
    });
    value["normal_range"] = json!({
        "_type": "DV_INTERVAL",
        "lower": bare,
        "upper": bare,
        "lower_included": true,
        "upper_included": true,
        "lower_unbounded": false,
        "upper_unbounded": false,
    });
}

#[test]
fn each_data_type_keeps_the_parts_the_form_does_not_draw() -> Result<()> {
    let mut classes: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for path in corpus("", ".opt")? {
        let name = path.to_string_lossy().into_owned();
        let wt = web_template(&path)?;
        let Ok(example) = example_composition(&wt, DetailLevel::Complete) else {
            continue;
        };
        let mut stored = to_canonical_value(&composition(&example)?);
        with_hidden_parts(&mut stored);
        with_other_names(&mut stored);
        let stored = to_canonical_value(&composition(&stored)?);
        hold(&name, &stored, &wt, Scope::Every)?;
        let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
        for field in fields(&edited) {
            let (open, locked) = classes.entry(field.rm_type.clone()).or_default();
            *(if field.locked.is_some() { locked } else { open }) += 1;
        }
    }
    for class in [
        "DV_BOOLEAN",
        "DV_CODED_TEXT",
        "DV_COUNT",
        "DV_DATE",
        "DV_DATE_TIME",
        "DV_DURATION",
        "DV_EHR_URI",
        "DV_IDENTIFIER",
        "DV_ORDINAL",
        "DV_PARSABLE",
        "DV_PROPORTION",
        "DV_QUANTITY",
        "DV_TEXT",
        "DV_TIME",
        "DV_URI",
    ] {
        assert!(
            classes.get(class).is_some_and(|(open, _)| *open > 0),
            "no form edits a stored {class}"
        );
    }
    Ok(())
}

/// Puts on the composition `tree` and its entries what no field shows: who
/// and where, whom an entry is about, the workflow it is of, and where it came
/// from. The facility and the provider are references to no `PERSON`, which
/// FLAT has no key for.
fn with_surroundings(tree: &mut Value) {
    let party = |class: &str, id: &str| {
        json!({
            "_type": "PARTY_REF",
            "namespace": "demographic",
            "type": class,
            "id": {"_type": "HIER_OBJECT_ID", "value": id},
        })
    };
    let id = "0190a6b2-0000-7000-8000-00000000000a";
    if tree.get("_type").and_then(Value::as_str) == Some("COMPOSITION") {
        tree["links"] = json!([{
            "_type": "LINK",
            "meaning": {"_type": "DV_TEXT", "value": "follows"},
            "type": {"_type": "DV_TEXT", "value": "problem"},
            "target": {"_type": "DV_EHR_URI", "value": "ehr:tree/x"},
        }]);
        tree["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {
                "_type": "FEEDER_AUDIT_DETAILS",
                "system_id": "example.lab",
                "location": {
                    "_type": "PARTY_IDENTIFIED",
                    "name": "Example Laboratory",
                    "external_ref": party("ORGANISATION", id),
                },
            },
        });
        if let Some(context) = tree.get_mut("context") {
            context["location"] = json!("Room 4");
            context["health_care_facility"] = json!({
                "_type": "PARTY_IDENTIFIED",
                "name": "Example Hospital",
                "external_ref": party("ORGANISATION", id),
                "identifiers": [
                    {"_type": "DV_IDENTIFIER", "issuer": "example.org", "id": "H-1"},
                ],
            });
            context["participations"] = json!([{
                "_type": "PARTICIPATION",
                "function": {"_type": "DV_TEXT", "value": "witness"},
                "performer": {
                    "_type": "PARTY_IDENTIFIED",
                    "name": "Sam Example",
                    "external_ref": party("PERSON", id),
                },
            }]);
        }
    }
    if tree.get("subject").is_some() {
        tree["subject"] = json!({
            "_type": "PARTY_RELATED",
            "name": "Synthetic Foetus",
            "relationship": {
                "_type": "DV_CODED_TEXT",
                "value": "foetus",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
                    "code_string": "3",
                },
            },
        });
        tree["provider"] = json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "Example Device",
            "external_ref": party("AGENT", id),
        });
        tree["workflow_id"] = json!({
            "_type": "OBJECT_REF",
            "namespace": "example",
            "type": "WORKFLOW",
            "id": {"_type": "GENERIC_ID", "scheme": "example", "value": "w-1"},
        });
    }
    match tree {
        Value::Object(members) => members.values_mut().for_each(with_surroundings),
        Value::Array(entries) => entries.iter_mut().for_each(with_surroundings),
        _ => {}
    }
}

/// Holds a composition of the CKM template `file`, with surroundings and hidden
/// parts in every entry, to one field of each data type: an entry about a foetus
/// stays about the foetus, and where and by whom it was recorded stays.
fn keeps_surroundings(file: &str) -> Result<()> {
    let path = corpus("ckm", file)?;
    let wt = web_template(path.first().context("the template")?)?;
    let example = to_canonical_value(&composition(&example_composition(
        &wt,
        DetailLevel::Complete,
    )?)?);
    let with = |changes: &[fn(&mut Value)]| -> Result<Value> {
        let mut stored = example.clone();
        for change in changes {
            change(&mut stored);
        }
        Ok(to_canonical_value(&composition(&stored)?))
    };
    let stored = with(&[with_surroundings, with_hidden_parts])?;
    hold(file, &stored, &wt, Scope::OnePerType).with_context(|| {
        let opens = |change: fn(&mut Value)| {
            let changed = with(&[change]).and_then(|stored| composition(&stored));
            changed.is_ok_and(|changed| {
                EditedComposition::open(&changed, &wt, NOW, Locale::En).is_ok()
            })
        };
        format!(
            "it opens with the surroundings alone: {}, with the hidden parts alone: {}",
            opens(with_surroundings),
            opens(with_hidden_parts)
        )
    })
}

/// A case for each CKM template, so they run side by side and each names itself.
macro_rules! surroundings_stay {
    ($($case:ident => $file:literal),+ $(,)?) => {
        $(
            #[test]
            fn $case() -> Result<()> {
                keeps_surroundings($file)
            }
        )+

        #[test]
        fn every_ckm_template_has_a_case_for_its_surroundings() -> Result<()> {
            let named = [$($file),+];
            for path in corpus("ckm", ".opt")? {
                let path = path.to_string_lossy();
                ensure!(named.iter().any(|file| path.ends_with(file)), "{path} has no case");
            }
            Ok(())
        }
    };
}

surroundings_stay! {
    surroundings_stay_in_a_breast_cancer_report => "/bc-breast-cancer-report.opt",
    surroundings_stay_in_a_ccta_report => "/ccta-report.opt",
    surroundings_stay_in_a_congenital_syphilis_case => "/congenital-syphilis-case-investigation.opt",
    surroundings_stay_in_a_covid19_report => "/covid19-infection-report.opt",
    surroundings_stay_in_a_diphtheria_case => "/diphtheria-case-investigation.opt",
    surroundings_stay_in_an_eprescription => "/eprescription-fhir.opt",
    surroundings_stay_in_an_ereferral => "/ereferral.opt",
    surroundings_stay_in_a_lab_result => "/generic-lab-test-result.opt",
    surroundings_stay_in_a_gp_data_set => "/gp-data-set.opt",
    surroundings_stay_in_a_patient_summary => "/international-patient-summary.opt",
    surroundings_stay_in_a_medicines_list => "/medicines-list.opt",
    surroundings_stay_in_a_poisoning_case => "/poisoning-case-investigation.opt",
    surroundings_stay_in_a_problem_list => "/problem-list.opt",
    surroundings_stay_in_a_sars_notification => "/sars-event-notification.opt",
    surroundings_stay_in_a_treat_registry_report => "/treat-registry-report.opt",
    surroundings_stay_in_vital_signs => "/vital-signs.opt",
}

/// RM 1.2.0 common, "Incomplete Content": a draft may lack what the template
/// asks, so its form takes a cleared required value, and the finished version
/// does not.
#[test]
fn a_required_value_is_cleared_in_a_draft_alone() -> Result<()> {
    let path = corpus("ckm", "/vital-signs.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let example = composition(&example_composition(&wt, DetailLevel::Complete)?)?;
    let open = || EditedComposition::open(&example, &wt, NOW, Locale::En);
    let edited = open()?;
    let field = fields(&edited)
        .find(|field| field.mandatory && field.clearing.is_some())
        .context("a required element")?;
    let values = cleared(field, &untouched(&edited));
    assert!(matches!(
        edited.next(&values, &wt),
        Err(Unsaved::Form(Unwritten::Value {
            refusal: Refusal::Required,
            ..
        }))
    ));
    let draft = to_canonical_value(&open()?.with_draft(true).next(&values, &wt)?);
    let (mut before, mut after) = (Vec::new(), Vec::new());
    elements(&to_canonical_value(&example), &mut before);
    elements(&draft, &mut after);
    assert_eq!(after.len() + 1, before.len(), "the one element goes");
    Ok(())
}

/// The composition of the corpus template `template`, with `change` made to
/// its first element.
fn with_first_element(template: &str, change: impl Fn(&mut Value)) -> Result<(Value, WebTemplate)> {
    fn first(tree: &mut Value) -> Option<&mut Value> {
        if tree.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
            return Some(tree);
        }
        match tree {
            Value::Object(members) => members.values_mut().find_map(first),
            Value::Array(entries) => entries.iter_mut().find_map(first),
            _ => None,
        }
    }
    let path = corpus("", template)?;
    let wt = web_template(path.first().context("the template")?)?;
    let example = example_composition(&wt, DetailLevel::Complete)?;
    let mut stored = to_canonical_value(&composition(&example)?);
    change(first(&mut stored).context("an element")?);
    Ok((to_canonical_value(&composition(&stored)?), wt))
}

/// The first element of `tree`, as its canonical text.
fn first_element(tree: &Value) -> Result<Value> {
    let mut found = Vec::new();
    elements(tree, &mut found);
    Ok(serde_json::from_str(found.first().context("an element")?)?)
}

#[test]
fn a_null_flavour_stays_until_the_element_has_a_value() -> Result<()> {
    let (stored, wt) = with_first_element("/quantity_open.opt", |element| {
        let members = element.as_object_mut().expect("an element");
        members.remove("value");
        members.insert(
            String::from("null_flavour"),
            json!({
                "_type": "DV_CODED_TEXT",
                "value": "unknown",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
                    "code_string": "253",
                },
            }),
        );
    })?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let mut values = untouched(&edited);
    assert_eq!(to_canonical_value(&edited.next(&values, &wt)?), stored);
    let field = fields(&edited)
        .find(|field| field.goes == ["null_flavour"])
        .context("the field names the null flavour")?;
    values.insert(format!("{}|magnitude", field.key), Some(String::from("5")));
    values.insert(format!("{}|units", field.key), Some(String::from("mm[Hg]")));
    let element = first_element(&to_canonical_value(&edited.next(&values, &wt)?))?;
    assert_eq!(element["value"]["magnitude"], 5.0);
    assert!(element.get("null_flavour").is_none());
    Ok(())
}

/// A quantity of `<` 5 with a normal status.
fn below_five() -> Result<(Value, WebTemplate)> {
    with_first_element("/quantity_open.opt", |element| {
        element["value"] = json!({
            "_type": "DV_QUANTITY",
            "magnitude": 5.0,
            "units": "mm[Hg]",
            "magnitude_status": "<",
            "normal_status": {
            "_type": "CODE_PHRASE",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_normal_statuses"},
            "code_string": "L",
            },
        });
    })
}

#[test]
fn a_stored_status_is_an_input_and_a_changed_value_keeps_only_what_the_form_says() -> Result<()> {
    let (stored, wt) = below_five()?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited)
        .find(|field| field.status.is_some())
        .context("the field shows the status")?;
    assert_eq!(field.goes, ["normal_status"]);
    let status = format!("{}|magnitude_status", field.key);
    let mut values = untouched(&edited);
    assert_eq!(values.get(&status), Some(&Some(String::from("<"))));
    values.insert(format!("{}|magnitude", field.key), Some(String::from("6")));
    let element = first_element(&to_canonical_value(&edited.next(&values, &wt)?))?;
    assert_eq!(element["value"]["magnitude"], 6.0);
    assert_eq!(element["value"]["magnitude_status"], "<");
    assert!(element["value"].get("normal_status").is_none());
    values.insert(status, None);
    let element = first_element(&to_canonical_value(&edited.next(&values, &wt)?))?;
    assert!(element["value"].get("magnitude_status").is_none());
    Ok(())
}

/// The precision of a quantity typed as `text`, over one stored with `stored`
/// as its precision, in the unit whose template takes `taken` decimals;
/// `None` for a typed text the field refuses for its decimals.
fn precision_of(
    text: &str,
    stored: Option<i64>,
    taken: Option<(i64, i64)>,
) -> Result<Option<Value>> {
    let (stored, mut wt) = with_first_element("/quantity_open.opt", |element| {
        let mut value = json!({"_type": "DV_QUANTITY", "magnitude": 5.0, "units": "mm[Hg]"});
        if let (Some(members), Some(stored)) = (value.as_object_mut(), stored) {
            members.insert(String::from("precision"), json!(stored));
        }
        element["value"] = value;
    })?;
    if let Some((min, max)) = taken {
        take_decimals(&mut wt.tree, min, max);
    }
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited)
        .find(|field| field.rm_type == "DV_QUANTITY")
        .context("the quantity")?;
    let mut values = untouched(&edited);
    let key = format!("{}|magnitude", field.key);
    values.insert(key.clone(), Some(text.to_owned()));
    match edited.next(&values, &wt) {
        Ok(next) => {
            let element = first_element(&to_canonical_value(&next))?;
            let value = element.get("value").context("the quantity")?;
            Ok(Some(value.get("precision").cloned().unwrap_or_default()))
        }
        Err(Unsaved::Form(Unwritten::Value {
            key: at,
            refusal: Refusal::Precision,
        })) => {
            assert_eq!(at, key, "the number itself is refused");
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Makes every quantity below `node` take `min` to `max` decimals.
fn take_decimals(node: &mut WebTemplateNode, min: i64, max: i64) {
    for input in &mut node.inputs {
        if input.suffix.as_deref() == Some("magnitude") {
            let validation = input.validation.get_or_insert_default();
            validation.precision = Some(WebTemplateRange {
                min_op: Some(String::from(">=")),
                min: Some(json!(min)),
                max_op: Some(String::from("<=")),
                max: Some(json!(max)),
            });
        }
    }
    for child in &mut node.children {
        take_decimals(child, min, max);
    }
}

/// RM 1.2.0 `DV_QUANTITY.precision`: the number of decimals a value is
/// expressed in, 0 for a whole number.
#[test]
fn a_typed_number_is_stored_with_the_decimals_it_states() -> Result<()> {
    let none = Some(Value::Null);
    for (text, taken, precision) in [
        ("6.0", None, Some(json!(1))),
        ("7.50", None, Some(json!(2))),
        ("6", None, none.clone()),
        ("6", Some((0, 0)), Some(json!(0))),
        ("6.5", Some((0, 0)), None),
        ("6.50", Some((0, 1)), None),
        ("6.5", Some((0, 1)), Some(json!(1))),
        ("6", Some((0, 1)), none.clone()),
        ("6.5", Some((6, 6)), none),
        ("6.50", Some((-1, -1)), Some(json!(2))),
    ] {
        let given = precision_of(text, None, taken)?;
        assert_eq!(given, precision, "{text} under {taken:?}");
    }
    Ok(())
}

/// A changed number states its own decimals, and those of the old one go.
#[test]
fn a_changed_number_does_not_keep_the_old_precision() -> Result<()> {
    assert_eq!(precision_of("5.25", Some(1), None)?, Some(json!(2)));
    assert_eq!(precision_of("5", Some(1), None)?, Some(Value::Null));
    assert_eq!(precision_of("5.0", Some(1), None)?, Some(json!(1)));
    Ok(())
}

/// RM 1.2.0 `DV_PROPORTION.precision` is of the numerator and the denominator
/// both, so 12.5 to 400 states none: `400.0` would be a measurement nobody made.
#[test]
fn a_proportion_states_a_precision_both_its_numbers_have() -> Result<()> {
    let path = corpus("", "/proportion_ratio_range.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let form = Form::of(&wt);
    let field = form
        .groups
        .iter()
        .flat_map(|group| &group.fields)
        .find(|field| field.rm_type == "DV_PROPORTION")
        .context("the proportion")?;
    for (numerator, denominator, precision) in [
        ("12.5", "400", None),
        ("12.5", "400.0", Some(FlatValue::Integer(1))),
        ("12", "400", None),
    ] {
        let values = [
            ("numerator", numerator),
            ("denominator", denominator),
            ("type", "0"),
        ]
        .map(|(part, text)| (format!("{}|{part}", field.key), Some(text.to_owned())));
        let document = form
            .document(&Values::from(values), new_context(), Locale::En)
            .map_err(|error| anyhow::anyhow!("{error:?}"))?;
        let stated = document.get(&format!("{}|precision", field.key));
        assert_eq!(stated, precision.as_ref(), "{numerator} to {denominator}");
    }
    Ok(())
}

#[test]
fn a_locked_field_names_its_value_and_takes_no_other() -> Result<()> {
    let (stored, wt) = with_first_element("/dt_duration_c_duration.opt", |element| {
        element["value"]["value"] = json!("PT1.5S");
    })?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited)
        .find(|field| field.rm_type == "DV_DURATION")
        .context("the duration")?;
    let locked = field.locked.as_ref().context("a lock")?;
    assert_eq!(locked.reason, LockReason::Part);
    assert_eq!(locked.texts, ["PT1.5S"]);
    let mut values = untouched(&edited);
    assert_eq!(to_canonical_value(&edited.next(&values, &wt)?), stored);
    let input = field.inputs.first().context("an input")?;
    values.insert(input.key.clone(), Some(String::from("2")));
    match edited.next(&values, &wt) {
        Err(Unsaved::Form(Unwritten::Value { refusal, .. })) => {
            assert_eq!(refusal, Refusal::Locked);
        }
        other => panic!("not refused: {other:?}"),
    }
    Ok(())
}

#[test]
fn a_changed_form_with_an_unknown_key_is_refused() -> Result<()> {
    let (stored, wt) = below_five()?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let mut values = untouched(&edited);
    values.insert(String::from("minimal/other"), Some(String::from("x")));
    assert!(matches!(
        edited.next(&values, &wt),
        Err(Unsaved::Form(Unwritten::Unknown))
    ));
    Ok(())
}

/// Gives the two codes of each scale below `node` the numbers 1.5 and 2.0.
fn number(node: &mut WebTemplateNode) {
    if node.rm_type == "DV_SCALE" {
        let listed = node.inputs.iter_mut().flat_map(|input| &mut input.list);
        for (value, scale) in listed.zip([1.5, 2.0]) {
            value.scale = Some(scale);
        }
    }
    node.children.iter_mut().for_each(number);
}

/// No template of the corpus says which number a code of a scale stands for,
/// so the numbers are put into its Web Template here. Without them the form
/// writes no scale.
#[test]
fn a_scale_is_changed_when_its_template_numbers_its_codes() -> Result<()> {
    let path = corpus("", "/scale_list.opt")?;
    let mut wt = web_template(path.first().context("the template")?)?;
    let example = example_composition(&wt, DetailLevel::Complete)?;
    let mut stored = to_canonical_value(&composition(&example)?);
    with_hidden_parts(&mut stored);
    let stored = to_canonical_value(&composition(&stored)?);
    let is_scale = |field: &&Field| field.rm_type == "DV_SCALE";
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited).find(is_scale).context("the scale")?;
    let locked = field.locked.as_ref().context("a lock")?;
    assert_eq!(locked.reason, LockReason::Kind);

    number(&mut wt.tree);
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited).find(is_scale).context("the scale")?;
    assert_eq!(field.locked, None);
    hold("scale_list.opt", &stored, &wt, Scope::Every)
}

/// The context of a new composition of a template in English.
fn new_context() -> FlatDocument {
    let text = |text: &str| FlatValue::Text(text.to_owned());
    FlatDocument::from([
        (String::from("ctx/language"), text("en")),
        (String::from("ctx/territory"), text("NL")),
        (String::from("ctx/composer_name"), text("Sam Example")),
    ])
}

/// What an entry with a value has to say, by the end of its FLAT key
/// (Simplified Formats `master05`, `Required: yes`).
const STATEMENTS: [&str; 3] = ["/narrative", "/ism_transition/current_state", "/width"];

/// Whether the input `key` is one of a statement.
fn is_statement(key: &str) -> bool {
    let field = key.split('|').next().unwrap_or_default();
    STATEMENTS
        .iter()
        .any(|statement| field.ends_with(statement))
}

/// `values`, with a text in each statement of the entries and events they
/// stand in.
fn with_statements(form: &Form, values: &Values) -> Values {
    let mut next = values.clone();
    for field in form.groups.iter().flat_map(|group| &group.fields) {
        let Some(holder) = STATEMENTS
            .iter()
            .find_map(|statement| field.key.strip_suffix(statement))
        else {
            continue;
        };
        let holds_a_value = values.iter().any(|(key, text)| {
            text.is_some()
                && key
                    .strip_prefix(holder)
                    .is_some_and(|rest| rest.starts_with('/'))
        });
        // An entry whose statement is locked has it.
        if holds_a_value
            && field.locked.is_none()
            && let Some(stated) = filled(field, &next)
        {
            next = stated;
        }
    }
    next
}

/// The composition the posted `values` of the form of `wt` make.
fn new_composition(values: &Values, wt: &WebTemplate) -> Result<Value> {
    let form = Form::of(wt);
    let values = with_statements(&form, values);
    let document = match form.document(&values, new_context(), Locale::En) {
        Ok(document) => serde_json::to_value(document)?,
        Err(error) => anyhow::bail!("{error:?}"),
    };
    let document = document.as_object().context("a FLAT document")?;
    Ok(to_canonical_value(&rm_from_flat(document, wt, NOW)?))
}

/// A text in each input of `field`, its free text beside a code left out.
fn text_of_each(field: &Field) -> Values {
    filled(field, &Values::new()).unwrap_or_default()
}

/// A field the form draws is one it writes: over the templates of the
/// corpus, each filled field stands in the composition the document gives, and
/// one the form cannot write says so and refuses a value.
#[test]
fn each_filled_field_stands_in_a_new_composition() -> Result<()> {
    for path in corpus("", ".opt")? {
        let name = path.to_string_lossy().into_owned();
        let wt = web_template(&path)?;
        let form = Form::of(&wt);
        for field in form.groups.iter().flat_map(|group| &group.fields) {
            let mut values = Values::new();
            for input in &field.inputs {
                // `|other` is the free text beside a code, never with it.
                if input.suffix.as_deref() != Some("other") {
                    values.insert(input.key.clone(), another(field, input, None));
                }
            }
            let values = with_statements(&form, &values);
            let document = match form.document(&values, new_context(), Locale::En) {
                Ok(document) => document,
                Err(Unwritten::Value {
                    refusal: Refusal::Locked,
                    ..
                }) if field.locked.is_some() => continue,
                Err(error) => anyhow::bail!("{name} {}: {error:?}", field.key),
            };
            let Value::Object(document) = serde_json::to_value(document)? else {
                anyhow::bail!("a FLAT document is an object");
            };
            let composition = rm_from_flat(&document, &wt, NOW)
                .with_context(|| format!("{name} {}", field.key))?;
            let read = rm_to_flat(&composition, &wt)?;
            ensure!(
                !read.keys().any(|key| key.ends_with("|raw")),
                "{name} {} is a value of another class",
                field.key
            );
            ensure!(
                read.keys().any(|key| key.starts_with(field.key.as_str())),
                "{name} {} was left out",
                field.key
            );
        }
    }
    Ok(())
}

/// Simplified Formats `master05`: a typed code needs its `|value` and
/// `|terminology`, and a `DV_PARSABLE` its `|formalism`; RM
/// `DV_IDENTIFIER.id` is 1..1. A new composition and a changed one ask for each
/// of them at its own input.
#[test]
fn a_value_without_a_part_it_needs_is_refused_at_that_part() -> Result<()> {
    for (template, suffixes) in [
        (
            "/dt_coded_text_binding_sct.opt",
            &["code", "value", "terminology"][..],
        ),
        ("/dt_parsable_c_string.opt", &["value", "formalism"]),
        ("/dt_identifier_c_string.opt", &["id"]),
    ] {
        let path = corpus("", template)?;
        let wt = web_template(path.first().context("the template")?)?;
        let form = Form::of(&wt);
        let mut all = form.groups.iter().flat_map(|group| &group.fields);
        let field = all
            .find(|field| {
                ["DV_CODED_TEXT", "DV_PARSABLE", "DV_IDENTIFIER"].contains(&field.rm_type.as_str())
            })
            .context("the field")?;
        let whole = text_of_each(field);
        let stored = composition(&new_composition(&whole, &wt)?)?;
        let edited = EditedComposition::open(&stored, &wt, NOW, Locale::En)?;
        for suffix in suffixes {
            let key = format!("{}|{suffix}", field.key);
            let without = |values: &Values| {
                let mut next = values.clone();
                next.insert(key.clone(), None);
                next
            };
            let refused = Unwritten::Value {
                key: key.clone(),
                refusal: Refusal::Required,
            };
            assert_eq!(
                form.document(&without(&whole), new_context(), Locale::En)
                    .err(),
                Some(refused.clone())
            );
            match edited.next(&without(&untouched(&edited)), &wt) {
                Err(Unsaved::Form(refusal)) => assert_eq!(refusal, refused),
                other => panic!("{key} is not asked: {other:?}"),
            }
        }
    }
    Ok(())
}

/// The template `name` of the CNF set, the openEHR conformance data.
fn cnf_template(name: &str) -> Result<WebTemplate> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../docs/specs/openehr/CNF/tests/platform/robot/_resources/test_data_sets/valid_templates/minimal",
    );
    web_template(&folder.join(name))
}

/// The form of a template with one INSTRUCTION or one ACTION asks for what the
/// entry has to say, though the template constrains neither, and saves once it
/// is filled in. Without it the reader names the key the form offers.
#[test]
fn a_form_asks_for_what_an_instruction_or_an_action_has_to_say() -> Result<()> {
    for (template, statement) in [
        ("minimal_instruction.opt", "/narrative"),
        ("minimal_action_2.opt", "/ism_transition/current_state"),
    ] {
        let wt = cnf_template(template)?;
        let form = Form::of(&wt);
        let all: Vec<&Field> = form.groups.iter().flat_map(|group| &group.fields).collect();
        let asked = all
            .iter()
            .find(|field| field.key.ends_with(statement))
            .with_context(|| format!("{template} asks for no {statement}"))?;
        assert!(asked.required, "{template} {}", asked.key);

        let other = all
            .iter()
            .find(|field| field.key != asked.key && field.locked.is_none())
            .with_context(|| format!("{template} has another field"))?;
        let values = text_of_each(other);
        let stored = composition(&new_composition(&values, &wt)?)?;
        let missing: Vec<_> = validate_composition_typed(&stored, &wt)
            .into_iter()
            .filter(|found| {
                found.path.contains("narrative") || found.path.contains("current_state")
            })
            .collect();
        assert!(missing.is_empty(), "{template}: {missing:?}");

        let Ok(unsaid) = form.document(&values, new_context(), Locale::En) else {
            anyhow::bail!("{template}: the other field is written");
        };
        let Value::Object(unsaid) = serde_json::to_value(unsaid)? else {
            anyhow::bail!("a FLAT document is an object");
        };
        let refused = match rm_from_flat(&unsaid, &wt, NOW) {
            Ok(_) => anyhow::bail!("{template} was read without its {statement}"),
            Err(refused) => refused.to_string(),
        };
        assert!(refused.contains(&asked.key), "{template}: {refused}");
    }
    Ok(())
}

/// Turns the entries, events and items of `tree` around, so they stand in no
/// order a template gives them.
fn turn_around(tree: &mut Value) {
    match tree {
        Value::Object(members) => {
            for name in ["content", "items", "events"] {
                if let Some(Value::Array(entries)) = members.get_mut(name) {
                    entries.reverse();
                }
            }
            members.values_mut().for_each(turn_around);
        }
        Value::Array(entries) => entries.iter_mut().for_each(turn_around),
        _ => {}
    }
}

/// Holds a composition built from every CKM template of the corpus, at two
/// levels of detail, to `scope` of its fields.
fn hold_ckm(scope: Scope) -> Result<()> {
    let mut failed = Vec::new();
    for path in corpus("ckm", ".opt")? {
        let name = path.to_string_lossy().into_owned();
        let wt = web_template(&path)?;
        for level in [DetailLevel::Complete, DetailLevel::Required] {
            let example = example_composition(&wt, level)?;
            let mut stored = to_canonical_value(&composition(&example)?);
            if let Err(error) = hold(&name, &stored, &wt, scope) {
                failed.push(format!("{error:#}"));
            }
            if level == DetailLevel::Required {
                turn_around(&mut stored);
                if let Err(error) = hold(&name, &stored, &wt, scope) {
                    failed.push(format!("turned around: {error:#}"));
                }
            }
        }
    }
    all_hold(&failed)
}

/// A field changes only its own value, and a cleared one leaves its entry and
/// takes a value again.
#[test]
fn each_ckm_template_changes_only_where_its_form_does() -> Result<()> {
    hold_ckm(Scope::OnePerType)
}

/// The same over every field, which takes minutes.
#[test]
#[ignore = "every field of every CKM template: the nightly edit-form job runs it"]
fn every_field_of_each_ckm_template_changes_only_itself() -> Result<()> {
    hold_examples(Scope::Every)?;
    hold_ckm(Scope::Every)
}

/// A date typed as text that is none is refused at its field, and one the
/// version holds stays as it is, with its time zone.
#[test]
fn a_typed_moment_that_is_none_is_refused() -> Result<()> {
    for (template, class, held, typed, refusal) in [
        (
            "dv_date_open.opt",
            "DV_DATE",
            "2020-02",
            "03-02-2020",
            Refusal::Date,
        ),
        (
            "dv_time_open.opt",
            "DV_TIME",
            "10:11:12+01:00",
            "25:00",
            Refusal::Time,
        ),
        (
            "dv_date_time_open.opt",
            "DV_DATE_TIME",
            "2020-02-03T10:11:12+01:00",
            "2020-02-31T10:00:00+01:00",
            Refusal::DateTime,
        ),
    ] {
        let (stored, wt) = with_first_element(template, |element| {
            element["value"] = json!({"_type": class, "value": held});
        })?;
        let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
        let mut values = untouched(&edited);
        let next = edited.next(&values, &wt)?;
        assert_eq!(to_canonical_value(&next), stored, "{held}");
        let field = fields(&edited).next().context("a field")?;
        let input = field.inputs.first().context("an input")?;
        values.insert(input.key.clone(), Some(typed.to_owned()));
        let refused = edited.next(&values, &wt);
        assert!(
            matches!(&refused, Err(Unsaved::Form(Unwritten::Value { refusal: given, .. })) if *given == refusal),
            "{typed}: {refused:?}"
        );
    }
    Ok(())
}

/// A cleared value in a group is refused at its field when the template misses
/// it in the new version: the group keeps another value, or the template
/// requires the group. A group that may go does go.
#[test]
fn a_cleared_value_the_template_misses_is_refused_at_its_field() -> Result<()> {
    let missing = |composition: &Composition, wt: &WebTemplate| {
        validate_composition_typed(composition, wt)
            .iter()
            .filter(|fault| fault.kind == ValidationKind::Required)
            .count()
    };
    let (mut refused, mut saved) = (0, 0);
    for path in corpus("ckm", ".opt")? {
        let wt = web_template(&path)?;
        let typed = composition(&example_composition(&wt, DetailLevel::Complete)?)?;
        let edited = EditedComposition::open(&typed, &wt, NOW, Locale::En)?;
        let values = untouched(&edited);
        let lacking = missing(&typed, &wt);
        let in_group = |field: &&Field| {
            let clearing = field.clearing.as_ref();
            clearing.is_some_and(|clearing| !clearing.clusters.is_empty())
        };
        let fields: Vec<&Field> = fields(&edited).filter(in_group).collect();
        for field in fields.iter().step_by(fields.len().div_ceil(8).max(1)) {
            match edited.next(&cleared(field, &values), &wt) {
                Ok(next) => {
                    assert_eq!(missing(&next, &wt), lacking, "{}", field.key);
                    saved += 1;
                }
                Err(Unsaved::Form(Unwritten::Value { key, refusal })) => {
                    assert_eq!(refusal, Refusal::Required, "{key}");
                    assert!(field.inputs.iter().any(|input| input.key == key), "{key}");
                    refused += 1;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    assert!(refused > 0 && saved > 0, "{refused} refused, {saved} saved");
    Ok(())
}

/// The diagnosis of a problem list entry is cleared: the entry stays with the
/// participation and the link the form does not draw, and the form says what
/// goes and what stays.
#[test]
fn an_entry_stays_when_its_only_value_is_cleared() -> Result<()> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cdr");
    let version: Value = serde_json::from_str(&std::fs::read_to_string(
        folder.join("composition-version-1.json"),
    )?)?;
    let mut stored = version.get("data").context("a composition")?.clone();
    with_hidden_parts(&mut stored);
    with_other_names(&mut stored);
    let stored = to_canonical_value(&composition(&stored)?);
    let path = corpus("ckm", "/vital-signs.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited)
        .find(|field| field.key.contains("/pulse_heart_beat/") && field.clearing.is_some())
        .context("the pulse rate")?;
    assert!(!field.mandatory);
    let clearing = field.clearing.as_ref().context("what goes")?;
    assert_eq!(clearing.stays, "Pulse");
    assert!(clearing.parts.iter().any(|part| part == "links"));
    let next = to_canonical_value(&edited.next(&cleared(field, &untouched(&edited)), &wt)?);
    let entry = next.pointer("/content/3").context("the entry")?;
    assert_eq!(
        entry.get("other_participations"),
        stored.pointer("/content/3/other_participations")
    );
    assert_eq!(entry.pointer("/data/events/0/data/items"), None);
    Ok(())
}

/// The version holds a second temperature: the form shows the first and says
/// that there is one more. Its height is in a unit the template does not
/// list, and the field says so and takes a listed one.
#[test]
fn the_form_counts_the_values_it_does_not_show() -> Result<()> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cdr");
    let version: Value = serde_json::from_str(&std::fs::read_to_string(
        folder.join("composition-version-1.json"),
    )?)?;
    let stored = version.get("data").context("a composition")?;
    let path = corpus("ckm", "/vital-signs.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let edited = EditedComposition::open(&composition(stored)?, &wt, NOW, Locale::En)?;
    let more: Vec<usize> = edited
        .form()
        .groups
        .iter()
        .map(|group| group.more)
        .collect();
    assert_eq!(more.first(), Some(&1));
    assert_eq!(more.iter().sum::<usize>(), 1);
    let locked: Vec<&Locked> = fields(&edited)
        .filter_map(|field| field.locked.as_ref())
        .collect();
    assert_eq!(locked, Vec::<&Locked>::new());
    let refused: Vec<&Unlisted> = fields(&edited)
        .filter_map(|field| field.unlisted.as_ref())
        .collect();
    assert_eq!(refused.len(), 1);
    let height = refused.first().context("the height")?;
    assert!(height.key.ends_with("|units"), "{}", height.key);
    assert_eq!(
        (height.value.as_str(), height.label.as_str()),
        ("[ft_i]", "[ft_i]")
    );

    let mut values = untouched(&edited);
    assert_eq!(edited.unlisted(&values), [height.key.as_str()]);
    values.insert(height.key.clone(), Some(String::from("cm")));
    assert_eq!(edited.unlisted(&values), Vec::<&str>::new());
    let next = to_canonical_value(&edited.next(&values, &wt)?);
    let units = next.pointer("/content/2/data/events/0/data/items/0/value/units");
    assert_eq!(units, Some(&json!("cm")));
    Ok(())
}

/// The template lists the codes `ABC` and `OPQ` of `local`. A stored code
/// outside that list, or one of another terminology in the spelling of a
/// listed one, stays as it is until the person picks a listed code.
#[test]
fn a_stored_code_the_template_refuses_is_replaced_by_a_listed_one() -> Result<()> {
    for (terminology, code, value, label) in [
        ("local", "XYZ", "XYZ", "Old (XYZ)"),
        ("openehr", "ABC", "openehr::ABC", "Old (openehr::ABC)"),
    ] {
        let (stored, wt) = with_first_element("/dt_coded_text_c_code_phrase.opt", |element| {
            element["value"] = json!({
                "_type": "DV_CODED_TEXT",
                "value": "Old",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology},
                    "code_string": code,
                },
            });
        })?;
        let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
        let field = fields(&edited)
            .find(|field| field.unlisted.is_some())
            .with_context(|| format!("{terminology}::{code} is not refused"))?;
        assert_eq!(field.locked, None);
        let refused = field.unlisted.as_ref().context("the refused code")?;
        assert_eq!(
            (refused.value.as_str(), refused.label.as_str()),
            (value, label)
        );

        let mut values = untouched(&edited);
        assert_eq!(values.get(&refused.key), Some(&Some(value.to_owned())));
        assert_eq!(edited.unlisted(&values), [refused.key.as_str()]);
        assert_eq!(
            to_canonical_value(&edited.next(&values, &wt)?),
            stored,
            "nothing is corrected without the person"
        );
        values.insert(refused.key.clone(), Some(String::from("ABC")));
        assert_eq!(edited.unlisted(&values), Vec::<&str>::new());
        let next = edited.next(&values, &wt)?;
        let element = first_element(&to_canonical_value(&next))?;
        let chosen = &element["value"]["defining_code"];
        assert_eq!(chosen["code_string"], "ABC");
        assert_eq!(chosen["terminology_id"]["value"], "local");
        let again = EditedComposition::open(&next, &wt, NOW, Locale::En)?;
        assert!(fields(&again).all(|field| field.unlisted.is_none()));
    }
    Ok(())
}

/// RM ehr `entry.adoc`, `Is_archetype_root`: a draft may lack the
/// `archetype_details` of an entry, and the finished version states them from
/// the entry's own archetype id.
#[test]
fn a_finished_draft_states_the_archetype_of_each_entry() -> Result<()> {
    let path = corpus("ckm", "/vital-signs.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let example = example_composition(&wt, DetailLevel::Complete)?;
    let mut stored = to_canonical_value(&composition(&example)?);
    let entry = stored
        .pointer_mut("/content/0")
        .and_then(Value::as_object_mut)
        .context("an entry")?;
    entry.remove("archetype_details");
    let open =
        || EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En).context("opens");
    let edited = open()?.with_draft(true);
    let values = untouched(&edited);
    assert_eq!(to_canonical_value(&edited.next(&values, &wt)?), stored);

    let finished = to_canonical_value(&open()?.next(&values, &wt)?);
    let text = |at: &str| finished.pointer(at).and_then(Value::as_str);
    let id = text("/content/0/archetype_node_id");
    assert!(id.is_some());
    assert_eq!(text("/content/0/archetype_details/archetype_id/value"), id);
    assert_eq!(
        text("/content/0/archetype_details/rm_version"),
        text("/archetype_details/rm_version")
    );
    let mut without = finished.clone();
    if let Some(entry) = without
        .pointer_mut("/content/0")
        .and_then(Value::as_object_mut)
    {
        entry.remove("archetype_details");
    }
    assert_eq!(without, stored, "nothing else changes");
    Ok(())
}

/// An event another client stored without its value: the form shows the field
/// empty, takes a value for it and leaves the event its time.
#[test]
fn an_event_stored_without_its_value_takes_one() -> Result<()> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cdr");
    let version: Value = serde_json::from_str(&std::fs::read_to_string(
        folder.join("composition-version-1.json"),
    )?)?;
    let mut stored = version.get("data").context("a composition")?.clone();
    let tree = "/content/1/data/events/0/data";
    stored
        .pointer_mut(tree)
        .and_then(Value::as_object_mut)
        .context("the tree of the weight")?
        .remove("items");
    let path = corpus("ckm", "/vital-signs.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let field = fields(&edited)
        .find(|field| field.key.ends_with("/weight"))
        .context("the weight")?;
    let mut values = untouched(&edited);
    values.insert(format!("{}|magnitude", field.key), Some(String::from("70")));
    values.insert(format!("{}|units", field.key), Some(String::from("kg")));
    let next = to_canonical_value(&edited.next(&values, &wt)?);
    let event = next
        .pointer("/content/1/data/events/0")
        .context("the event")?;
    assert_eq!(
        event.get("time"),
        stored.pointer("/content/1/data/events/0/time")
    );
    assert_eq!(
        event.pointer("/data/items/0/value/magnitude"),
        Some(&json!(70.0))
    );
    Ok(())
}

/// Whether the template of `field` has an earlier node like it.
fn is_twin(field: &Field) -> bool {
    field.unread == Some(LockReason::Twin)
}

/// `key` without the bound of an interval at its end, `None` for no bound.
fn interval_of(key: &str) -> Option<&str> {
    key.strip_suffix("/lower")
        .or_else(|| key.strip_suffix("/upper"))
}

/// Two kinds of value for one element are refused at the field, for every
/// pair in the CKM templates, and each pair is one the templates have: two
/// fields of one path that are no two bounds of an interval.
#[test]
fn a_new_composition_takes_one_kind_of_value_for_an_element() -> Result<()> {
    let mut pairs = 0_usize;
    for path in corpus("ckm", ".opt")? {
        let name = path.to_string_lossy().into_owned();
        let wt = web_template(&path)?;
        let form = Form::of(&wt);
        let paths: BTreeMap<String, &str> = form_fields(&wt)
            .into_iter()
            .map(|field| {
                let path = field.node.aql_path.as_str();
                (field.key, interval_of(path).unwrap_or(path))
            })
            .collect();
        let all: Vec<&Field> = form.groups.iter().flat_map(|group| &group.fields).collect();
        for (at, one) in all.iter().enumerate() {
            for other in all.iter().skip(at).skip(1) {
                let of_one_element = one.other_kinds.contains(&other.key);
                let bounds_of_one = interval_of(&one.key)
                    .is_some_and(|interval| interval_of(&other.key) == Some(interval));
                let of_one_path = paths.get(&one.key) == paths.get(&other.key)
                    && !is_twin(one)
                    && !is_twin(other)
                    && !bounds_of_one;
                assert!(
                    of_one_element == of_one_path || is_twin(one) || is_twin(other),
                    "{name} {} {}",
                    one.key,
                    other.key
                );
                if !of_one_element || one.locked.is_some() || other.locked.is_some() {
                    continue;
                }
                pairs += 1;
                let mut values = text_of_each(one);
                values.append(&mut text_of_each(other));
                match form.document(&values, new_context(), Locale::En) {
                    Err(Unwritten::Value {
                        refusal: Refusal::Taken,
                        key,
                    }) => assert!(key.starts_with(&other.key), "{name} {key}"),
                    answer => anyhow::bail!("{name} {} {}: {answer:?}", one.key, other.key),
                }
            }
        }
    }
    assert!(pairs >= 129, "{pairs} pairs");
    Ok(())
}

/// An element that repeats, stored once with each of two kinds of value: the
/// form shows the first, says there is one more, and changes the first alone,
/// whichever kind stands first.
#[test]
fn a_repeated_element_of_two_kinds_keeps_the_one_the_form_does_not_show() -> Result<()> {
    let mut held = 0_usize;
    for path in corpus("ckm", ".opt")? {
        let wt = web_template(&path)?;
        let form = Form::of(&wt);
        let all: Vec<&Field> = form
            .groups
            .iter()
            .flat_map(|group| &group.fields)
            .filter(|field| field.locked.is_none() && field.unread.is_none())
            .collect();
        for one in &all {
            let element = one.key.rsplit_once('/').map(|(element, _)| element);
            if !element.is_some_and(|element| element.ends_with(":0")) {
                continue;
            }
            let Some(other) = all
                .iter()
                .find(|other| one.other_kinds.contains(&other.key))
            else {
                continue;
            };
            let at = || format!("{} {}", path.display(), one.key);
            let mut stored = new_composition(&text_of_each(one), &wt).with_context(at)?;
            let second = new_composition(&text_of_each(other), &wt).with_context(at)?;
            ensure!(
                add_beside_first_element(&mut stored, &first_element(&second)?),
                "{} stands in no list",
                at()
            );
            let stored = to_canonical_value(&composition(&stored)?);
            let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)
                .with_context(at)?;
            let more: usize = edited.form().groups.iter().map(|group| group.more).sum();
            ensure!(more == 1, "{} counts {more}", at());
            let values = untouched(&edited);
            let next = to_canonical_value(&edited.next(&values, &wt).with_context(at)?);
            ensure!(next == stored, "{} untouched", at());
            let field = fields(&edited)
                .find(|field| field.key == one.key)
                .context("the field")?;
            if let Some(values) = changed(field, &values) {
                let next = to_canonical_value(&edited.next(&values, &wt).with_context(at)?);
                holds_to_one_value(&stored, &next).with_context(at)?;
            }
            held += 1;
        }
    }
    assert!(held > 0, "no element of two kinds repeats");
    Ok(())
}

/// Puts `second` behind the first element of `tree`, in the list it is in.
fn add_beside_first_element(tree: &mut Value, second: &Value) -> bool {
    match tree {
        Value::Array(entries) => {
            let is_element =
                |entry: &Value| entry.get("_type").and_then(Value::as_str) == Some("ELEMENT");
            if let Some(at) = entries.iter().position(is_element) {
                entries.insert(at.saturating_add(1), second.clone());
                return true;
            }
            entries
                .iter_mut()
                .any(|entry| add_beside_first_element(entry, second))
        }
        Value::Object(members) => members
            .values_mut()
            .any(|below| add_beside_first_element(below, second)),
        _ => false,
    }
}

/// A template that has one node twice: the edit form fills the first and says
/// at the second why it does not.
#[test]
fn the_second_of_two_alike_nodes_is_locked_in_the_edit_form() -> Result<()> {
    let path = corpus("ckm", "/poisoning-case-investigation.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let stored = composition(&example_composition(&wt, DetailLevel::Required)?)?;
    let edited = EditedComposition::open(&stored, &wt, NOW, Locale::En)?;
    let twins: Vec<&Field> = fields(&edited).filter(|field| is_twin(field)).collect();
    assert_ne!(twins.len(), 0);
    for field in twins {
        let locked = field.locked.as_ref().context("a lock")?;
        assert_eq!(locked.reason, LockReason::Twin, "{}", field.key);
    }
    Ok(())
}

/// The kinds of value of an element and the bounds of its interval go by the
/// name of the element, and the bound that is not stored takes no value.
#[test]
fn a_kind_of_value_goes_by_the_name_of_its_element() -> Result<()> {
    let path = corpus("ckm", "/eprescription-fhir.opt")?;
    let wt = web_template(path.first().context("the template")?)?;
    let form = Form::of(&wt);
    let rates: Vec<&Field> = form
        .groups
        .iter()
        .flat_map(|group| &group.fields)
        .filter(|field| field.key.contains("/infusion_administration_rate/"))
        .collect();
    assert_eq!(rates.len(), 2);
    for field in rates {
        assert_eq!(field.label, "Infusion administration rate");
    }
    Ok(())
}

/// An interval stored with one bound is one value: neither bound is changed.
#[test]
fn an_interval_with_one_bound_is_locked_whole() -> Result<()> {
    let (stored, wt) = with_first_element("/interval_count_open.opt", |element| {
        element["value"] = json!({
            "_type": "DV_INTERVAL",
            "upper": {"_type": "DV_COUNT", "magnitude": 5},
            "upper_included": true,
            "lower_included": false,
            "lower_unbounded": true,
            "upper_unbounded": false,
        });
    })?;
    let edited = EditedComposition::open(&composition(&stored)?, &wt, NOW, Locale::En)?;
    let locked: Vec<bool> = fields(&edited)
        .filter(|field| interval_of(&field.key).is_some())
        .map(|field| field.locked.is_some())
        .collect();
    assert_eq!(locked, [true, true]);
    assert_eq!(
        to_canonical_value(&edited.next(&untouched(&edited), &wt)?),
        stored
    );
    Ok(())
}

/// The form asks an interval from its lower bound to its upper one, in
/// whatever order the Web Template has them.
#[test]
fn the_lower_bound_of_an_interval_stands_before_the_upper_one() -> Result<()> {
    let mut intervals = 0_usize;
    let mut files = corpus("ckm", ".opt")?;
    files.extend(corpus("", ".opt")?);
    for path in files {
        let form = Form::of(&web_template(&path)?);
        for group in &form.groups {
            let keys: Vec<&str> = group
                .fields
                .iter()
                .map(|field| field.key.as_str())
                .collect();
            for (at, key) in keys.iter().enumerate() {
                let Some(interval) = key.strip_suffix("/upper") else {
                    continue;
                };
                let before = at.checked_sub(1).and_then(|before| keys.get(before));
                assert_eq!(before, Some(&format!("{interval}/lower").as_str()));
                intervals += 1;
            }
        }
    }
    assert_ne!(intervals, 0);
    Ok(())
}
