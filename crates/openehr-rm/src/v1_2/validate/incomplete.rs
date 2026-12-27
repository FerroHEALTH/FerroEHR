// @generated-from-template templates/openehr-rm/validate/incomplete.rs — DO NOT EDIT; edit the source and re-run `openehr-codegen -- emit`.
// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `553|incomplete|` relaxation: what is missing, and what is wrong.
//!
//! "In the `incomplete` state … mandatory attributes may be absent … data may
//! be missing, but it may not be wrong" (RM `master06-change_control_package.adoc`
//! §Incomplete Content).
//!
//! [`mandatory_data_present`] answers whether anything is missing, deep;
//! [`contradicts_rm_type`] whether a member is of the wrong kind, one level;
//! [`judge_held_values`] runs the class invariants on what a node does hold.
//! The strict path uses none of them.

#![expect(
    clippy::disallowed_types,
    reason = "the wire-boundary validation reads the canonical JSON node before the typed decode \
              (#1694 boundary class)"
)]

use openehr_base::validate::{InvariantViolation, Validate};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::generated;
use crate::v1_2::data_structures::history::history_impl::period_consistent;
use crate::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use crate::v1_2::data_types::quantity::dv_interval::DvInterval;
use crate::v1_2::data_types::quantity::dv_ordered::DvOrdered;
use crate::v1_2::data_types::quantity::dv_ordered_impl::push_normal_range_consistency;
use crate::v1_2::data_types::text::code_phrase::CodePhrase;
use crate::v1_2::model::{Container, RmAttribute, class};

/// The generic `data` slot of `POINT_EVENT` and `INTERVAL_EVENT`.
fn generic_any_slot(ty: &str, attr: &str) -> bool {
    attr == "data" && matches!(ty, "POINT_EVENT" | "INTERVAL_EVENT")
}

/// The effective type of a nested node: its `_type`, else a concrete declared
/// type.
fn effective_type<'a>(node: &'a Value, declared: &'a str) -> Option<&'a str> {
    if let Some(tag) = node.get("_type").and_then(Value::as_str) {
        return Some(tag);
    }
    class(declared)
        .filter(|c| !c.is_abstract)
        .map(|c| c.name)
        .or(None)
}

/// Whether `value` carries every mandatory attribute and non-empty `1..*`
/// container, recursively.
///
/// Biased toward `false`, which only routes the node to the
/// presence-tolerant path; an unknown class is `true`.
#[must_use]
pub fn mandatory_data_present(ty: &str, value: &Value) -> bool {
    let Some(spec) = class(ty) else { return true };
    for attr in spec.attributes {
        // `List<Octet>` renders as an inline base64 string, not an array.
        if attr.declared_type == "Octet" {
            continue;
        }
        // No `Hash` attribute is judged here (none is modelled by the
        // structural checkers either).
        if attr.container == Container::Hash {
            continue;
        }
        let Some(member) = value.get(attr.name).filter(|v| !v.is_null()) else {
            if attr.is_mandatory {
                return false;
            }
            continue;
        };
        let present = match attr.container {
            Container::None => {
                generic_any_slot(ty, attr.name) || single_member_present(member, attr)
            }
            _ => list_members_present(member, attr),
        };
        if !present {
            return false;
        }
    }
    true
}

/// Whether a single-valued member carries the mandatory data of its own
/// declared type.
fn single_member_present(member: &Value, attr: &RmAttribute) -> bool {
    if !member.is_object() {
        return true;
    }
    let Some(child) = effective_type(member, attr.declared_type) else {
        return true;
    };
    mandatory_data_present(child, member)
}

/// Whether a container member satisfies its declared lower bound and each of
/// its object members carries their own mandatory data.
fn list_members_present(member: &Value, attr: &RmAttribute) -> bool {
    let Some(items) = member.as_array() else {
        return true;
    };
    if items.is_empty() && attr.cardinality.is_some_and(|c| c.lower >= 1) {
        return false;
    }
    items.iter().all(|item| single_member_present(item, attr))
}

