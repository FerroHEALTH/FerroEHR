// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The internal simplified-instance model.
//!
//! FLAT and STRUCTURED are views of one tree
//! (`simplified_formats/master04-basic_concepts.adoc` §Format variants,
//! §Conversion Between Formats), each a codec ([`flat`], [`structured`]).
//!
//! A node holds its `|suffix` datum parts (`""` for the bare value), its
//! children with their `:i` indexing, and an optional `|raw` datum.
//!
//! NOTE: no openEHR spec governs a bare STRUCTURED value beside suffixed parts:
//! the `""` key is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

pub mod doc;
pub mod flat;
pub mod structured;

use std::borrow::Cow;

use indexmap::IndexMap;
use openehr_rm::v1_2::access::RmObject;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::flat::error::FlatError;
use crate::flat::room::Room;

/// The most nodes one document that is read makes, the empty places below a high
/// index among them (no openEHR spec governs this: our own resource bound).
pub const MAX_NODES: usize = 250_000;

/// The occurrences of one child segment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SimChild {
    /// Whether FLAT keys for this child carry `:i` indices (`master04 §Instance
    /// Indexing`).
    pub indexed: bool,
    /// The occurrences, in instance order.
    pub occurrences: Vec<SimNode>,
}

impl SimChild {
    /// The occurrence at position `i`, created (with any intermediate
    /// placeholder occurrences) if absent.
    #[expect(
        clippy::as_conversions,
        clippy::indexing_slicing,
        reason = "the loop immediately below grows `occurrences` until `len() > i`, so the index is in bounds by construction (the u32 → usize widening is lossless on every supported target); the fn returns `&mut SimNode`, not an Option"
    )]
    fn place(&mut self, i: u32) -> &mut SimNode {
        let i = i as usize;
        while self.occurrences.len() <= i {
            self.occurrences.push(SimNode::default());
        }
        &mut self.occurrences[i]
    }

    /// `place` for the `key` of a document that is being read, which
    /// takes each node it makes from `nodes` first.
    ///
    /// # Errors
    /// [`FlatError::MalformedPath`] when `nodes` has too few left.
    fn place_within(&mut self, i: u32, nodes: &Room, key: &str) -> Result<&mut SimNode, FlatError> {
        let needed = usize::try_from(i).unwrap_or(usize::MAX).saturating_add(1);
        if !nodes.take(needed.saturating_sub(self.occurrences.len())) {
            return Err(FlatError::MalformedPath {
                path: key.to_owned(),
                reason: format!(
                    "the document has more than {} nodes, the empty places below an instance \
                     index included",
                    nodes.limit()
                ),
            });
        }
        Ok(self.place(i))
    }
}

/// The `|raw` datum of a node (`master04 §Raw canonical JSON`): an RM object
/// carried whole, in the form the side that made it holds.
#[derive(Debug)]
pub enum RawDatum {
    /// A typed object, flattened from a typed COMPOSITION.
    Rm(Box<dyn RmObject>),
    /// The canonical JSON text a FLAT document carries, read where the build
    /// meets it.
    Text(Box<RawValue>),
    /// The canonical-JSON value a STRUCTURED document, a parsed FLAT map or a
    /// canonical-JSON flatten carries.
    Json(Value),
}

impl RawDatum {
    /// The canonical-JSON value of the datum, for a wire form that is a
    /// value; `None` for an object no `|raw` output carries, or text that
    /// does not parse.
    #[must_use]
    pub fn to_value(&self) -> Option<Value> {
        match self {
            Self::Rm(object) => crate::flat::typed::canonical_of(&**object).ok(),
            // NOTE: the text came from a parsed document, so it is JSON; a failure reads as absent.
            Self::Text(text) => serde_json::from_str(text.get()).ok(),
            Self::Json(value) => Some(value.clone()),
        }
    }
}

impl Clone for RawDatum {
    fn clone(&self) -> Self {
        match self {
            Self::Rm(object) => Self::Rm(object.clone_box()),
            Self::Text(text) => Self::Text(text.clone()),
            Self::Json(value) => Self::Json(value.clone()),
        }
    }
}

impl PartialEq for RawDatum {
    /// Two datums are equal when they carry the same canonical JSON, in
    /// whatever form each holds it.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a.get() == b.get(),
            (Self::Json(a), Self::Json(b)) => a == b,
            _ => self.to_value() == other.to_value(),
        }
    }
}

