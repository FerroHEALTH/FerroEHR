// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The STRUCTURED wire codec: nested JSON ↔ [`SimNode`]
//! (`simplified_formats/master04-basic_concepts.adoc` §Structured format). The
//! data root is one object; everything below it is array-wrapped.
//!
//! NOTE: no openEHR spec governs an indexed or suffixed `ctx` entry: our own
//! design uses a scalar, an object of `"|suffix"` properties, or an array of
//! those, lossless against the FLAT `ctx/` forms of master06.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::borrow::Cow;

use serde_json::Value;

use crate::flat::error::FlatError;
use crate::flat::path::FlatKey;
use crate::flat::room::Room;
use crate::flat::sim::doc::{Doc, Tree, map_sorts};
use crate::flat::sim::{MAX_NODES, RawDatum, SimDocument, SimNode, keeps_empty};

/// The `ctx` grouping property (`master04 §Structured format` rule 4).
const CTX: &str = "ctx";

/// The refusal of a data value that stands in no array.
const UNWRAPPED: &str = "a STRUCTURED data value stands in an array, even when it is the only one \
                         (master04 §Structured format, rule 5)";

/// Parse STRUCTURED JSON text straight into the simplified tree, as
/// [`parse_structured`] parses the document the text holds.
///
/// The text is read once, into a [`Tree`] that borrows it, and a `|raw` part
/// is kept as its text. The inner error is the
/// document's STRUCTURED refusal.
///
/// # Errors
/// The [`serde_json::Error`] of text that is no JSON.
pub fn parse_structured_text(
    text: &[u8],
) -> Result<Result<SimDocument, FlatError>, serde_json::Error> {
    Ok(parse_structured(&Tree::read(text)?))
}

/// Parse a STRUCTURED document into the simplified tree.
///
/// The document is a JSON value or the [`Tree`] read from its text. An
/// explicit `:i` (`master04 §Structured format` rule 2) folds into array
/// position, and a single occurrence may omit its array.
///
/// # Errors
/// [`FlatError::Conversion`] when the document is not a JSON object;
/// [`FlatError::MalformedPath`] on an invalid property name and on one that takes
/// the document over [`MAX_NODES`].
pub fn parse_structured<'a, D: Doc<'a>>(doc: D) -> Result<SimDocument, FlatError> {
    parse_structured_within(doc, &Room::of(MAX_NODES))
}

/// [`parse_structured`] that takes the nodes it makes from `nodes`, which several documents
/// of one body share.
///
/// # Errors
/// As [`parse_structured`].
pub fn parse_structured_within<'a, D: Doc<'a>>(
    doc: D,
    nodes: &Room,
) -> Result<SimDocument, FlatError> {
    let Some(entries) = doc.entries()? else {
        return Err(FlatError::Conversion(
            "a STRUCTURED document must be a JSON object".to_owned(),
        ));
    };
    let mut root = SimNode::default();
    for (key, value) in entries {
        if !value.present() {
            continue;
        }
        if key == CTX {
            parse_ctx(value, root.occurrence_mut(CTX, None), nodes)?;
        } else {
            parse_child_property(&mut root, &key, value, Place::Root, nodes)?;
        }
    }
    root.prune_empty();
    Ok(root)
}

/// The simplified tree as a STRUCTURED document, the one [`StructuredText`] writes.
///
/// # Panics
/// Never: a tree holds only what a JSON value takes.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "StructuredText writes only string keys and JSON values, which always serialize"
)]
pub fn emit_structured(doc: &SimDocument) -> Value {
    serde_json::to_value(StructuredText(doc)).expect("a tree should always be a JSON value")
}

/// The STRUCTURED form of a tree. The data root is a single object (master04 §Structured
/// format worked example); a repeating one, on which the text is silent, is an array.
#[derive(Debug)]
pub struct StructuredText<'a>(pub &'a SimDocument);

impl serde::Serialize for StructuredText<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        sorted(serializer, root_entries(self.0))
    }
}