/// Whether one of `value`'s own members contradicts its declared type: a
/// wrong JSON kind, or a `_type` that is not a concrete descendant. Absence
/// is never a contradiction; anything unknown is `false`.
#[must_use]
pub fn contradicts_rm_type(ty: &str, value: &Value) -> bool {
    let Some(spec) = class(ty) else { return false };
    let Some(members) = value.as_object() else {
        return false;
    };
    for (key, member) in members {
        if key == "_type" || member.is_null() {
            continue;
        }
        let Some(attr) = spec.attributes.iter().find(|a| a.name == *key) else {
            continue;
        };
        if attr.declared_type == "Octet" || generic_any_slot(ty, attr.name) {
            continue;
        }
        match attr.container {
            Container::None => {
                if value_contradicts(member, attr.declared_type) {
                    return true;
                }
            }
            Container::List | Container::Set => {
                let Some(items) = member.as_array() else {
                    // A `Vec` field never decodes from a non-array.
                    return true;
                };
                if items
                    .iter()
                    .any(|item| value_contradicts(item, attr.declared_type))
                {
                    return true;
                }
            }
            Container::Hash => {}
        }
    }
    false
}

/// Whether one member contradicts its declared spec type, by the readers'
/// primitive acceptance.
fn value_contradicts(member: &Value, declared: &str) -> bool {
    match declared {
        "String" => !member.is_string(),
        "Boolean" => !member.is_boolean(),
        "Real" | "Double" => !member.is_number(),
        "Integer" => member.as_i64().is_none_or(|n| i32::try_from(n).is_err()),
        "Integer64" => member.as_i64().is_none(),
        "Character" => member.as_str().is_none_or(|s| s.chars().count() != 1),
        _ => {
            let Some(slot) = class(declared) else {
                return false;
            };
            let Some(obj) = member.as_object() else {
                return true;
            };
            match obj.get("_type") {
                Some(Value::String(tag)) => !slot.descendants.contains(&tag.as_str()),
                // A non-string `_type` fails the readers' `Option<String>` read.
                Some(_) => true,
                // An untagged payload is legal only under a concrete slot.
                None => slot.is_abstract,
            }
        }
    }
}

/// Whether `value` or an object below it contradicts its declared type
/// ([`contradicts_rm_type`]).
///
/// The limits of a `DV_INTERVAL` are typed by the attribute that holds it, so
/// the interval itself is not judged.
#[must_use]
pub fn any_node_contradicts_rm_type(ty: &str, value: &Value) -> bool {
    if ty != "DV_INTERVAL" && contradicts_rm_type(ty, value) {
        return true;
    }
    let (Some(spec), Some(members)) = (class(ty), value.as_object()) else {
        return false;
    };
    members.iter().any(|(key, member)| {
        let Some(attr) = spec.attributes.iter().find(|a| a.name == *key) else {
            return false;
        };
        let within = |node: &Value| {
            effective_type(node, attr.declared_type)
                .is_some_and(|ty| any_node_contradicts_rm_type(ty, node))
        };
        match member {
            Value::Array(items) => items.iter().any(within),
            single => within(single),
        }
    })
}

