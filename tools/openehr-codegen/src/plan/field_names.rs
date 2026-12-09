// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The BMM attributes whose Rust field name differs from the wire name, each
//! with its ground. The canonical JSON keeps the BMM name; only the Rust
//! identifier changes.
//!
//! No openEHR spec governs Rust identifiers: our own design (#7361).

use crate::render::naming;

/// One attribute whose Rust field takes another name than its wire name.
struct FieldName {
    /// The class that declares the attribute.
    class: &'static str,
    /// The BMM attribute name, which stays the wire name.
    attribute: &'static str,
    /// The Rust field name.
    rust: &'static str,
    /// Why the names differ.
    #[expect(dead_code, reason = "the ground is read by people, not by the emitter")]
    ground: &'static str,
}

/// The attributes renamed in Rust.
const FIELD_NAMES: &[FieldName] = &[FieldName {
    class: "TASK_NOTIFICATION_RECORD",
    attribute: "reciever",
    rust: "receiver",
    ground: "PROC Release-1.7.0 TP §10.2.5 publishes the attribute as `reciever`, a misspelling \
             of `receiver`; the wire keeps the published name so instances interoperate",
}];

/// The Rust field identifier of attribute `attribute` declared on `class`.
pub(crate) fn field_ident(class: &str, attribute: &str) -> String {
    FIELD_NAMES
        .iter()
        .find(|f| f.class == class && f.attribute == attribute)
        .map_or_else(
            || naming::field_ident(attribute),
            |f| naming::field_ident(f.rust),
        )
}

#[cfg(test)]
mod tests {
    use super::field_ident;

    #[test]
    fn a_listed_attribute_takes_its_rust_name_and_others_keep_theirs() {
        assert_eq!(
            field_ident("TASK_NOTIFICATION_RECORD", "reciever"),
            "receiver"
        );
        assert_eq!(
            field_ident("TASK_NOTIFICATION_RECORD", "details"),
            "details"
        );
        assert_eq!(field_ident("OTHER", "reciever"), "reciever");
        assert_eq!(field_ident("DATA_BINDING", "type"), "r#type");
    }
}
