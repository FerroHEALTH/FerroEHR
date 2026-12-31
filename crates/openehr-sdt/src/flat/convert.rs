// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! COMPOSITION ⇄ FLAT and STRUCTURED, and FLAT ⇄ STRUCTURED.
//!
//! All go through the simplified tree ([`crate::flat::sim`]); the `rm_*` entry
//! points work on the typed COMPOSITION, the canonical-JSON ones are unchecked
//! projections. `now` is the `ctx/time` default (`master04 §Context`).

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::access;
use serde_json::{Map, Value};

use crate::flat::build::{self, BuildOptions};
use crate::flat::error::FlatError;
use crate::flat::flatten;
use crate::flat::room::{MAX_ANSWER_BYTES, MAX_REPEATED_BYTES, Room};
use crate::flat::sim::flat::{self, FlatText};
use crate::flat::sim::structured::{self, StructuredText};
use crate::flat::typed;
use crate::flat::webtemplate::model::WebTemplate;

/// FLAT document → canonical-JSON COMPOSITION.
///
/// # Errors
/// Path-syntax, unknown-identifier, datum, and context errors per
/// [`FlatError`].
pub fn composition_from_flat(
    doc: &Map<String, Value>,
    wt: &WebTemplate,
    now: &str,
) -> Result<Value, FlatError> {
    let tree = flat::parse_flat(doc)?;
    let built = build::composition_tree(
        &tree,
        wt,
        now,
        &BuildOptions::for_template(wt),
        &Room::of(MAX_REPEATED_BYTES),
    )?;
    Ok(typed::render(&*built))
}

/// FLAT document → typed COMPOSITION.
///
/// # Errors
/// As [`composition_from_flat`].
pub fn rm_from_flat(
    doc: &Map<String, Value>,
    wt: &WebTemplate,
    now: &str,
) -> Result<Composition, FlatError> {
    let tree = flat::parse_flat(doc)?;
    build::build_composition(&tree, wt, now)
}

/// FLAT document → canonical-JSON COMPOSITION for a submitted body, with the
/// master04 §Validation input checks.
///
/// # Errors
/// Everything [`composition_from_flat`] refuses, plus
/// [`FlatError::MissingContext`] and [`FlatError::CodeNotInValueSet`].
pub fn submitted_composition_from_flat(
    doc: &Map<String, Value>,
    wt: &WebTemplate,
    now: &str,
) -> Result<Value, FlatError> {
    submitted_composition_from_tree(
        &flat::parse_flat(doc)?,
        wt,
        now,
        &Room::of(MAX_REPEATED_BYTES),
    )
}

/// A parsed FLAT or STRUCTURED document → canonical-JSON COMPOSITION for a
/// submitted body, which may lack what the RM demands: the form of an
/// incomplete version (RM common master06 §Incomplete Content).
///
/// What the build repeats of the template and of `ctx/` is taken from `names`, which the
/// documents of one CONTRIBUTION share.
///
/// # Errors
/// As [`submitted_composition_from_flat`].
pub fn submitted_composition_from_tree(
    tree: &crate::flat::sim::SimDocument,
    wt: &WebTemplate,
    now: &str,
    names: &Room,
) -> Result<Value, FlatError> {
    let options = BuildOptions::for_template(wt);
    Ok(typed::render(&*submitted_tree(
        tree, wt, now, &options, names,
    )?))
}

/// [`submitted_composition_from_tree`] for a document of RM 1.1.0, which types
/// `GENERIC_ENTRY.data` as an `ITEM_TREE` (RM integration, SPECRM-18).
///
/// The value is not checked against that release; its strict reader does.
///
/// # Errors
/// As [`submitted_composition_from_flat`].
pub fn submitted_released_from_tree(
    tree: &crate::flat::sim::SimDocument,
    wt: &WebTemplate,
    now: &str,
    names: &Room,
) -> Result<Value, FlatError> {
    let mut options = BuildOptions::for_template(wt);
    options.released_entries = true;
    let mut built = typed::render(&*submitted_tree(tree, wt, now, &options, names)?);
    name_released_entries(&mut built);
    Ok(built)
}

/// Names the `CLUSTER` each `GENERIC_ENTRY` of `value` holds the `ITEM_TREE` it
/// stands for ([`BuildOptions::released_entries`]).
fn name_released_entries(value: &mut Value) {
    match value {
        Value::Object(members) => {
            if members.get("_type").and_then(Value::as_str) == Some("GENERIC_ENTRY")
                && let Some(class) = members
                    .get_mut("data")
                    .and_then(|data| data.get_mut("_type"))
                && class == "CLUSTER"
            {
                *class = Value::from("ITEM_TREE");
            }
            members.values_mut().for_each(name_released_entries);
        }
        Value::Array(items) => items.iter_mut().for_each(name_released_entries),
        _ => {}
    }
}

