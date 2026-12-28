// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The per-node step of the RM-invariant walk: the fields a node's checks
//! read, the descent into one attribute, and the declared-slot-type rule.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::fmt::Write as _;

use openehr_base::validate::InvariantViolation;
use openehr_rm::v1_2::model::{self, class, declared_concrete_type, is_a};
use serde_json::Value;

use super::{LowerBounds, ValidationKind, ValidationMessage, norm_path, push, rm_invariant_pass};

/// The node fields every per-node check reads, collected in one pass.
pub(super) struct NodeFields<'a> {
    pub(super) ty: Option<&'a str>,
    pub(super) node_id: Option<&'a str>,
    pub(super) has_archetype_details: bool,
    pub(super) details_archetype_id: Option<&'a str>,
}

impl<'a> NodeFields<'a> {
    pub(super) fn of(obj: &'a serde_json::Map<String, Value>) -> Self {
        let mut fields = NodeFields {
            ty: None,
            node_id: None,
            has_archetype_details: false,
            details_archetype_id: None,
        };
        for (k, val) in obj {
            match k.as_str() {
                "_type" => fields.ty = val.as_str(),
                "archetype_node_id" => fields.node_id = val.as_str(),
                "archetype_details" => {
                    fields.has_archetype_details = !val.is_null();
                    fields.details_archetype_id = val
                        .get("archetype_id")
                        .and_then(|a| a.get("value"))
                        .and_then(Value::as_str);
                }
                _ => {}
            }
        }
        fields
    }
}

/// The `data` of an EVENT that names no `ITEM_STRUCTURE`.
///
/// RM data_structures `EVENT.data` is of the type `T` an EVENT is bound to, an
/// `ITEM_STRUCTURE` in all data. The model table types it `Any`, so no other
/// check of a draft sees it, and typed RM refuses it of a complete version.
pub(super) fn event_data(
    obj: &serde_json::Map<String, Value>,
    ty: Option<&str>,
) -> Option<InvariantViolation> {
    let data = obj.get("data").filter(|data| !data.is_null())?;
    let named = data.get("_type").and_then(Value::as_str);
    let event = matches!(ty, Some("POINT_EVENT" | "INTERVAL_EVENT"));
    if !event || named.is_some_and(|named| is_a(named, "ITEM_STRUCTURE")) {
        return None;
    }
    let message = match named {
        Some(named) => format!("is a {named}, which is not an ITEM_STRUCTURE"),
        None => "names no `_type`, which an ITEM_STRUCTURE needs".to_owned(),
    };
    Some(InvariantViolation::at("data", message))
}

/// The member `item` of the list `parent.attribute` that does not say which
/// class it is of, where the list is declared of an abstract one.
///
/// ITS-JSON lets `_type` out where the declared class is the class. Elsewhere
/// it is no missing value: without it nothing says what the object is, and
/// typed RM refuses it of a complete version.
fn unnamed_member(parent: &str, attribute: &str, item: &Value) -> Option<InvariantViolation> {
    match item.get("_type") {
        Some(Value::String(_)) => None,
        None | Some(Value::Null) => {
            let declared = model::attribute(parent, attribute)?.declared_type;
            class(declared).filter(|c| c.is_abstract)?;
            Some(InvariantViolation::here(format!(
                "names no `_type`, which a {declared} needs"
            )))
        }
        Some(_) => Some(InvariantViolation::here("its `_type` is not a class name")),
    }
}

/// Descends into one attribute of a node, checking each member's declared slot
/// type on the way down.
pub(super) fn descend_attribute(
    out: &mut Vec<ValidationMessage>,
    k: &str,
    val: &Value,
    path: &mut String,
    ty: Option<&str>,
    bounds: LowerBounds,
) {
    let child_declared = ty.and_then(|t| declared_concrete_type(t, k));
    match val {
        Value::Array(a) => {
            for (i, item) in a.iter().enumerate() {
                let base = path.len();
                let _ = write!(path, "/{k}[{i}]");
                if item.is_object() {
                    if bounds == LowerBounds::Relaxed
                        && let Some(iv) = ty.and_then(|parent| unnamed_member(parent, k, item))
                    {
                        push(out, norm_path(path), iv.message, ValidationKind::Invariant);
                    }
                    check_slot_type(out, ty, k, item, path);
                    rm_invariant_pass(out, item, path, child_declared, bounds);
                } else if let Some(iv) = ty.and_then(|parent| {
                    openehr_rm::v1_2::validate::check_slot_member_is_object(parent, k)
                }) {
                    // A scalar in a class-typed list slot is a wrong type.
                    push(out, norm_path(path), iv.message, ValidationKind::Invariant);
                }
                path.truncate(base);
            }
        }
        Value::Object(_) => {
            let base = path.len();
            let _ = write!(path, "/{k}");
            check_slot_type(out, ty, k, val, path);
            rm_invariant_pass(out, val, path, child_declared, bounds);
            path.truncate(base);
        }
        _ => {}
    }
}

/// The declared-slot-type rule, never relaxed (RM common master06 §Incomplete
/// Content): a tagged child must claim the slot's declared type or a subtype.
pub(super) fn check_slot_type(
    out: &mut Vec<ValidationMessage>,
    parent_ty: Option<&str>,
    attribute: &str,
    item: &Value,
    path: &str,
) {
    if let (Some(parent), Some(wire)) = (parent_ty, item.get("_type").and_then(Value::as_str))
        && let Some(iv) =
            openehr_rm::v1_2::validate::check_declared_slot_type(parent, attribute, wire)
    {
        push(out, norm_path(path), iv.message, ValidationKind::Invariant);
    }
}