/// Runs the class invariants of a node that lacks something on the values it
/// holds.
///
/// "Data may be missing, but it may not be wrong" (RM common master06
/// §Incomplete Content): an invariant that fails whatever the missing values
/// turn out to be is reported, and one that waits for them is left. The classes
/// are those a versioned object can hold; an identifier is its one `value`, so
/// one that lacks something holds nothing to judge.
pub fn judge_held_values(ty: &str, value: &Value, out: &mut Vec<InvariantViolation>) {
    let Some(node) = value.as_object() else {
        return;
    };
    out.extend(super::locatable_node_id_violation(ty, value));
    if let Some((attribute, invariant)) = never_empty(ty)
        && text(node, attribute) == Some("")
    {
        out.push(super::invariant_failed(invariant, ty));
    }
    match ty {
        "DV_TEXT" | "DV_CODED_TEXT" => {
            let value = text(node, "value").unwrap_or("-");
            generated::dv_text_core(ty, value, text(node, "formatting"), out);
        }
        "TERM_MAPPING" => {
            if let Some(code) = text(node, "match").and_then(|code| code.chars().next()) {
                generated::term_mapping_core(code, out);
            }
        }
        "DV_QUANTITY" | "DV_COUNT" | "DV_ORDINAL" | "DV_SCALE" | "DV_PROPORTION"
        | "DV_DURATION" | "DV_DATE" | "DV_TIME" | "DV_DATE_TIME" => judge_ordered(ty, node, out),
        "DV_INTERVAL" => {
            if let Some(interval) = held_interval(node, None) {
                interval.validate_invariants(out);
            }
        }
        "REFERENCE_RANGE" => judge_reference_range(node, out),
        "DV_MULTIMEDIA" => {
            if node
                .get("size")
                .and_then(Value::as_i64)
                .is_some_and(|n| n < 0)
            {
                out.push(super::invariant_failed("Size_valid", ty));
            }
        }
        "DV_PERIODIC_TIME_SPECIFICATION" => {
            let formalism = value.pointer("/value/formalism").and_then(Value::as_str);
            if formalism.is_some_and(|f| !matches!(f, "HL7:PIVL" | "HL7:EIVL")) {
                out.push(super::invariant_failed("Value_valid", ty));
            }
        }
        "ELEMENT" if holds(node, "value") => {
            // A value rules out both the null flavour and the null reason.
            for (attribute, invariant) in [
                ("null_flavour", "Inv_null_flavour_indicated"),
                ("null_reason", "Inv_null_reason_valid"),
            ] {
                if holds(node, attribute) {
                    out.push(super::invariant_failed(invariant, ty));
                }
            }
        }
        "HISTORY" => judge_history(node, out),
        "ITEM_TABLE" => judge_item_table(node, out),
        "OBJECT_REF" | "PARTY_REF" => {
            // Neither invariant reads the `id`, and the stand-ins hold both.
            let mut filled = node.clone();
            filled.insert(
                "id".to_owned(),
                json!({ "_type": "GENERIC_ID", "value": "-", "scheme": "-" }),
            );
            for (attribute, stand_in) in [("namespace", "local"), ("type", "ANY")] {
                if !holds(node, attribute) {
                    filled.insert(attribute.to_owned(), stand_in.into());
                }
            }
            let _judged = super::typed_dispatch::dispatch_typed(ty, &Value::Object(filled), out);
        }
        _ => {}
    }
}

/// The attribute of `ty` an invariant refuses the empty string of, and that
/// invariant's name.
fn never_empty(ty: &str) -> Option<(&'static str, &'static str)> {
    Some(match ty {
        "CODE_PHRASE" => ("code_string", "Code_string_valid"),
        "DV_PARSABLE" => ("formalism", "Formalism_valid"),
        "ACTIVITY" => ("action_archetype_id", "Action_archetype_id_valid"),
        "EVENT_CONTEXT" => ("location", "location_valid"),
        "ARCHETYPED" => ("rm_version", "Rm_version_valid"),
        "PARTY_IDENTIFIED" | "PARTY_RELATED" => ("name", "Name_valid"),
        "INSTRUCTION_DETAILS" => ("activity_id", "Activity_path_valid"),
        "AUDIT_DETAILS" | "ATTESTATION" | "FEEDER_AUDIT_DETAILS" => {
            ("system_id", "System_id_valid")
        }
        _ => return None,
    })
}

/// Whether `node` states `attribute`; a `null` states nothing.
fn holds(node: &Map<String, Value>, attribute: &str) -> bool {
    node.get(attribute).is_some_and(|member| !member.is_null())
}

/// The text `node` states for `attribute`.
fn text<'a>(node: &'a Map<String, Value>, attribute: &str) -> Option<&'a str> {
    node.get(attribute).and_then(Value::as_str)
}

/// The member `attribute` of `node` as typed RM.
///
/// `None` for one that is absent or that lacks something itself: what is wrong
/// in a member is reported at the member.
fn whole<T: DeserializeOwned>(node: &Map<String, Value>, attribute: &str) -> Option<T> {
    T::deserialize(node.get(attribute)?).ok()
}

