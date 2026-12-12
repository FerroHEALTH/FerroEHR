// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The two forms the STRUCTURED parser reads a document in.
//!
//! A document is a JSON value, or the slice of JSON text the value was
//! written as, read one object or array at a time with no value built for
//! it. No openEHR spec governs how a document is held in memory: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::borrow::Cow;

use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::flat::error::FlatError;
use crate::flat::sim::{RawDatum, is_present};

/// One value of a STRUCTURED document, in either form: `&Value` or
/// `&RawValue`. Sealed: no other form implements it.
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
    /// The JSON refusal of a slice of text, which a parsed document never raises.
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

    impl Sealed for &serde_json::value::RawValue {}
}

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

impl<'a> Doc<'a> for &'a RawValue {
    type Entries = std::vec::IntoIter<(Cow<'a, str>, Self)>;
    type Items = std::vec::IntoIter<Self>;

    fn present(self) -> bool {
        let text = self.get().trim_start();
        let opened = |close: char| {
            text.get(1..)
                .is_some_and(|inner| !inner.trim_start().starts_with(close))
        };
        match text.as_bytes().first() {
            Some(b'n') | None => false,
            Some(b'"') => text != "\"\"",
            Some(b'[') => opened(']'),
            Some(b'{') => opened('}'),
            Some(_) => true,
        }
    }

    fn entries(self) -> Result<Option<Self::Entries>, FlatError> {
        if !self.get().trim_start().starts_with('{') {
            return Ok(None);
        }
        let Entries(entries) = serde_json::from_str(self.get())?;
        Ok(Some(entries.into_iter()))
    }

    fn items(self) -> Result<Option<Self::Items>, FlatError> {
        if !self.get().trim_start().starts_with('[') {
            return Ok(None);
        }
        let items: Vec<&'a RawValue> = serde_json::from_str(self.get())?;
        Ok(Some(items.into_iter()))
    }

    fn value(self) -> Result<Value, FlatError> {
        Ok(serde_json::from_str(self.get())?)
    }

    fn raw(self) -> Result<RawDatum, FlatError> {
        Ok(RawDatum::Text(self.to_owned()))
    }
}

/// The properties of one object of JSON text, each value its slice of the
/// text, as a [`Map`] parsed from the text holds them: a repeated key keeps
/// its first place and its last value, in the [`Map`]'s key order.
struct Entries<'a>(Vec<(Cow<'a, str>, &'a RawValue)>);

impl<'de> serde::Deserialize<'de> for Entries<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(EntriesVisitor)
    }
}

/// The visitor [`Entries`] reads an object with.
struct EntriesVisitor;

impl<'de> serde::de::Visitor<'de> for EntriesVisitor {
    type Value = Entries<'de>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a map")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries: Vec<(Cow<'de, str>, &'de RawValue)> =
            Vec::with_capacity(map.size_hint().unwrap_or(0));
        while let Some(Key(key)) = map.next_key()? {
            let value: &'de RawValue = map.next_value()?;
            match entries.iter_mut().find(|(seen, _)| *seen == key) {
                Some(entry) => entry.1 = value,
                None => entries.push((key, value)),
            }
        }
        if map_sorts() {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
        }
        Ok(Entries(entries))
    }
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
