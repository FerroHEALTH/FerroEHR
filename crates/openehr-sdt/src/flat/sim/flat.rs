// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FLAT wire codec: `path[:i][|suffix]` key/value map ↔ [`SimNode`]
//! (`simplified_formats/master04-basic_concepts.adoc` §Flat format, §Conversion
//! Between Formats).

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::borrow::Cow;
use std::fmt::Write;

use serde_json::{Map, Value};

use crate::flat::error::FlatError;
use crate::flat::path::{self, FlatKey};
use crate::flat::room::Room;
use crate::flat::sim::{MAX_NODES, RawDatum, SimDocument, SimNode, is_present, keeps_empty};
use serde_json::value::RawValue;

/// Parse a FLAT document into the simplified tree; absent-valued entries are
/// skipped.
///
/// # Errors
/// [`FlatError::MalformedPath`] for a syntactically invalid key and for one that
/// takes the document over [`MAX_NODES`], and
/// [`FlatError::GivenTwice`] for a second key of one place.
pub fn parse_flat(map: &Map<String, Value>) -> Result<SimDocument, FlatError> {
    parse_flat_within(map, &Room::of(MAX_NODES))
}

/// [`parse_flat`] that takes the nodes it makes from `nodes`, which several documents of
/// one body share.
///
/// # Errors
/// As [`parse_flat`].
pub fn parse_flat_within(map: &Map<String, Value>, nodes: &Room) -> Result<SimDocument, FlatError> {
    let mut root = SimNode::default();
    for (key, value) in map {
        if !is_present(value) && !is_kept_empty(key, value) {
            continue;
        }
        let (node, chain) = free_place(&mut root, key, nodes)?;
        node.put_datum(chain.into_owned(), value.clone());
    }
    root.prune_empty();
    Ok(root)
}

/// The node `key` names, created with its path if absent, and the suffix chain
/// its datum sits under there, where the node holds none yet. The key is read
/// once, as [`FlatKey::parse`] reads it.
///
/// # Errors
/// [`FlatError::MalformedPath`] for a key that is no well-formed FLAT path or takes
/// more than `nodes` has left, and
/// [`FlatError::GivenTwice`] for a second key of one place.
fn free_place<'n, 'k>(
    root: &'n mut SimNode,
    key: &'k str,
    nodes: &Room,
) -> Result<(&'n mut SimNode, Cow<'k, str>), FlatError> {
    let (segments, suffixes) = path::halves(key);
    let mut node = root;
    for segment in path::segments(key, segments) {
        let (name, index) = segment?;
        node = node.occurrence_within(name, index, nodes, key)?;
    }
    let chain = match suffixes {
        None => Cow::Borrowed(""),
        Some(suffixes) => suffix_chain(key, suffixes)?,
    };
    node.free(&chain, key)?;
    Ok((node, chain))
}

/// Parse FLAT JSON text straight into the simplified tree, key by key as
/// [`parse_flat`]. The inner error is a key's FLAT refusal.
///
/// # Errors
/// The [`serde_json::Error`] of text that is no JSON object.
pub fn parse_flat_text(text: &[u8]) -> Result<Result<SimDocument, FlatError>, serde_json::Error> {
    parse_text_within(text, Room::of(MAX_NODES))
}

/// [`parse_flat_text`] that takes what it makes from `nodes`.
fn parse_text_within(
    text: &[u8],
    nodes: Room,
) -> Result<Result<SimDocument, FlatError>, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(text);
    let parsed = serde::Deserializer::deserialize_map(&mut deserializer, FlatVisitor(nodes))?;
    deserializer.end()?;
    Ok(parsed.map(|mut root| {
        root.prune_empty();
        root
    }))
}

/// The visitor [`parse_flat_text`] reads the document's one object with, and the
/// nodes the document may make.
struct FlatVisitor(Room);

impl<'de> serde::de::Visitor<'de> for FlatVisitor {
    type Value = Result<SimDocument, FlatError>;