/// The invariants of a `DV_ORDERED` descendant.
fn judge_ordered(ty: &str, node: &Map<String, Value>, out: &mut Vec<InvariantViolation>) {
    let number = |attribute: &str| node.get(attribute).and_then(Value::as_f64);
    if let Some(value) = text(node, "value") {
        let valid = match ty {
            "DV_DATE" => super::valid_iso8601_date(value),
            "DV_TIME" => super::valid_iso8601_time(value),
            "DV_DATE_TIME" => super::valid_iso8601_date_time(value),
            "DV_DURATION" => super::valid_iso8601_duration(value),
            _ => true,
        };
        generated::temporal_value_core(ty, valid, out);
    }
    if ty == "DV_PROPORTION" {
        let integer = |attribute: &str| {
            let number = node.get(attribute).and_then(Value::as_i64)?;
            i32::try_from(number).ok()
        };
        // RM `PROPORTION_KIND`: 0 is a ratio, which binds nothing, and 2 a percentage.
        let kind = integer("type").unwrap_or(0);
        let denominator = if kind == 2 { 100.0 } else { 1.0 };
        generated::dv_proportion_core(
            number("numerator").unwrap_or(1.0),
            number("denominator").unwrap_or(denominator),
            kind,
            integer("precision"),
            out,
        );
    }
    // The accuracy of a date or time is a DV_DURATION, so neither rule on a
    // number reads it.
    generated::dv_amount_core(
        ty,
        number("accuracy"),
        node.get("accuracy_is_percent").and_then(Value::as_bool),
        text(node, "magnitude_status"),
        out,
    );
    judge_normal_range(ty, node, out);
}

/// `DV_ORDERED.Normal_range_and_status_consistency`, for a value that is whole
/// beside its ranges.
fn judge_normal_range(ty: &str, node: &Map<String, Value>, out: &mut Vec<InvariantViolation>) {
    let code = node.get("normal_status").and_then(|s| s.get("code_string"));
    let (Some(code), Some(range)) = (
        code.and_then(Value::as_str),
        node.get("normal_range").and_then(Value::as_object),
    ) else {
        return;
    };
    let mut own = node.clone();
    own.retain(|key, _| {
        !matches!(
            key.as_str(),
            "normal_status" | "normal_range" | "other_reference_ranges"
        )
    });
    own.insert("_type".to_owned(), ty.into());
    let status = json!({ "terminology_id": { "value": "-" }, "code_string": code });
    if let (Ok(own), Ok(status), Some(range)) = (
        DvOrdered::deserialize(&Value::Object(own)),
        CodePhrase::deserialize(&status),
        held_interval(range, Some(ty)),
    ) {
        push_normal_range_consistency(out, ty, Some(&status), Some(&range), &own);
    }
}

/// The interval `node` holds, without a limit that lacks something itself; a
/// limit that names no class is a `limit`.
///
/// An absent `*_unbounded` flag reads as `false`: a limit that is there bounds
/// its side, and a comparison with one that is not there is undecidable.
fn held_interval(node: &Map<String, Value>, limit: Option<&str>) -> Option<DvInterval<DvOrdered>> {
    let mut held = node.clone();
    for (side, unbounded, included) in [
        ("lower", "lower_unbounded", "lower_included"),
        ("upper", "upper_unbounded", "upper_included"),
    ] {
        if let (Some(limit), Some(Value::Object(stated))) = (limit, held.get_mut(side))
            && !holds(stated, "_type")
        {
            stated.insert("_type".to_owned(), limit.into());
        }
        if whole::<DvOrdered>(&held, side).is_none() {
            held.remove(side);
        }
        if !holds(&held, unbounded) {
            held.insert(unbounded.to_owned(), false.into());
        }
        if !holds(&held, included) {
            held.remove(included);
        }
    }
    DvInterval::deserialize(&Value::Object(held)).ok()
}