/// What a JSON value is, for a refusal that never repeats the value itself.
fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a text",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// One node of a simplified data instance.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SimNode {
    /// Datum parts keyed by printed suffix chain; `""` is the bare value. A
    /// chain the emitters write is a `'static` name, held with no copy.
    pub attrs: IndexMap<Cow<'static, str>, Value>,
    /// The `|raw` datum, the RM object the node carries whole.
    pub raw: Option<RawDatum>,
    /// Child segments in first-seen (or template) order.
    pub children: IndexMap<String, SimChild>,
}

impl SimNode {
    /// Whether this node carries nothing at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.attrs.is_empty() && self.raw.is_none() && self.children.is_empty()
    }

    /// Whether this node is a bare-only leaf, serialized as a plain scalar in
    /// STRUCTURED (`master04 §Structured format`).
    #[must_use]
    pub fn is_bare_leaf(&self) -> bool {
        self.children.is_empty()
            && self.raw.is_none()
            && self.attrs.len() == 1
            && self.attrs.contains_key("")
    }

    /// Sets the datum part `chain` to `value`: the `|raw` datum when the
    /// chain is `raw`, a part of [`Self::attrs`] otherwise.
    pub fn put_datum(&mut self, chain: impl Into<Cow<'static, str>>, value: Value) {
        let chain = chain.into();
        if chain == "raw" {
            self.raw = Some(RawDatum::Json(value));
        } else {
            self.attrs.insert(chain, value);
        }
    }

    /// Refuses the datum part `chain` when the node holds one already, `key`
    /// being what the document calls it.
    ///
    /// No openEHR spec governs a place given twice: our own design refuses it, for
    /// keeping either value loses the other.
    ///
    /// # Errors
    /// [`FlatError::GivenTwice`] when it does.
    pub(crate) fn free(&self, chain: &str, key: &str) -> Result<(), FlatError> {
        let held = if chain == "raw" {
            self.raw.is_some()
        } else {
            self.attrs.contains_key(chain)
        };
        if held {
            return Err(FlatError::GivenTwice {
                path: key.to_owned(),
            });
        }
        Ok(())
    }

    /// The bare (suffix-less) datum, if any.
    #[must_use]
    pub fn bare(&self) -> Option<&Value> {
        self.attrs.get("")
    }

    /// The text of the datum `key` (`""` for the bare value), `None` when the
    /// document gives none.
    ///
    /// # Errors
    /// [`FlatError::InvalidValue`] for a number, boolean, array or object where
    /// master05 types the key a String (master04 §Validation, "Data types match
    /// expected types").
    pub fn text(&self, key: &str) -> Result<Option<&str>, FlatError> {
        match self.attrs.get(key) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(other) => Err(FlatError::InvalidValue {
                path: if key.is_empty() {
                    String::new()
                } else {
                    format!("|{key}")
                },
                reason: format!("takes a text, and this is {}", json_kind(other)),
            }),
        }
    }

    /// The flag under the suffix `key`, `None` when the document gives none.
    ///
    /// # Errors
    /// [`FlatError::InvalidValue`] for any value but a boolean, which master05
    /// types the key as (master04 §Validation, "Data types match expected
    /// types").
    pub fn flag(&self, key: &str) -> Result<Option<bool>, FlatError> {
        match self.attrs.get(key) {
            None => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(other) => Err(FlatError::InvalidValue {
                path: format!("|{key}"),
                reason: format!("takes a boolean, and this is {}", json_kind(other)),
            }),
        }
    }

    /// The child occurrence at `name`/`index`, created if absent; an explicit index
    /// marks the child indexed ([`Self::place_mut`] does not).
    pub fn occurrence_mut(&mut self, name: &str, index: Option<u32>) -> &mut SimNode {
        let child = self.child_mut(name);
        if index.is_some() {
            child.indexed = true;
        }
        child.place(index.unwrap_or(0))
    }

    /// [`Self::occurrence_mut`] as [`SimChild::place_within`] makes it.
    ///
    /// # Errors
    /// As [`SimChild::place_within`].
    fn occurrence_within(
        &mut self,
        name: &str,
        index: Option<u32>,
        nodes: &Room,
        key: &str,
    ) -> Result<&mut SimNode, FlatError> {
        let child = self.child_mut(name);
        child.indexed |= index.is_some();
        child.place_within(index.unwrap_or(0), nodes, key)
    }

    /// The child `name`, created empty if absent.
    ///
    /// A document in tree order asks for the child it added last until it is
    /// done with it, so that one is found with no hash of the name.
    #[expect(
        clippy::indexing_slicing,
        reason = "`at` is the index of the last child, or of the entry just filled"
    )]
    fn child_mut(&mut self, name: &str) -> &mut SimChild {
        let last = self.children.len().checked_sub(1);
        let named = |at: &usize| self.children.get_index(*at).is_some_and(|c| c.0 == name);
        let at = if let Some(at) = last.filter(named) {
            at
        } else {
            let entry = self.children.entry(name.to_owned());
            let at = entry.index();
            entry.or_default();
            at
        };
        &mut self.children[at]
    }

    /// The child occurrence at position `i`, created (with any intermediate
    /// placeholder occurrences) if absent, without touching the child's
    /// `indexed` marking.
    pub fn place_mut(&mut self, name: &str, i: u32) -> &mut SimNode {
        self.child_mut(name).place(i)
    }

    /// The single occurrence of child `name`, if present.
    #[must_use]
    pub fn child(&self, name: &str) -> Option<&SimNode> {
        self.children.get(name).and_then(|c| c.occurrences.first())
    }

    /// Trim trailing empty occurrences and drop fully-empty children.
    ///
    /// NOTE: no openEHR spec addresses index gaps: our own design keeps interior
    /// holes, so index-correlated keys (`master06 §Participation`) keep their numbers.
    pub fn prune_empty(&mut self) {
        for child in self.children.values_mut() {
            for occ in &mut child.occurrences {
                occ.prune_empty();
            }
            while child.occurrences.last().is_some_and(SimNode::is_empty) {
                child.occurrences.pop();
            }
        }
        self.children.retain(|_, c| !c.occurrences.is_empty());
    }
}