    // NOTE: the refusal of text that is no object reads as the map reader's did.
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a map")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut root = SimNode::default();
        let mut refusal = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            if path::halves(&key).1 == Some("raw") {
                let raw: &'de RawValue = map.next_value()?;
                if refusal.is_some() || !raw_present(raw.get()) {
                    continue;
                }
                match free_place(&mut root, &key, &self.0) {
                    Ok((node, _)) => node.raw = Some(RawDatum::Text(raw.to_owned())),
                    Err(e) => refusal = Some(e),
                }
                continue;
            }
            let value: Value = map.next_value()?;
            if refusal.is_some() {
                continue;
            }
            if !is_present(&value) && !is_kept_empty(&key, &value) {
                continue;
            }
            match free_place(&mut root, &key, &self.0) {
                Ok((node, chain)) => node.put_datum(chain.into_owned(), value),
                Err(e) => refusal = Some(e),
            }
        }
        Ok(refusal.map_or(Ok(root), Err))
    }
}

/// Whether the JSON text of a `|raw` datum is present on the simplified wire
/// ([`is_present`]): no `null`, empty string, empty array or empty object.
pub(super) fn raw_present(text: &str) -> bool {
    let mut chars = text.chars().filter(|c| !c.is_ascii_whitespace());
    !matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some('n'), Some('u'), Some('l'))
            | (Some('"'), Some('"'), None)
            | (Some('['), Some(']'), None)
            | (Some('{'), Some('}'), None)
    )
}

/// The chain the `|`-separated `suffixes` of `key` put its datum under, each
/// index printed as a decimal. A chain without an index prints as written.
///
/// # Errors
/// [`FlatError::MalformedPath`] for an empty suffix or one whose index does not
/// read.
fn suffix_chain<'k>(key: &str, suffixes: &'k str) -> Result<Cow<'k, str>, FlatError> {
    let mut chain = Cow::Borrowed(suffixes);
    if suffixes.contains(':') {
        chain = Cow::Owned(String::with_capacity(suffixes.len()));
    }
    for (i, suffix) in path::suffixes(key, suffixes).enumerate() {
        let (name, index) = suffix?;
        if let Cow::Owned(chain) = &mut chain {
            if i > 0 {
                chain.push('|');
            }
            chain.push_str(name);
            if let Some(idx) = index {
                let _ = write!(chain, ":{idx}");
            }
        }
    }
    Ok(chain)
}

/// Serialize the simplified tree as a FLAT document; an indexed child always
/// prints its `:i` (`master04 §Instance Indexing`).
#[must_use]
pub fn emit_flat(doc: &SimDocument) -> Map<String, Value> {
    let mut out = Map::new();
    let Ok(()) = each_datum::<std::convert::Infallible>(doc, &mut |key, datum| {
        match datum {
            Datum::Value(value) => {
                out.insert(key.to_owned(), value.clone());
            }
            Datum::Raw(raw) => {
                if let Some(value) = raw.to_value() {
                    out.insert(key.to_owned(), value);
                }
            }
        }
        Ok(())
    });
    out
}

/// The suffix ITS-REST master05 §DV_QUANTITY keeps as a deprecated alias of
/// `|units`: a server accepts it on input and writes `|units`.
pub const DEPRECATED_UNITS_SUFFIX: &str = "unit";

/// Whether the last suffix of `chain`, a suffix chain or a FLAT key, is the
/// deprecated one.
fn ends_deprecated(chain: &str) -> bool {
    chain.rsplit('|').next() == Some(DEPRECATED_UNITS_SUFFIX)
}

/// Whether `node` or a node below it holds a datum under the deprecated
/// suffix.
fn uses_deprecated_suffix(node: &SimNode) -> bool {
    node.attrs.keys().any(|chain| ends_deprecated(chain))
        || node
            .children
            .values()
            .flat_map(|child| &child.occurrences)
            .any(uses_deprecated_suffix)
}

/// The most bytes of keys [`deprecated_suffix_keys`] names: a key repeats the names
/// above its datum, so all of them have no measure in the document (our own design).
const MAX_NAMED_BYTES: usize = 64 * 1024;