/// `REFERENCE_RANGE.Range_is_simple`: no limit of the range has ranges itself.
fn judge_reference_range(node: &Map<String, Value>, out: &mut Vec<InvariantViolation>) {
    let Some(range) = node.get("range").and_then(Value::as_object) else {
        return;
    };
    let nested = |side: &str, unbounded: &str| {
        range.get(unbounded) != Some(&Value::Bool(true))
            && range
                .get(side)
                .and_then(Value::as_object)
                .is_some_and(|limit| {
                    let others = limit
                        .get("other_reference_ranges")
                        .and_then(Value::as_array);
                    holds(limit, "normal_range") || others.is_some_and(|ranges| !ranges.is_empty())
                })
    };
    if nested("lower", "lower_unbounded") || nested("upper", "upper_unbounded") {
        out.push(super::invariant_failed(
            "Range_is_simple",
            "REFERENCE_RANGE",
        ));
    }
}

/// `HISTORY.Period_consistency`, over the events that state their time.
fn judge_history(node: &Map<String, Value>, out: &mut Vec<InvariantViolation>) {
    let (Some(period), Some(origin)) = (whole(node, "period"), whole(node, "origin")) else {
        return;
    };
    let events = node.get("events").and_then(Value::as_array);
    let times: Vec<DvDateTime> = events
        .into_iter()
        .flatten()
        .filter_map(|event| whole(event.as_object()?, "time"))
        .collect();
    if !period_consistent(&period, &origin, times.iter()) {
        out.push(super::invariant_failed("Period_consistency", "HISTORY"));
    }
}