/// One value of the STRUCTURED text, as [`StructuredText`] writes it.
enum Part<'a> {
    /// A datum part.
    Value(&'a Value),
    /// A `|raw` datum as its canonical-JSON value.
    Owned(Value),
    /// A data node.
    Node(&'a SimNode),
    /// The occurrences of a data child, always an array.
    Nodes(&'a [SimNode]),
    /// The `ctx` object.
    Ctx(&'a SimNode),
    /// One `ctx` entry.
    CtxItem(&'a SimNode),
    /// The occurrences of an indexed `ctx` entry.
    CtxItems(&'a [SimNode]),
}

impl serde::Serialize for Part<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Value(value) => value.serialize(serializer),
            Self::Owned(value) => value.serialize(serializer),
            Self::Node(node) => match bare(node) {
                Some(value) => value.serialize(serializer),
                None => sorted(serializer, node_entries(node, true)),
            },
            Self::CtxItem(occ) => match bare(occ) {
                Some(value) => value.serialize(serializer),
                None => sorted(serializer, node_entries(occ, false)),
            },
            Self::Ctx(ctx) => sorted(serializer, ctx_entries(ctx)),
            Self::Nodes(occurrences) => array(serializer, occurrences, Part::Node),
            Self::CtxItems(occurrences) => array(serializer, occurrences, Part::CtxItem),
        }
    }
}

/// Writes `occurrences` as one array, each as `part` makes it.
fn array<'a, S: serde::Serializer>(
    serializer: S,
    occurrences: &'a [SimNode],
    part: fn(&'a SimNode) -> Part<'a>,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = serializer.serialize_seq(Some(occurrences.len()))?;
    for occ in occurrences {
        seq.serialize_element(&part(occ))?;
    }
    seq.end()
}

/// The bare value of a bare-only leaf, which STRUCTURED writes as a scalar.
fn bare(node: &SimNode) -> Option<&Value> {
    if node.is_bare_leaf() {
        node.attrs.get("")
    } else {
        None
    }
}

/// The properties of the document's object.
fn root_entries(doc: &SimNode) -> Vec<(Cow<'_, str>, Part<'_>)> {
    let mut entries = Vec::with_capacity(doc.children.len());
    for (name, child) in &doc.children {
        if name == CTX {
            if let Some(ctx) = child.occurrences.first() {
                entries.push((Cow::Borrowed(CTX), Part::Ctx(ctx)));
            }
        } else if child.indexed || child.occurrences.len() > 1 {
            entries.push((
                Cow::Borrowed(name.as_str()),
                Part::Nodes(&child.occurrences),
            ));
        } else if let Some(occ) = child.occurrences.first() {
            entries.push((Cow::Borrowed(name.as_str()), Part::Node(occ)));
        }
    }
    entries
}

/// The properties of a node that is no bare-only leaf: a data node with its `children`, an
/// entry of `ctx` without. A child is an array, even for one occurrence (master04
/// §Structured format rule 5), and an interior index hole an empty object, so the numbers
/// stay.
fn node_entries(node: &SimNode, children: bool) -> Vec<(Cow<'_, str>, Part<'_>)> {
    let mut entries = Vec::with_capacity(node.attrs.len() + node.children.len() + 1);
    if let Some(raw) = node.raw.as_ref().and_then(RawDatum::to_value) {
        entries.push((Cow::Borrowed("|raw"), Part::Owned(raw)));
    }
    for (chain, value) in &node.attrs {
        let key = if chain.is_empty() {
            Cow::Borrowed("")
        } else {
            Cow::Owned(format!("|{chain}"))
        };
        entries.push((key, Part::Value(value)));
    }
    if children {
        for (name, child) in &node.children {
            entries.push((
                Cow::Borrowed(name.as_str()),
                Part::Nodes(&child.occurrences),
            ));
        }
    }
    entries
}

/// The properties of the `ctx` object.
fn ctx_entries(ctx: &SimNode) -> Vec<(Cow<'_, str>, Part<'_>)> {
    let mut entries = Vec::with_capacity(ctx.children.len());
    for (name, child) in &ctx.children {
        if child.indexed || child.occurrences.len() > 1 {
            entries.push((
                Cow::Borrowed(name.as_str()),
                Part::CtxItems(&child.occurrences),
            ));
        } else if let Some(occ) = child.occurrences.first() {
            entries.push((Cow::Borrowed(name.as_str()), Part::CtxItem(occ)));
        }
    }
    entries
}

/// Writes `entries` as one object in the key order a [`serde_json::Map`] gives them:
/// insertion order where `serde_json` preserves it, sorted otherwise. The
/// keys of one node never repeat: a segment name holds no `|` and is never
/// empty, and a `raw` chain is the node's `|raw` datum (`SimNode::put_datum`).
fn sorted<S: serde::Serializer>(
    serializer: S,
    mut entries: Vec<(Cow<'_, str>, Part<'_>)>,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    if map_sorts() {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
    }
    let mut map = serializer.serialize_map(Some(entries.len()))?;
    for (key, part) in &entries {
        map.serialize_entry(&**key, part)?;
    }
    map.end()
}

// ── data subtree ───────────────────────────────────────────────────────────

/// Where a data property stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// The data root, one object.
    Root,
    /// Below the root, where every value stands in an array.
    Below,
}

/// One child property inside a data node: `name`, `name:i`, `|suffix`
/// (possibly chained/indexed), or the `""` bare-value property.
fn parse_child_property<'a, D: Doc<'a>>(
    node: &mut SimNode,
    key: &str,
    value: D,
    place: Place,
    nodes: &Room,
) -> Result<(), FlatError> {
    if key.is_empty() {
        return put_datum(node, "", key, value);
    }
    if let Some(chain) = key.strip_prefix('|') {
        // Validate the suffix-chain syntax by parsing it as a key tail.
        FlatKey::parse(&format!("x|{chain}"))?;
        return put_datum(node, chain, key, value);
    }
    // A segment name, optionally `:i`-indexed (rule 2 allows indices to
    // remain in property names).
    let parsed = FlatKey::parse(key)?;
    let [segment] = parsed.segments.as_slice() else {
        return Err(FlatError::MalformedPath {
            path: key.to_owned(),
            reason: "a STRUCTURED property must be a single segment".to_owned(),
        });
    };
    if !parsed.suffixes.is_empty() {
        return Err(FlatError::MalformedPath {
            path: key.to_owned(),
            reason: "attribute suffixes inside a STRUCTURED node use \"|suffix\" properties"
                .to_owned(),
        });
    }
    if let Some(items) = value.items()? {
        let base = segment.index.unwrap_or(0);
        if items.len() > 1 || segment.index.is_some() {
            node.children
                .entry(segment.name.clone())
                .or_default()
                .indexed = true;
        }
        for (i, item) in items.into_iter().enumerate() {
            if !item.present() {
                continue;
            }
            let at = base.saturating_add(u32::try_from(i).unwrap_or(u32::MAX));
            let occ = node.child_mut(&segment.name).place_within(at, nodes, key)?;
            parse_occurrence(occ, key, item, nodes)?;
        }
    } else if place == Place::Root {
        let occ = node.occurrence_within(&segment.name, segment.index, nodes, key)?;
        parse_occurrence(occ, key, value, nodes)?;
    } else {
        return Err(FlatError::MalformedPath {
            path: key.to_owned(),
            reason: UNWRAPPED.to_owned(),
        });
    }
    Ok(())
}

/// One occurrence value of the property `property`: a scalar (bare-only leaf) or a
/// nested object.
fn parse_occurrence<'a, D: Doc<'a>>(
    occ: &mut SimNode,
    property: &str,
    value: D,
    nodes: &Room,
) -> Result<(), FlatError> {
    if let Some(entries) = value.entries()? {
        for (key, val) in entries {
            if !val.present() && !is_kept_empty(&key, val)? {
                continue;
            }
            parse_child_property(occ, &key, val, Place::Below, nodes)?;
        }
        Ok(())
    } else {
        put_datum(occ, "", property, value)
    }
}

/// Sets the datum part `chain` of `node` to `value`, as
/// [`SimNode::put_datum`] does, the `|raw` datum in the form `value` keeps;
/// refuses a part the property `property` gives a second time.
fn put_datum<'a, D: Doc<'a>>(
    node: &mut SimNode,
    chain: &str,
    property: &str,
    value: D,
) -> Result<(), FlatError> {
    node.free(chain, property)?;
    if chain == "raw" {
        node.raw = Some(value.raw()?);
    } else {
        node.put_datum(chain.to_owned(), value.value()?);
    }
    Ok(())
}

/// Whether `value` is an empty text the suffix property `key` keeps
/// ([`keeps_empty`]).
fn is_kept_empty<'a, D: Doc<'a>>(key: &str, value: D) -> Result<bool, FlatError> {
    Ok(key.strip_prefix('|').is_some_and(keeps_empty)
        && matches!(value.value()?, Value::String(text) if text.is_empty()))
}

// ── ctx subtree ────────────────────────────────────────────────────────────

fn parse_ctx<'a, D: Doc<'a>>(value: D, ctx: &mut SimNode, nodes: &Room) -> Result<(), FlatError> {
    let Some(entries) = value.entries()? else {
        return Err(FlatError::Conversion(
            "the STRUCTURED ctx property must be a JSON object".to_owned(),
        ));
    };
    for (key, val) in entries {
        if !val.present() {
            continue;
        }
        let parsed = FlatKey::parse(&key)?;
        let [segment] = parsed.segments.as_slice() else {
            return Err(FlatError::MalformedPath {
                path: format!("ctx/{key}"),
                reason: "a ctx property must be a single key".to_owned(),
            });
        };
        if let Some(items) = val.items()? {
            ctx.children
                .entry(segment.name.clone())
                .or_default()
                .indexed = true;
            for (i, item) in items.into_iter().enumerate() {
                if !item.present() {
                    continue;
                }
                let at = u32::try_from(i).unwrap_or(u32::MAX);
                let occ = ctx.child_mut(&segment.name).place_within(at, nodes, &key)?;
                parse_ctx_item(occ, item, &key)?;
            }
        } else {
            let occ = ctx.occurrence_within(&segment.name, segment.index, nodes, &key)?;
            parse_ctx_item(occ, val, &key)?;
        }
    }
    Ok(())
}

fn parse_ctx_item<'a, D: Doc<'a>>(occ: &mut SimNode, value: D, key: &str) -> Result<(), FlatError> {
    if let Some(entries) = value.entries()? {
        for (prop, val) in entries {
            if !val.present() {
                continue;
            }
            let Some(chain) = prop.strip_prefix('|') else {
                return Err(FlatError::MalformedPath {
                    path: format!("ctx/{key}"),
                    reason: format!(
                        "ctx object properties must be \"|suffix\" parts, got {prop:?}"
                    ),
                });
            };
            put_datum(occ, chain, key, val)?;
        }
        Ok(())
    } else {
        put_datum(occ, "", key, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::sim::flat::{emit_flat, parse_flat};
    use serde_json::{Map, json};

    /// An index may stay in a property name (master04 §Structured format), so one
    /// instance can be written under two names, and the second is refused.
    #[test]
    fn one_instance_under_two_names_is_refused() {
        for (first, second) in [("v", "v:0"), ("v:0", "v")] {
            let input = json!({"root": {"o": [{first: ["a"], second: ["b"]}]}});
            let text = serde_json::to_vec(&input).unwrap();
            assert!(
                matches!(
                    parse_structured_text(&text).unwrap(),
                    Err(FlatError::GivenTwice { .. })
                ),
                "{first} and {second} are one instance"
            );
        }
    }

    /// Every node counts against one limit of the document, an empty place too.
    #[test]
    fn a_document_makes_a_limited_number_of_nodes() {
        // Two places of `ctx/c`, the root, three of `a` and its `x`, two of `b`.
        let input = json!({
            "ctx": {"c:1": "z"},
            "root": {"a:2": [{"x": [1]}], "b": [null, 2]},
        });
        assert!(parse_structured_within(&input, &Room::of(9)).is_ok());
        let refused = parse_structured_within(&input, &Room::of(8));
        assert!(
            matches!(&refused, Err(FlatError::MalformedPath { path, .. }) if path == "b"),
            "{refused:?}"
        );
    }

    /// master04 §Structured format worked example (abridged): the same data
    /// as the FLAT example nests to this exact shape.
    #[test]
    fn emits_the_master04_structured_shape() {
        let flat: Map<String, Value> = [
            ("ctx/language", json!("en")),
            ("ctx/territory", json!("US")),
            (
                "vital_signs/body_temperature:0/any_event:0/temperature|magnitude",
                json!(37.5),
            ),
            (
                "vital_signs/body_temperature:0/any_event:0/temperature|unit",
                json!("°C"),
            ),
            (
                "vital_signs/body_temperature:0/any_event:0/time",
                json!("2024-01-15T10:30:00Z"),
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let tree = parse_flat(&flat).unwrap();
        let structured = emit_structured(&tree);
        assert_eq!(
            structured,
            json!({
                "ctx": { "language": "en", "territory": "US" },
                "vital_signs": {
                    "body_temperature": [ {
                        "any_event": [ {
                            "temperature": [ { "|magnitude": 37.5, "|unit": "°C" } ],
                            "time": [ "2024-01-15T10:30:00Z" ]
                        } ]
                    } ]
                }
            })
        );
    }

    #[test]
    fn structured_round_trips_to_flat() {
        let structured = json!({
            "ctx": {
                "language": "en",
                "territory": "US",
                "participation_name": ["Dr. Marcus Johnson", "Lara Markham"],
                "work_flow_id": { "|id": "567", "|type": "ORGANISATION" }
            },
            "vital_signs": {
                "body_temperature": [
                    { "any_event": [
                        { "temperature": [ { "|magnitude": 37.5, "|unit": "°C" } ] },
                        { "temperature": [ { "|magnitude": 38.1, "|unit": "°C" } ] }
                    ] }
                ]
            }
        });
        let tree = parse_structured(&structured).unwrap();
        let flat = emit_flat(&tree);
        // A single-item array has no `:i`, so the template-free transform cannot
        // recover a repeating `:0` (master04 §Conversion Between Formats).
        let expect: Map<String, Value> = [
            ("ctx/language", json!("en")),
            ("ctx/territory", json!("US")),
            ("ctx/participation_name:0", json!("Dr. Marcus Johnson")),
            ("ctx/participation_name:1", json!("Lara Markham")),
            ("ctx/work_flow_id|id", json!("567")),
            ("ctx/work_flow_id|type", json!("ORGANISATION")),
            (
                "vital_signs/body_temperature/any_event:0/temperature|magnitude",
                json!(37.5),
            ),
            (
                "vital_signs/body_temperature/any_event:0/temperature|unit",
                json!("°C"),
            ),
            (
                "vital_signs/body_temperature/any_event:1/temperature|magnitude",
                json!(38.1),
            ),
            (
                "vital_signs/body_temperature/any_event:1/temperature|unit",
                json!("°C"),
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        assert_eq!(flat, expect);
        // And back: STRUCTURED → tree → STRUCTURED is stable.
        assert_eq!(
            emit_structured(&parse_structured(&structured).unwrap()),
            structured
        );
    }

    #[test]
    fn bare_value_beside_suffixes_uses_the_empty_key() {
        let structured = json!({
            "media_doc": {
                "media_file": [ { "": "http://x/y.png", "|mediatype": "image/png", "|size": 1024 } ]
            }
        });
        let tree = parse_structured(&structured).unwrap();
        let flat = emit_flat(&tree);
        assert_eq!(
            flat.get("media_doc/media_file"),
            Some(&json!("http://x/y.png"))
        );
        assert_eq!(
            flat.get("media_doc/media_file|mediatype"),
            Some(&json!("image/png"))
        );
        assert_eq!(emit_structured(&tree), structured);
    }

    /// The text [`StructuredText`] writes is the text of the document
    /// [`emit_structured`] builds, byte for byte: `ctx` scalars, objects and
    /// arrays, a repeating data root, an interior index hole, a `|raw` part,
    /// a bare value beside suffixes and keys that sort apart from their order.
    #[test]
    fn writes_the_text_of_the_emitted_document() {
        let flat: Map<String, Value> = [
            ("ctx/territory", json!("US")),
            ("ctx/language", json!("en")),
            ("ctx/participation_name:0", json!("Dr. Marcus Johnson")),
            ("ctx/participation_name:1", json!("Lara Markham")),
            ("ctx/work_flow_id|type", json!("ORGANISATION")),
            ("ctx/work_flow_id|id", json!("567")),
            ("vital_signs/zeta|unit", json!("°C")),
            ("vital_signs/zeta|magnitude", json!(37.5)),
            ("vital_signs/alpha:0/time", json!("2024-01-15T10:30:00Z")),
            ("vital_signs/alpha:2/time", json!("2024-01-16T10:30:00Z")),
            ("vital_signs/media", json!("http://x/y.png")),
            ("vital_signs/media|mediatype", json!("image/png")),
            (
                "vital_signs/other|raw",
                json!({ "_type": "DV_TEXT", "value": "kept whole" }),
            ),
            ("second_root:0/note", json!("a")),
            ("second_root:1/note", json!("b")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let tree = parse_flat(&flat).unwrap();
        assert_eq!(
            serde_json::to_string(&StructuredText(&tree)).unwrap(),
            serde_json::to_string(&emit_structured(&tree)).unwrap()
        );
    }

    #[test]
    fn rejects_non_object_documents() {
        assert!(matches!(
            parse_structured(&json!([1, 2])),
            Err(FlatError::Conversion(_))
        ));
    }
}
