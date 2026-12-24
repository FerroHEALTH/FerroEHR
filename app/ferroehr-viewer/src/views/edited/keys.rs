// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the parts of a FLAT key say of the node and the value it is of
//! (Simplified Formats `master04`, "Path Construction").

use openehr_sdt::flat::attribute_keys::{KeyForm, attribute_of_key};

use crate::cdr::compose::FlatDocument;
use crate::views::form::Field;

/// `text` as a posted one is read, so a stored text of spaces alone, which a
/// form posts as nothing, counts as unchanged.
pub(super) fn given_text(text: Option<&String>) -> Option<&str> {
    text.map(|text| text.trim()).filter(|text| !text.is_empty())
}

/// The first segment of `rest`, without its index and suffix.
pub(super) fn first_segment(rest: &str) -> Option<&str> {
    let segment = rest.strip_prefix('/')?.split(['/', '|']).next()?;
    segment.split(':').next()
}

/// Whether `rest`, below the key of an element, is of the element and not of
/// its value (RM `LOCATABLE`: its links, feeder audit and uid).
pub(super) fn is_of_the_element(rest: &str) -> bool {
    first_segment(rest).is_some_and(|segment| {
        [KeyForm::Step, KeyForm::IndexedStep]
            .into_iter()
            .filter_map(|form| attribute_of_key("ELEMENT", segment, form))
            .any(|row| row.rm_class == "LOCATABLE")
    })
}

/// Whether `rest`, below the key of an element, says why it has no value.
pub(super) fn says_why_null(rest: &str) -> bool {
    matches!(first_segment(rest), Some("_null_flavour" | "_null_reason"))
}

/// Whether `rest` of a changed value stays, since it says how to read what
/// the inputs show: which system a kept unit or a free code is from.
///
/// NOTE: RM 1.2.0 `DV_QUANTITY.units_system`: a unit is a UCUM one unless the system is stated, so
/// a unit kept without it would be read as another one.
pub(super) fn stays_with(field: &Field, rest: &str, unit_kept: bool) -> bool {
    match rest {
        "|units_system" | "|units_display_name" => unit_kept,
        "|terminology" => {
            field.rm_type == "DV_CODED_TEXT"
                && field.foreign.is_none()
                && field.inputs.iter().all(|i| i.choices.is_empty())
        }
        _ => false,
    }
}

/// Whether the field `key` is a bound of an interval (Simplified Formats
/// `master05`, `DV_INTERVAL`).
pub(super) fn is_bound(key: &str) -> bool {
    key.ends_with("/lower") || key.ends_with("/upper")
}

/// The key of the element the field `key` is the value of: the field itself,
/// the node above it for one of the kinds a value may take, or the one above
/// that for the bound of an interval that is one of those kinds.
pub(super) fn element_of(key: &str, document: &FlatDocument) -> Option<String> {
    let above = |key: &str| key.rsplit_once('/').map(|(above, _)| above.to_owned());
    let node = above(key);
    let interval = node.as_deref().filter(|_| is_bound(key)).and_then(above);
    [Some(key.to_owned()), node, interval]
        .into_iter()
        .flatten()
        .find(|key| document.contains_key(&uid_key(key)))
}

/// The FLAT key of the uid of the node `key` (`master05`, `LOCATABLE`).
pub(super) fn uid_key(key: &str) -> String {
    format!("{key}/_uid")
}

/// Whether `rest`, below the key of a node, is data of the node: a value or
/// a null flavour, and not what is only said about a node.
pub(super) fn is_data(rest: &str) -> bool {
    let about = rest
        .split(['/', '|'])
        .find(|segment| segment.starts_with('_'));
    about.is_none_or(|segment| matches!(segment, "_null_flavour" | "_null_reason"))
}

/// `key` without the index of each first instance, to compare the key of a
/// refusal, which numbers every step, with the key of a field.
///
/// NOTE: Simplified Formats `master04`, "Instance Indexing": only a node that can repeat has an index.
pub(super) fn without_first_index(key: &str) -> String {
    let key = key.replace(":0/", "/").replace(":0|", "|");
    key.strip_suffix(":0").map(ToOwned::to_owned).unwrap_or(key)
}