/// `ITEM_TABLE.Valid_structure` and, for rows of one length, the regularity
/// `item_table.adoc` §Description asks; a shorter row may lack a cell.
fn judge_item_table(node: &Map<String, Value>, out: &mut Vec<InvariantViolation>) {
    let rows = node.get("rows").and_then(Value::as_array);
    let rows: Vec<&[Value]> = rows
        .into_iter()
        .flatten()
        .map(|row| row.get("items").and_then(Value::as_array))
        .map(|cells| cells.map(Vec::as_slice).unwrap_or_default())
        .collect();
    let is_cluster = |cell: &Value| cell.get("_type").and_then(Value::as_str) == Some("CLUSTER");
    if rows.iter().copied().flatten().any(is_cluster) {
        out.push(super::invariant_failed("Valid_structure", "ITEM_TABLE"));
    }
    let width = rows.first().map_or(0, |row| row.len());
    if rows.iter().any(|row| row.len() != width) {
        return;
    }
    let differs = |column: usize, stated: &str| {
        let mut held = rows
            .iter()
            .filter_map(|row| row.get(column)?.pointer(stated)?.as_str());
        let first = held.next();
        held.any(|other| Some(other) != first)
    };
    if (0..width).any(|column| differs(column, "/name/value") || differs(column, "/value/_type")) {
        out.push(super::invariant_failed("Row_regularity", "ITEM_TABLE"));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        any_node_contradicts_rm_type, contradicts_rm_type, judge_held_values,
        mandatory_data_present,
    };

    /// A complete CLUSTER: nothing missing, nothing wrong — the strict tiers
    /// apply to it unchanged even on a `553|incomplete|` commit.
    #[test]
    fn a_complete_node_reports_neither_missing_nor_wrong() {
        let cluster = json!({
            "_type": "CLUSTER",
            "name": { "_type": "DV_TEXT", "value": "c" },
            "archetype_node_id": "at0001",
            "items": [{
                "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": "e" },
                "archetype_node_id": "at0002",
                "value": { "_type": "DV_TEXT", "value": "v" }
            }]
        });
        assert!(mandatory_data_present("CLUSTER", &cluster));
        assert!(!contradicts_rm_type("CLUSTER", &cluster));
    }

    /// An empty `CLUSTER.items` is missing, not wrong.
    #[test]
    fn an_empty_one_or_more_container_is_missing_not_wrong() {
        let cluster = json!({
            "_type": "CLUSTER",
            "name": { "_type": "DV_TEXT", "value": "c" },
            "archetype_node_id": "at0001",
            "items": []
        });
        assert!(!mandatory_data_present("CLUSTER", &cluster));
        assert!(!contradicts_rm_type("CLUSTER", &cluster));
    }

    /// An absent mandatory single-valued attribute is missing, not wrong
    /// ("single-valued attributes may have null values").
    #[test]
    fn an_absent_mandatory_attribute_is_missing_not_wrong() {
        let element = json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0002",
            "value": { "_type": "DV_TEXT", "value": "v" }
        });
        assert!(!mandatory_data_present("ELEMENT", &element));
        assert!(!contradicts_rm_type("ELEMENT", &element));
    }

    /// Missing data nested in a present node is missing.
    #[test]
    fn missing_data_inside_a_nested_node_is_seen_from_the_parent() {
        let cluster = json!({
            "_type": "CLUSTER",
            "name": { "_type": "DV_TEXT", "value": "c" },
            "archetype_node_id": "at0001",
            "items": [{
                "_type": "ELEMENT",
                "archetype_node_id": "at0002",
                "value": { "_type": "DV_TEXT", "value": "v" }
            }]
        });
        assert!(!mandatory_data_present("CLUSTER", &cluster));
    }

    /// Wrong data is wrong whether or not anything is missing.
    #[test]
    fn wrong_kinds_and_foreign_slot_types_contradict() {
        // DV_QUANTITY.magnitude is Real: a string cannot hold it.
        assert!(contradicts_rm_type(
            "DV_QUANTITY",
            &json!({ "_type": "DV_QUANTITY", "magnitude": "many", "units": "mg" })
        ));
        // LOCATABLE.name is DV_TEXT: a DV_QUANTITY is not one of its descendants.
        assert!(contradicts_rm_type(
            "ELEMENT",
            &json!({
                "_type": "ELEMENT",
                "archetype_node_id": "at0002",
                "name": { "_type": "DV_QUANTITY", "magnitude": 1.0, "units": "mg" }
            })
        ));
        // A container member that is not an array.
        assert!(contradicts_rm_type(
            "CLUSTER",
            &json!({ "_type": "CLUSTER", "archetype_node_id": "at0001", "items": 7 })
        ));
        // The accepting twin of each: the well-typed forms.
        assert!(!contradicts_rm_type(
            "DV_QUANTITY",
            &json!({ "_type": "DV_QUANTITY", "magnitude": 1.5, "units": "mg" })
        ));
        assert!(!contradicts_rm_type(
            "ELEMENT",
            &json!({
                "_type": "ELEMENT",
                "archetype_node_id": "at0002",
                "name": { "_type": "DV_TEXT", "value": "e" }
            })
        ));
    }

    /// A class outside the model is not judged by either predicate.
    #[test]
    fn an_unknown_class_is_not_judged() {
        let node = json!({ "_type": "NOT_AN_RM_CLASS", "x": 1 });
        assert!(mandatory_data_present("NOT_AN_RM_CLASS", &node));
        assert!(!contradicts_rm_type("NOT_AN_RM_CLASS", &node));
    }

    /// The invariants `node` breaks by the values it holds.
    fn broken(node: &serde_json::Value) -> Vec<String> {
        let ty = node["_type"].as_str().expect("a class");
        assert!(!mandatory_data_present(ty, node), "{ty} lacks something");
        assert!(!contradicts_rm_type(ty, node), "{ty} is of the right kinds");
        let mut out = Vec::new();
        judge_held_values(ty, node, &mut out);
        out.iter()
            .filter_map(|v| v.message.split(' ').nth(1).map(str::to_owned))
            .collect()
    }

    fn kg(magnitude: f64) -> serde_json::Value {
        json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" })
    }

    /// RM common master06 §Incomplete Content: "data may be missing, but it may
    /// not be wrong", in one object that has both.
    #[test]
    fn a_wrong_value_is_wrong_beside_a_missing_one() {
        let history = |minutes: &str| {
            json!({ "_type": "HISTORY",
                "origin": { "_type": "DV_DATE_TIME", "value": "2021-01-01T00:00:00" },
                "period": { "_type": "DV_DURATION", "value": "PT1H" },
                "events": [{ "_type": "POINT_EVENT",
                    "time": { "_type": "DV_DATE_TIME",
                        "value": format!("2021-01-01T01:{minutes}:00") } }] })
        };
        let judged = |code: &str| {
            json!({ "_type": "DV_QUANTITY", "magnitude": 9.0, "units": "kg",
                "normal_status": { "code_string": code },
                "normal_range": { "lower": kg(1.0), "upper": kg(5.0) } })
        };
        for (node, invariant) in [
            (
                json!({ "_type": "DV_QUANTITY", "magnitude": 5, "magnitude_status": "bogus" }),
                "Magnitude_status_valid",
            ),
            (
                json!({ "_type": "DV_INTERVAL", "lower": kg(5.0), "upper": kg(2.0) }),
                "Limits_consistent",
            ),
            (
                json!({ "_type": "DV_INTERVAL", "lower_unbounded": true, "lower_included": true }),
                "Lower_included_valid",
            ),
            (
                json!({ "_type": "ELEMENT", "archetype_node_id": "at0001", "value": kg(1.0),
                    "null_flavour": { "_type": "DV_CODED_TEXT", "value": "unknown" } }),
                "Inv_null_flavour_indicated",
            ),
            (
                json!({ "_type": "CLUSTER", "archetype_node_id": "" }),
                "Archetype_node_id_valid",
            ),
            (
                json!({ "_type": "DV_PROPORTION", "type": 2, "denominator": 50.0 }),
                "Percent_validity",
            ),
            (history("30"), "Period_consistency"),
            (judged("N"), "Normal_range_and_status_consistency"),
            (
                json!({ "_type": "PARTY_REF", "namespace": "local", "type": "BOGUS" }),
                "Type_validity",
            ),
            (
                json!({ "_type": "DV_PARSABLE", "formalism": "" }),
                "Formalism_valid",
            ),
        ] {
            assert_eq!(broken(&node), [invariant], "{node}");
        }
        for node in [history("00"), judged("H")] {
            assert!(broken(&node).is_empty(), "{node}");
        }
    }

    /// An invariant that waits for a missing value says nothing yet.
    #[test]
    fn what_is_missing_is_not_judged() {
        for node in [
            json!({ "_type": "DV_QUANTITY", "magnitude": 5 }),
            json!({ "_type": "DV_INTERVAL", "lower": kg(5.0) }),
            json!({ "_type": "DV_INTERVAL", "lower": kg(5.0),
                "upper": { "_type": "DV_QUANTITY", "magnitude": 2.0 } }),
            json!({ "_type": "ELEMENT", "archetype_node_id": "at0001" }),
            json!({ "_type": "OBSERVATION", "archetype_node_id": "at0001" }),
            json!({ "_type": "HISTORY", "archetype_node_id": "at0001" }),
            json!({ "_type": "DV_PROPORTION", "type": 2, "numerator": 5.0 }),
            json!({ "_type": "DV_PROPORTION", "numerator": 1.5, "denominator": 3.0 }),
            json!({ "_type": "DV_TEXT" }),
            json!({ "_type": "PARTY_REF", "namespace": "local" }),
            json!({ "_type": "ITEM_TABLE", "rows": [
                { "items": [{ "_type": "ELEMENT" }] }, { "items": [] }] }),
        ] {
            assert!(broken(&node).is_empty(), "{node}: {:?}", broken(&node));
        }
    }

    #[test]
    fn a_wrong_kind_is_found_at_any_depth() {
        let tree = |name: serde_json::Value| {
            json!({ "_type": "POINT_EVENT", "data": { "_type": "ITEM_TREE",
                "items": [{ "_type": "ELEMENT", "name": name }] } })
        };
        assert!(any_node_contradicts_rm_type("POINT_EVENT", &tree(json!(5))));
        assert!(!any_node_contradicts_rm_type(
            "POINT_EVENT",
            &tree(json!({ "value": "e" }))
        ));
        let unnamed = json!({ "_type": "POINT_EVENT", "data": { "items": [] } });
        assert!(!any_node_contradicts_rm_type("POINT_EVENT", &unnamed));
    }
}
