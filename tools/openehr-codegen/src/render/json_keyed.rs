// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The canonical-JSON codec text of a `Hash` written as an ITS-JSON array of
//! its values ([`crate::plan::its_json_keyed`]): the member count, the write,
//! the read and the `KeyedItem` impl of each value class.

use crate::plan::its_json_keyed::item_key_path;
use crate::plan::{JsonField, JsonFieldKind, JsonType};
use crate::render::naming;
use std::fmt::Write as _;

/// The member-count line of a keyed field, `None` for any other field.
pub(super) fn count_field(f: &JsonField) -> Option<String> {
    f.keyed?;
    let rust = &f.rust_name;
    Some(match f.kind {
        JsonFieldKind::Plain | JsonFieldKind::NonEmptyContainer => String::new(),
        JsonFieldKind::Container => format!("if !self.{rust}.is_empty() {{ __n += 1; }}\n"),
        JsonFieldKind::Optional | JsonFieldKind::OptionalContainer => {
            format!("if self.{rust}.as_ref().is_some_and(|__v| !__v.is_empty()) {{ __n += 1; }}\n")
        }
    })
}

/// The write statement of a keyed field, `None` for any other field.
///
/// An empty optional hash is absent, as an empty list is
/// (`overview/Resources.md` §JSON Format).
pub(super) fn write_field(f: &JsonField, support: &str) -> Option<String> {
    f.keyed?;
    let wire = &f.wire_name;
    let rust = &f.rust_name;
    let write = |value: &str| {
        format!(
            "::serde::ser::SerializeStruct::serialize_field(&mut __st, {wire:?}, \
             &{support}::KeyedArray({value}))?;"
        )
    };
    Some(match f.kind {
        JsonFieldKind::Plain | JsonFieldKind::NonEmptyContainer => {
            format!("{}\n", write(&format!("&self.{rust}")))
        }
        JsonFieldKind::Container => format!(
            "if !self.{rust}.is_empty() {{ {} }}\n",
            write(&format!("&self.{rust}"))
        ),
        JsonFieldKind::Optional | JsonFieldKind::OptionalContainer => format!(
            "if let Some(__v) = &self.{rust} && !__v.is_empty() {{ {} }}\n",
            write("__v")
        ),
    })
}

/// The slot type and read expression of a keyed field, `None` for any other.
pub(super) fn read_slot(f: &JsonField, support: &str) -> Option<(String, String)> {
    let keyed = f.keyed?;
    Some((
        "::core::option::Option<::core::option::Option<_>>".to_owned(),
        format!(
            "::serde::de::MapAccess::next_value_seed(&mut __map, \
             {support}::KeyedArraySeed::new({:?}, {}))?",
            f.wire_name, keyed.min_one
        ),
    ))
}

/// The finalizer of keyed slot `i`, `None` for any other field.
pub(super) fn final_expr(f: &JsonField, i: usize) -> Option<String> {
    f.keyed?;
    let wire = &f.wire_name;
    Some(match (&f.kind, &f.default) {
        (JsonFieldKind::Plain, Some(_)) | (JsonFieldKind::Container, _) => {
            format!("__s{i}.flatten().unwrap_or_default()")
        }
        (JsonFieldKind::Plain | JsonFieldKind::NonEmptyContainer, _) => {
            format!("__s{i}.flatten().ok_or_else(|| ::serde::de::Error::missing_field({wire:?}))?")
        }
        (JsonFieldKind::Optional | JsonFieldKind::OptionalContainer, _) => {
            format!("__s{i}.flatten()")
        }
    })
}

/// Emits `impl KeyedItem` for a struct whose class an entry keys its values by.
pub(super) fn emit_item_impl(b: &mut String, ty: &JsonType, path: &str, support: &str) {
    let JsonType::Struct { spec, rust, .. } = ty else {
        return;
    };
    let Some(key_path) = item_key_path(spec) else {
        return;
    };
    let access: Vec<String> = key_path.iter().map(|s| naming::field_ident(s)).collect();
    let _ = write!(
        b,
        "impl {support}::KeyedItem for {path}::{rust} {{\n\
         fn item_key(&self) -> &str {{ self.{}.as_str() }}\n}}\n\n",
        access.join(".")
    );
}