/// The FLAT key of every datum of `doc` under the deprecated `|unit` suffix,
/// in tree order.
///
/// A reader names each one with the preferred `|units` (ITS-REST master05
/// §DV_QUANTITY). A document that uses none allocates nothing, and
/// one that uses many has the first 64 KiB of them named.
#[must_use]
pub fn deprecated_suffix_keys(doc: &SimDocument) -> Vec<String> {
    let (mut keys, room) = (Vec::new(), Room::of(MAX_NAMED_BYTES));
    if !uses_deprecated_suffix(doc) {
        return keys;
    }
    let _full: Result<(), ()> = each_datum(doc, &mut |key, _| {
        if ends_deprecated(key) {
            if !room.take(key.len()) {
                return Err(());
            }
            keys.push(key.to_owned());
        }
        Ok(())
    });
    keys
}

/// The FLAT form of a tree, written in the order [`emit_flat`] gives its keys.
#[derive(Debug)]
pub struct FlatText<'a>(pub &'a SimDocument);

impl serde::Serialize for FlatText<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        each_datum(self.0, &mut |key, datum| match datum {
            Datum::Value(value) | Datum::Raw(RawDatum::Json(value)) => {
                map.serialize_entry(key, value)
            }
            Datum::Raw(RawDatum::Rm(object)) => {
                map.serialize_entry(key, &crate::flat::typed::RawJson(&**object))
            }
            Datum::Raw(RawDatum::Text(text)) => map.serialize_entry(key, text),
        })?;
        map.end()
    }
}

