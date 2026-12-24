// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The two forms the STRUCTURED parser reads a document in.
//!
//! A document is a JSON value, or the [`Tree`] read from its text in one
//! pass, which borrows the text. No openEHR spec governs how a document is held in memory: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::borrow::Cow;
use std::cell::Cell;

use serde::de::DeserializeSeed;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::flat::error::FlatError;
use crate::flat::sim::flat::raw_present;
use crate::flat::sim::{RawDatum, is_present};

/// The property that carries an RM object whole (`master04 §Raw canonical JSON`).
const RAW: &str = "|raw";

/// One value of a STRUCTURED document, in either form: `&Value` or
/// `&Tree`. Sealed: no other form implements it.
pub trait Doc<'a>: sealed::Sealed + Copy {
    /// The properties of an object, in the order a [`Map`] holds them.
    type Entries: Iterator<Item = (Cow<'a, str>, Self)>;
    /// The elements of an array.
    type Items: ExactSizeIterator<Item = Self>;

    /// Whether the value is present: no `null`, empty string, empty array or
    /// empty object ([`is_present`]).
    fn present(self) -> bool;
    /// The properties, when the value is an object.
    ///
    /// # Errors
    /// The JSON refusal of a `|raw` slice, which a parsed document never raises.
    fn entries(self) -> Result<Option<Self::Entries>, FlatError>;
    /// The elements, when the value is an array.
    ///
    /// # Errors
    /// As [`Self::entries`].
    fn items(self) -> Result<Option<Self::Items>, FlatError>;
    /// The value itself.
    ///
    /// # Errors
    /// As [`Self::entries`].
    fn value(self) -> Result<Value, FlatError>;
    /// The value as a `|raw` datum.
    ///
    /// # Errors
    /// As [`Self::entries`].
    fn raw(self) -> Result<RawDatum, FlatError>;
}

mod sealed {
    /// The forms [`super::Doc`] is implemented for.
    pub trait Sealed {}

    impl Sealed for &serde_json::Value {}

    impl Sealed for &super::Tree<'_> {}
}

/// A property of a [`Tree`]'s object.
type Entry<'a> = (Cow<'a, str>, Tree<'a>);

/// A property of a parsed object, its key borrowed.
type Property<'a> = (Cow<'a, str>, &'a Value);

impl<'a> Doc<'a> for &'a Value {
    type Entries =
        std::iter::Map<serde_json::map::Iter<'a>, fn((&'a String, &'a Value)) -> Property<'a>>;
    type Items = std::slice::Iter<'a, Value>;

    fn present(self) -> bool {
        is_present(self)
    }

    fn entries(self) -> Result<Option<Self::Entries>, FlatError> {
        let borrowed: fn((&'a String, &'a Value)) -> Property<'a> =
            |(key, value)| (Cow::Borrowed(key.as_str()), value);
        Ok(self.as_object().map(|map| map.iter().map(borrowed)))
    }

    fn items(self) -> Result<Option<Self::Items>, FlatError> {
        Ok(self.as_array().map(|items| items.iter()))
    }

    fn value(self) -> Result<Value, FlatError> {
        Ok(self.clone())
    }

    fn raw(self) -> Result<RawDatum, FlatError> {
        Ok(RawDatum::Json(self.clone()))
    }
}