/// A complete simplified data instance: the virtual root above the
/// composition's root segment and the `ctx` namespace. `children` holds at
/// most one `ctx` child plus the data root(s).
pub type SimDocument = SimNode;

/// Whether an empty text under the suffix `name` is a value and no absent one.
///
/// An empty `DV_QUANTITY` `|units`, or its deprecated alias `|unit`, is a
/// dimensionless quantity's (RM `master06-quantity_package.adoc` §DV_QUANTITY).
/// An empty `|system_id` is what a stored `FEEDER_AUDIT_DETAILS` may hold: none
/// is missing, and the RM refuses it by its own rule
/// (`feeder_audit_details.adoc`, `System_id_valid`).
pub(crate) fn keeps_empty(name: &str) -> bool {
    matches!(name, "units" | flat::DEPRECATED_UNITS_SUFFIX | "system_id")
}

/// Whether a JSON value counts as absent on the simplified wire (`master04
/// §Structured format` rule 6).
#[must_use]
pub fn is_present(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(_) | Value::Bool(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn occurrence_mut_fills_and_marks_indexed() {
        let mut root = SimNode::default();
        root.occurrence_mut("event", Some(2))
            .attrs
            .insert("".into(), json!("x"));
        let child = &root.children["event"];
        assert!(child.indexed);
        assert_eq!(child.occurrences.len(), 3);
        assert!(child.occurrences[0].is_empty());
        assert_eq!(child.occurrences[2].bare(), Some(&json!("x")));
    }

    #[test]
    fn prune_empty_keeps_interior_holes_and_trims_trailing() {
        let mut root = SimNode::default();
        root.occurrence_mut("event", Some(0))
            .attrs
            .insert("".into(), json!("a"));
        root.occurrence_mut("event", Some(2))
            .attrs
            .insert("".into(), json!("b"));
        // A trailing placeholder from a value that was skipped as absent.
        let _ = root.occurrence_mut("event", Some(4));
        let _ = root.occurrence_mut("dropped", Some(1));
        root.prune_empty();
        let child = &root.children["event"];
        assert_eq!(child.occurrences.len(), 3);
        assert!(child.occurrences[1].is_empty());
        assert_eq!(child.occurrences[2].bare(), Some(&json!("b")));
        assert!(!root.children.contains_key("dropped"));
    }

    #[test]
    fn bare_leaf_detection() {
        let mut n = SimNode::default();
        n.attrs.insert("".into(), json!("2024-01-15T10:30:00Z"));
        assert!(n.is_bare_leaf());
        n.attrs.insert("magnitude".into(), json!(1));
        assert!(!n.is_bare_leaf());
    }
}