/// FLAT document → typed COMPOSITION for a submitted body.
///
/// # Errors
/// As [`submitted_composition_from_flat`].
pub fn submitted_rm_from_flat(
    doc: &Map<String, Value>,
    wt: &WebTemplate,
    now: &str,
) -> Result<Composition, FlatError> {
    submitted_rm_from_tree(&flat::parse_flat(doc)?, wt, now)
}

/// A parsed FLAT or STRUCTURED document → typed COMPOSITION for a submitted
/// body, over a tree read from the wire text ([`flat::parse_flat_text`]).
///
/// # Errors
/// As [`submitted_composition_from_flat`].
pub fn submitted_rm_from_tree(
    tree: &crate::flat::sim::SimDocument,
    wt: &WebTemplate,
    now: &str,
) -> Result<Composition, FlatError> {
    Ok(access::finish(submitted_tree(
        tree,
        wt,
        now,
        &BuildOptions::for_template(wt),
        &Room::of(MAX_REPEATED_BYTES),
    )?)?)
}

/// The tree a submitted body builds, the master04 §Validation input checks
/// run after the build's syntax refusals and before the RM's own.
///
/// # Errors
/// The build's refusals, [`FlatError::MissingContext`] and
/// [`FlatError::CodeNotInValueSet`].
fn submitted_tree(
    tree: &crate::flat::sim::SimDocument,
    wt: &WebTemplate,
    now: &str,
    options: &BuildOptions<'_>,
    names: &Room,
) -> Result<typed::Obj, FlatError> {
    match build::composition_tree(tree, wt, now, options, names) {
        Ok(built) => {
            require_input_valid(tree, wt)?;
            Ok(built)
        }
        Err(e @ (FlatError::Rm(_) | FlatError::RawDecode { .. })) => {
            require_input_valid(tree, wt)?;
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// The master04 §Validation input checks of a submitted body: mandatory
/// context fields and resolvable coded bindings.
fn require_input_valid(
    tree: &crate::flat::sim::SimDocument,
    wt: &WebTemplate,
) -> Result<(), FlatError> {
    if let Some(m) = crate::flat::validation::validate_context(tree).first() {
        let field = if m.path.ends_with("territory") {
            "territory"
        } else {
            "language"
        };
        return Err(FlatError::MissingContext(field));
    }
    if let Some((path, code)) = crate::flat::validation::unresolvable_coded_leaf(tree, wt) {
        return Err(FlatError::CodeNotInValueSet { path, code });
    }
    Ok(())
}

/// Canonical-JSON COMPOSITION → FLAT document.
///
/// # Errors
/// [`FlatError::Conversion`] when `composition` is not a JSON object,
/// [`FlatError::ContentWithoutPath`] for content no path of `wt` reaches, and
/// [`FlatError::TooLarge`] for a text past [`MAX_ANSWER_BYTES`].
pub fn composition_to_flat(
    composition: &Value,
    wt: &WebTemplate,
) -> Result<Map<String, Value>, FlatError> {
    let room = Room::of(MAX_ANSWER_BYTES);
    let tree = flatten::flatten_composition(composition, wt, &room)?;
    room.json(&FlatText(&tree))?;
    Ok(flat::emit_flat(&tree))
}

/// Typed COMPOSITION → FLAT JSON text, the text of [`rm_to_flat`].
///
/// # Errors
/// [`FlatError::ContentWithoutPath`] for content no path of `wt` reaches, and
/// [`FlatError::TooLarge`] for a text past [`MAX_ANSWER_BYTES`].
pub fn rm_to_flat_text(composition: &Composition, wt: &WebTemplate) -> Result<String, FlatError> {
    let room = Room::of(MAX_ANSWER_BYTES);
    room.json(&FlatText(&flatten::flatten_typed(composition, wt, &room)?))
}

/// Typed COMPOSITION → FLAT document, read with no canonical-JSON value.
///
/// # Errors
/// As [`rm_to_flat_text`].
pub fn rm_to_flat(
    composition: &Composition,
    wt: &WebTemplate,
) -> Result<Map<String, Value>, FlatError> {
    let room = Room::of(MAX_ANSWER_BYTES);
    let tree = flatten::flatten_typed(composition, wt, &room)?;
    room.json(&FlatText(&tree))?;
    Ok(flat::emit_flat(&tree))
}

/// STRUCTURED document → canonical-JSON COMPOSITION.
///
/// # Errors
/// Structure, unknown-identifier, datum, and context errors per
/// [`FlatError`].
pub fn composition_from_structured(
    doc: &Value,
    wt: &WebTemplate,
    now: &str,
) -> Result<Value, FlatError> {
    let tree = structured::parse_structured(doc)?;
    let built = build::composition_tree(
        &tree,
        wt,
        now,
        &BuildOptions::for_template(wt),
        &Room::of(MAX_REPEATED_BYTES),
    )?;
    Ok(typed::render(&*built))
}

/// STRUCTURED document → typed COMPOSITION.
///
/// # Errors
/// As [`composition_from_structured`].
pub fn rm_from_structured(
    doc: &Value,
    wt: &WebTemplate,
    now: &str,
) -> Result<Composition, FlatError> {
    let tree = structured::parse_structured(doc)?;
    build::build_composition(&tree, wt, now)
}

/// STRUCTURED document → canonical-JSON COMPOSITION for a submitted body.
///
/// # Errors
/// Everything [`composition_from_structured`] refuses, plus
/// [`FlatError::MissingContext`] and [`FlatError::CodeNotInValueSet`].
pub fn submitted_composition_from_structured(
    doc: &Value,
    wt: &WebTemplate,
    now: &str,
) -> Result<Value, FlatError> {
    submitted_composition_from_tree(
        &structured::parse_structured(doc)?,
        wt,
        now,
        &Room::of(MAX_REPEATED_BYTES),
    )
}

/// STRUCTURED document → typed COMPOSITION for a submitted body.
///
/// # Errors
/// As [`submitted_composition_from_structured`].
pub fn submitted_rm_from_structured(
    doc: &Value,
    wt: &WebTemplate,
    now: &str,
) -> Result<Composition, FlatError> {
    submitted_rm_from_tree(&structured::parse_structured(doc)?, wt, now)
}

/// Canonical-JSON COMPOSITION → STRUCTURED document.
///
/// # Errors
/// As [`composition_to_flat`].
pub fn composition_to_structured(
    composition: &Value,
    wt: &WebTemplate,
) -> Result<Value, FlatError> {
    let room = Room::of(MAX_ANSWER_BYTES);
    let tree = flatten::flatten_composition(composition, wt, &room)?;
    room.json(&StructuredText(&tree))?;
    Ok(structured::emit_structured(&tree))
}

/// Typed COMPOSITION → STRUCTURED document, read with no canonical-JSON
/// value.
///
/// # Errors
/// As [`rm_to_flat_text`].
pub fn rm_to_structured(composition: &Composition, wt: &WebTemplate) -> Result<Value, FlatError> {
    let room = Room::of(MAX_ANSWER_BYTES);
    let tree = flatten::flatten_typed(composition, wt, &room)?;
    room.json(&StructuredText(&tree))?;
    Ok(structured::emit_structured(&tree))
}

/// Typed COMPOSITION → STRUCTURED JSON text, the text of [`rm_to_structured`].
///
/// # Errors
/// As [`rm_to_flat_text`].
pub fn rm_to_structured_text(
    composition: &Composition,
    wt: &WebTemplate,
) -> Result<String, FlatError> {
    let room = Room::of(MAX_ANSWER_BYTES);
    room.json(&StructuredText(&flatten::flatten_typed(
        composition,
        wt,
        &room,
    )?))
}

/// FLAT document of a party template → canonical-JSON party.
///
/// # Errors
/// Path-syntax errors, plus everything [`build::build_party`] refuses.
pub fn party_from_flat(
    doc: &Map<String, Value>,
    wt: &WebTemplate,
    options: &BuildOptions<'_>,
) -> Result<Value, FlatError> {
    let tree = flat::parse_flat(doc)?;
    build::build_party(&tree, wt, options)
}

/// STRUCTURED document of a party template → canonical-JSON party.
///
/// # Errors
/// Structure errors, plus everything [`build::build_party`] refuses.
pub fn party_from_structured(
    doc: &Value,
    wt: &WebTemplate,
    options: &BuildOptions<'_>,
) -> Result<Value, FlatError> {
    let tree = structured::parse_structured(doc)?;
    build::build_party(&tree, wt, options)
}

/// FLAT → STRUCTURED, the pure template-free transform
/// (`master04 §Flat to Structured`).
///
/// # Errors
/// [`FlatError::MalformedPath`] on an invalid key.
pub fn flat_to_structured(doc: &Map<String, Value>) -> Result<Value, FlatError> {
    Ok(structured::emit_structured(&flat::parse_flat(doc)?))
}

/// STRUCTURED → FLAT, the pure template-free transform
/// (`master04 §Structured to Flat`).
///
/// # Errors
/// [`FlatError::Conversion`]/[`FlatError::MalformedPath`] on an invalid
/// document, [`FlatError::TooLarge`] for a result past [`MAX_ANSWER_BYTES`].
pub fn structured_to_flat(doc: &Value) -> Result<Map<String, Value>, FlatError> {
    let tree = structured::parse_structured(doc)?;
    Room::of(MAX_ANSWER_BYTES).json(&FlatText(&tree))?;
    Ok(flat::emit_flat(&tree))
}