/// A STRUCTURED document read from its text in one pass, its strings borrowed
/// from the text where they hold no escape.
///
/// It holds what a [`Value`] parsed from the text holds, a repeated key and
/// the order of the keys included, but the RM object of a `|raw` property,
/// which stays the slice it was written as.
#[derive(Debug)]
pub enum Tree<'a> {
    /// `null`, a boolean or a number.
    Scalar(Value),
    /// A string.
    Text(Cow<'a, str>),
    /// An array.
    Array(Vec<Tree<'a>>),
    /// An object, in the order a [`Map`] holds its properties.
    Object(Vec<(Cow<'a, str>, Tree<'a>)>),
    /// The value of a `|raw` property.
    Raw(&'a RawValue),
}

impl<'a> Tree<'a> {
    /// The document `text` holds.
    ///
    /// # Errors
    /// The [`serde_json::Error`] a [`Value`] parse of `text` answers.
    pub(crate) fn read(text: &'a [u8]) -> Result<Self, serde_json::Error> {
        let raw = Cell::new(false);
        let mut deserializer = serde_json::Deserializer::from_slice(text);
        let read = TreeSeed { raw: &raw }
            .deserialize(&mut deserializer)
            .and_then(|tree| deserializer.end().map(|()| tree));
        // A `|raw` slice is not decoded above, so a text holding one is read again as a value
        // reads it, and a text refused above is refused with the value parse's own words.
        if read.is_err() || raw.get() {
            serde_json::from_slice::<Checked>(text)?;
        }
        read
    }

    /// The value the text of this part parses to.
    fn to_value(&self) -> Result<Value, serde_json::Error> {
        Ok(match self {
            Self::Scalar(value) => value.clone(),
            Self::Text(text) => Value::String(text.clone().into_owned()),
            Self::Array(items) => {
                Value::Array(items.iter().map(Self::to_value).collect::<Result<_, _>>()?)
            }
            Self::Object(entries) => Value::Object(
                entries
                    .iter()
                    .map(|(key, value)| Ok((key.clone().into_owned(), value.to_value()?)))
                    .collect::<Result<_, serde_json::Error>>()?,
            ),
            Self::Raw(raw) => serde_json::from_str(raw.get())?,
        })
    }
}

impl<'a> Doc<'a> for &'a Tree<'a> {
    type Entries =
        std::iter::Map<std::slice::Iter<'a, Entry<'a>>, fn(&'a Entry<'a>) -> (Cow<'a, str>, Self)>;
    type Items = std::slice::Iter<'a, Tree<'a>>;

    fn present(self) -> bool {
        match self {
            Tree::Scalar(value) => is_present(value),
            Tree::Text(text) => !text.is_empty(),
            Tree::Array(items) => !items.is_empty(),
            Tree::Object(entries) => !entries.is_empty(),
            Tree::Raw(raw) => raw_present(raw.get()),
        }
    }

    fn entries(self) -> Result<Option<Self::Entries>, FlatError> {
        let borrowed: fn(&'a Entry<'a>) -> (Cow<'a, str>, Self) =
            |(key, value)| (Cow::Borrowed(key.as_ref()), value);
        Ok(match self {
            Tree::Object(entries) => Some(entries.iter().map(borrowed)),
            _ => None,
        })
    }

    fn items(self) -> Result<Option<Self::Items>, FlatError> {
        Ok(match self {
            Tree::Array(items) => Some(items.iter()),
            _ => None,
        })
    }

    fn value(self) -> Result<Value, FlatError> {
        Ok(self.to_value()?)
    }

    fn raw(self) -> Result<RawDatum, FlatError> {
        Ok(match self {
            Tree::Raw(raw) => RawDatum::Text((*raw).to_owned()),
            other => RawDatum::Json(other.to_value()?),
        })
    }
}

/// The reader of a [`Tree`], telling through `raw` whether it kept a `|raw`
/// slice.
#[derive(Clone, Copy)]
struct TreeSeed<'s> {
    raw: &'s Cell<bool>,
}

impl<'de> DeserializeSeed<'de> for TreeSeed<'_> {
    type Value = Tree<'de>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for TreeSeed<'_> {
    type Value = Tree<'de>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(Tree::Scalar(value.into()))
    }

    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(Tree::Scalar(value.into()))
    }

    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(Tree::Scalar(value.into()))
    }

    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
        Ok(Tree::Scalar(value.into()))
    }

    fn visit_borrowed_str<E: serde::de::Error>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(Tree::Text(Cow::Borrowed(text)))
    }

    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Self::Value, E> {
        Ok(Tree::Text(Cow::Owned(text.to_owned())))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(Tree::Scalar(Value::Null))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(self)? {
            items.push(item);
        }
        Ok(Tree::Array(items))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries: Vec<Entry<'de>> = Vec::new();
        while let Some(Key(key)) = map.next_key()? {
            let value = if key == RAW {
                self.raw.set(true);
                Tree::Raw(map.next_value()?)
            } else {
                map.next_value_seed(self)?
            };
            let held = if entries.len() < FEW {
                entries.iter_mut().find(|(seen, _)| *seen == key)
            } else {
                None
            };
            match held {
                Some((_, held)) => *held = value,
                None => entries.push((key, value)),
            }
        }
        Ok(Tree::Object(as_a_map(entries)))
    }
}

/// The properties up to which an object's keys are compared one by one, with
/// no map built for it. No specification governs this: our own design.
const FEW: usize = 32;

/// `entries` as a [`Map`] built from them holds them: a repeated key keeps its
/// first place and its last value, in the [`Map`]'s key order. The first
/// [`FEW`] of them repeat no key.
fn as_a_map(mut entries: Vec<Entry<'_>>) -> Vec<Entry<'_>> {
    if map_sorts() {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries.dedup_by(|later, kept| {
            let repeated = later.0 == kept.0;
            if repeated {
                std::mem::swap(later, kept);
            }
            repeated
        });
    } else if entries.len() > FEW {
        let map: indexmap::IndexMap<_, _> = entries.into_iter().collect();
        entries = map.into_iter().collect();
    }
    entries
}

/// An object key, borrowed from the text where it holds no escape.
struct Key<'a>(Cow<'a, str>);

impl<'de> serde::Deserialize<'de> for Key<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(KeyVisitor)
    }
}

/// The visitor [`Key`] reads a key with.
struct KeyVisitor;

impl<'de> serde::de::Visitor<'de> for KeyVisitor {
    type Value = Key<'de>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a string")
    }

    fn visit_borrowed_str<E: serde::de::Error>(self, key: &'de str) -> Result<Self::Value, E> {
        Ok(Key(Cow::Borrowed(key)))
    }

    fn visit_str<E: serde::de::Error>(self, key: &str) -> Result<Self::Value, E> {
        Ok(Key(Cow::Owned(key.to_owned())))
    }
}

/// Whether a [`Map`] orders its keys, as it does unless a crate of the build
/// turns on `serde_json`'s `preserve_order`.
pub(crate) fn map_sorts() -> bool {
    static SORTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SORTS.get_or_init(|| {
        let mut probe = Map::new();
        probe.insert("b".to_owned(), Value::Null);
        probe.insert("a".to_owned(), Value::Null);
        probe.keys().next().is_some_and(|key| key == "a")
    })
}

/// JSON text read as a [`Value`] reads it, every number and string decoded
/// and every nesting counted, with nothing kept: a text it accepts is one a
/// [`Value`] parse accepts, and it refuses the rest with the same error.
pub(crate) struct Checked;

impl<'de> serde::Deserialize<'de> for Checked {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(CheckedVisitor)
    }
}

/// The visitor [`Checked`] reads a value with.
struct CheckedVisitor;

impl<'de> serde::de::Visitor<'de> for CheckedVisitor {
    type Value = Checked;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(Checked)
    }

    fn visit_some<D: serde::Deserializer<'de>>(self, inner: D) -> Result<Self::Value, D::Error> {
        serde::Deserialize::deserialize(inner)
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<Checked>()?.is_some() {}
        Ok(Checked)
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_key::<Key<'de>>()?.is_some() {
            map.next_value::<Checked>()?;
        }
        Ok(Checked)
    }
}