/// One datum of the FLAT form: a key's value, or a node's `|raw` object.
enum Datum<'a> {
    Value(&'a Value),
    Raw(&'a RawDatum),
}

/// Calls `f` with the FLAT key and datum of every entry of `doc`: children in
/// tree order, a node's `|raw` and datum parts first (`master04 §Instance
/// Indexing`). Every key is written into one buffer, which each step extends
/// and then cuts back.
fn each_datum<E>(
    doc: &SimDocument,
    f: &mut impl FnMut(&str, Datum<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let mut key = String::with_capacity(KEY_CAPACITY);
    each_child_node(doc, &mut key, f)
}

/// The bytes [`each_datum`] reserves for its key buffer, past the longest key
/// of a typical template.
const KEY_CAPACITY: usize = 256;

/// [`each_node_datum`] over every non-empty child occurrence of `node`, each
/// under its segment appended to `key`.
fn each_child_node<E>(
    node: &SimNode,
    key: &mut String,
    f: &mut impl FnMut(&str, Datum<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let prefix = key.len();
    for (name, child) in &node.children {
        let force_index = child.indexed || child.occurrences.len() > 1;
        for (i, occ) in child.occurrences.iter().enumerate() {
            if occ.is_empty() {
                continue; // an interior index hole — preserved, not renumbered
            }
            if prefix > 0 {
                key.push('/');
            }
            key.push_str(name);
            if force_index {
                let _ = write!(key, ":{i}");
            }
            each_node_datum(occ, key, f)?;
            key.truncate(prefix);
        }
    }
    Ok(())
}

/// [`each_datum`] over one node, whose key `key` holds, and the nodes below it.
fn each_node_datum<E>(
    node: &SimNode,
    key: &mut String,
    f: &mut impl FnMut(&str, Datum<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let prefix = key.len();
    if let Some(raw) = &node.raw {
        key.push_str("|raw");
        f(key, Datum::Raw(raw))?;
        key.truncate(prefix);
    }
    for (chain, value) in &node.attrs {
        if !chain.is_empty() {
            key.push('|');
            key.push_str(chain);
        }
        f(key, Datum::Value(value))?;
        key.truncate(prefix);
    }
    each_child_node(node, key, f)
}

/// Whether `value` is an empty text its suffix keeps ([`keeps_empty`]).
fn is_kept_empty(key: &str, value: &Value) -> bool {
    matches!(value, Value::String(s) if s.is_empty())
        && FlatKey::parse(key)
            .is_ok_and(|k| k.suffixes.last().is_some_and(|s| keeps_empty(&s.name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(pairs: &[(&str, Value)]) -> Map<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    #[test]
    fn round_trips_the_master04_flat_example() {
        // master04 §Flat format example (abridged to one observation).
        let input = doc(&[
            ("ctx/language", json!("en")),
            ("ctx/territory", json!("US")),
            ("ctx/composer_name", json!("Dr. Smith")),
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
        ]);
        let tree = parse_flat(&input).unwrap();
        assert_eq!(emit_flat(&tree), input);
    }

    #[test]
    fn keeps_sole_index_on_repeating_and_none_on_single() {
        let input = doc(&[
            ("root/repeating:0/leaf", json!("a")),
            ("root/single/leaf", json!("b")),
        ]);
        let out = emit_flat(&parse_flat(&input).unwrap());
        assert_eq!(out, input);
    }

    #[test]
    fn preserves_index_gaps() {
        // master06 §Participation correlates key families by index — a hole
        // must never renumber later occurrences.
        let input = doc(&[("root/e:0/v", json!("a")), ("root/e:2/v", json!("b"))]);
        let out = emit_flat(&parse_flat(&input).unwrap());
        assert_eq!(out, input);
    }

    /// The text read gives the tree the map read gives, a `|raw` datum kept as
    /// its text (#6003).
    #[test]
    fn the_text_read_gives_the_map_reads_tree() {
        let input = doc(&[
            ("ctx/language", json!("en")),
            ("root/o:0/v|magnitude", json!(37.5)),
            ("root/o:0/v|unit", json!("")),
            ("root/o:0/skipped", json!(null)),
            ("root/o:2/v", json!("b")),
            (
                "root/composer|raw",
                json!({"_type": "PARTY_IDENTIFIED", "name": "Dr. Smith"}),
            ),
            ("root/gone|raw", json!({})),
        ]);
        let text = serde_json::to_vec(&input).unwrap();
        let from_text = parse_flat_text(&text).unwrap().unwrap();
        assert_eq!(from_text, parse_flat(&input).unwrap());
        let composer = from_text
            .child("root")
            .and_then(|r| r.child("composer"))
            .unwrap();
        let Some(RawDatum::Text(raw)) = &composer.raw else {
            panic!("the |raw datum keeps its text: {:?}", composer.raw);
        };
        assert_eq!(
            raw.get(),
            r#"{"_type":"PARTY_IDENTIFIED","name":"Dr. Smith"}"#
        );
        assert!(
            from_text
                .child("root")
                .and_then(|r| r.child("gone"))
                .is_none()
        );
        assert_eq!(
            serde_json::to_string(&FlatText(&from_text)).unwrap(),
            serde_json::to_string(&emit_flat(&from_text)).unwrap()
        );
    }

    /// A malformed key is the FLAT refusal and text that is no JSON object the
    /// syntax refusal, which wins wherever it stands (#6003).
    #[test]
    fn the_text_read_refuses_as_the_map_read_does() {
        let malformed = br#"{"root//x": 1, "root/y": 2}"#;
        assert!(matches!(
            parse_flat_text(malformed).unwrap(),
            Err(FlatError::MalformedPath { .. })
        ));
        assert!(parse_flat_text(br#"{"root//x": 1, "root/y": }"#).is_err());
        let not_an_object = parse_flat_text(b"[1]").unwrap_err();
        let map_reader = serde_json::from_slice::<Map<String, Value>>(b"[1]").unwrap_err();
        assert_eq!(not_an_object.to_string(), map_reader.to_string());
    }

    /// Every key both readers refuse is refused as [`FlatKey::parse`] refuses it.
    #[test]
    fn a_malformed_key_is_refused_in_the_words_of_the_key_parser() {
        for key in [
            "", "|a", "a//b", "a/", "a|", "a|b|", "a|b:1|", "a:x", "a/:0", "a|code:x", "a:65536",
        ] {
            let words = FlatKey::parse(key).unwrap_err().to_string();
            let input = doc(&[(key, json!("synthetic"))]);
            let text = serde_json::to_vec(&input).unwrap();
            for refusal in [parse_flat(&input), parse_flat_text(&text).unwrap()] {
                assert_eq!(refusal.unwrap_err().to_string(), words, "{key}");
            }
        }
    }

    /// A place a document comes back to after others is the one it had.
    #[test]
    fn a_child_named_again_after_another_is_the_same_child() {
        let apart = br#"{"root/a:0|magnitude": 1, "root/b": "synthetic", "root/a:0|unit": "mg"}"#;
        let tree = parse_flat_text(apart).unwrap().unwrap();
        let root = &tree.children["root"].occurrences[0];
        assert_eq!(root.children.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(root.children["a"].occurrences[0].attrs.len(), 2);
    }

    /// Every node counts against one limit of the document, an empty place too, and both
    /// readers refuse the key that goes over it.
    #[test]
    fn a_document_makes_a_limited_number_of_nodes() {
        // The root, three places of `a` and its `x`, two places of `b`.
        let input = doc(&[("root/a:2/x", json!(1)), ("root/b:1", json!(2))]);
        let text = serde_json::to_vec(&input).unwrap();
        assert!(parse_flat_within(&input, &Room::of(7)).is_ok());
        assert!(parse_text_within(&text, Room::of(7)).unwrap().is_ok());
        for refused in [
            parse_flat_within(&input, &Room::of(6)),
            parse_text_within(&text, Room::of(6)).unwrap(),
        ] {
            assert!(
                matches!(&refused, Err(FlatError::MalformedPath { path, .. }) if path == "root/b:1"),
                "{refused:?}"
            );
        }
    }

    /// A key without an index names the first instance, so both readers refuse a
    /// document that gives it once more with `:0`, and join two parts of one value.
    #[test]
    fn one_place_under_two_keys_is_refused_and_two_parts_are_joined() {
        let twice = [
            ("root/o/v", "root/o:0/v"),
            ("root/o/v|magnitude", "root/o:0/v|magnitude"),
            ("root/o|raw", "root/o:0|raw"),
        ];
        for (first, second) in twice {
            let value = json!({"_type": "DV_TEXT", "value": "synthetic"});
            let input = doc(&[(first, value.clone()), (second, value)]);
            let text = serde_json::to_vec(&input).unwrap();
            for refusal in [parse_flat(&input), parse_flat_text(&text).unwrap()] {
                match refusal {
                    Err(e @ FlatError::GivenTwice { .. }) => {
                        assert!(!e.to_string().contains("synthetic"), "{e}");
                    }
                    other => panic!("{first} and {second} are one place: {other:?}"),
                }
            }
        }
        let parts = doc(&[
            ("root/o/v|magnitude", json!(1)),
            ("root/o:0/v|unit", json!("mg")),
        ]);
        let joined = doc(&[
            ("root/o:0/v|magnitude", json!(1)),
            ("root/o:0/v|unit", json!("mg")),
        ]);
        assert_eq!(parse_flat(&parts).unwrap(), parse_flat(&joined).unwrap());
    }

    #[test]
    fn skips_absent_values_and_keeps_suffix_chains() {
        let input = doc(&[
            ("root/o:0/_link:0|meaning|code", json!("related_to")),
            ("root/o:0/skipped", json!(null)),
            ("root/o:0/empty", json!("")),
            ("ctx/participation_identifiers:1|issuer:0", json!("issuer3")),
        ]);
        let out = emit_flat(&parse_flat(&input).unwrap());
        assert_eq!(
            out,
            doc(&[
                ("root/o:0/_link:0|meaning|code", json!("related_to")),
                ("ctx/participation_identifiers:1|issuer:0", json!("issuer3")),
            ])
        );
    }

    // ITS-REST master05 §DV_QUANTITY: each `|unit` key is named, a `|units` key never.
    #[test]
    fn deprecated_suffix_keys_name_each_unit_key() {
        let tree = parse_flat(&doc(&[
            ("root/o:0/a|magnitude", json!(1)),
            ("root/o:0/a|unit", json!("mg")),
            ("root/o:0/b|magnitude", json!(2)),
            ("root/o:0/b|units", json!("mg")),
        ]))
        .unwrap();
        assert_eq!(
            deprecated_suffix_keys(&tree),
            vec!["root/o:0/a|unit".to_owned()]
        );
    }

    // RM §DV_QUANTITY: an empty `|units` is a dimensionless quantity's value and survives the parse.
    #[test]
    fn empty_units_survives_the_parse() {
        let tree = parse_flat(&doc(&[
            ("root/o:0/v|magnitude", json!(1)),
            ("root/o:0/v|units", json!("")),
        ]))
        .unwrap();
        assert_eq!(emit_flat(&tree).get("root/o:0/v|units"), Some(&json!("")));
    }
}
