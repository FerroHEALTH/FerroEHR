// @generated-from-template templates/openehr-rm/validate/incomplete.rs — DO NOT EDIT; edit the source and re-run `openehr-codegen -- emit`.
// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A draft as the whole document it can become, so that the one validation of
//! a whole document judges it too.
//!
//! "In the `incomplete` state … mandatory attributes may be absent …
//! single-valued attributes may have null values and container attributes may be
//! empty … data may be missing, but it may not be wrong" (RM
//! `master06-change_control_package.adoc` §Incomplete Content).
//!
//! Typed RM cannot lack a mandatory value, so [`completed`] puts a stand-in
//! where the class table demands one, and [`for_invariants`] leaves out what an
//! invariant would compare with a stand-in. What the validation then finds is
//! [`Fault::Wrong`](openehr_base::validate::Fault), or the rule's own
//! [`Fault::Missing`](openehr_base::validate::Fault). How a missing value is
//! stood in for is our own design. The strict path uses none of this.

#![expect(
    clippy::disallowed_types,
    reason = "the wire-boundary validation reads the canonical JSON node before the typed decode \
              (#1694 boundary class)"
)]

use serde_json::{Map, Value, json};

use crate::v1_2::model::{Container, RmAttribute, RmClass, class, is_a};

/// Gives every object from `node` down that names no class the one its
/// attribute declares, as the rendering of typed RM does; `declared` is that of
/// `node` itself.
///
/// ITS-JSON lets such an object leave `_type` out, and a store that cuts its rows
/// by it would not find the object. The limits of an interval are of the class
/// its holder binds (`DV_QUANTITY.normal_range` is a `DV_INTERVAL<DV_QUANTITY>`).
/// An object in a slot of an abstract class stays unnamed.
pub fn name_classes(node: &mut Value, declared: &str) {
    name(node, class(declared), None);
}

/// [`name_classes`] with the class the generic parameter of `node` is bound to.
fn name(node: &mut Value, declared: Option<&'static RmClass>, bound: Option<&'static str>) {
    let Value::Object(members) = node else {
        return;
    };
    let unnamed = members.get("_type").is_none_or(Value::is_null);
    if let (Some(declared), true) = (declared.filter(|c| !c.is_abstract), unnamed) {
        members.insert("_type".to_owned(), Value::from(declared.name));
    }
    let Some(owner) = members.get("_type").and_then(Value::as_str).and_then(class) else {
        return;
    };
    for (attribute, member) in members.iter_mut() {
        let Some(attr) = owner.attributes.iter().find(|a| a.name == *attribute) else {
            continue;
        };
        let of = |formal: Option<_>, name| bound.filter(|_| formal.is_some()).unwrap_or(name);
        let declared = class(of(attr.formal, attr.declared_type));
        let argument = attr.type_params.first().map(|p| of(p.formal, p.name));
        match member {
            Value::Array(items) => items
                .iter_mut()
                .for_each(|item| name(item, declared, argument)),
            single => name(single, declared, argument),
        }
    }
}

/// `value`, of the class `ty`, with a stand-in for every mandatory value it
/// lacks at any depth, and without the attributes that hold nothing. What it
/// does state stays as it is, the wrong included.
#[must_use]
pub fn completed(ty: &str, value: &Value) -> Value {
    let mut named = value.clone();
    name_classes(&mut named, ty);
    fill(ty, &named, true)
}

/// [`completed`] for the class invariants of the node itself.
///
/// Left out is what an invariant would compare with a stand-in: that invariant
/// cannot be judged yet. The caller judges the parts left out as nodes of their
/// own.
#[must_use]
pub fn for_invariants(ty: &str, value: &Value) -> Value {
    // The two classes whose invariants read a list of nodes.
    let lists = matches!(ty, "HISTORY" | "ITEM_TABLE");
    let mut whole = fill(ty, value, lists);
    let Value::Object(node) = &mut whole else {
        return whole;
    };
    match ty {
        // `Limits_consistent`.
        "DV_INTERVAL" => {
            for side in ["lower", "upper"] {
                leave_out_unless(comparable(value.get(side)), node, side);
            }
        }
        // `Normal_range_and_status_consistency`.
        ty if is_a(ty, "DV_ORDERED") => {
            let range = value.get("normal_range");
            let judged = states_all(class(ty), value)
                && range.is_some_and(|range| bounds(range, "lower") && bounds(range, "upper"))
                && states(value, "/normal_status/code_string");
            leave_out_unless(judged, node, "normal_status");
        }
        // `Period_consistency`, over the events that state their time.
        "HISTORY" => {
            let judged = states(value, "/period/value") && states(value, "/origin/value");
            leave_out_unless(judged, node, "period");
            let stated = value.get("events").and_then(Value::as_array);
            if let (true, Some(Value::Array(events)), Some(stated)) =
                (judged, node.get_mut("events"), stated)
            {
                let mut stated = stated.iter();
                events.retain(|_| stated.next().is_none_or(|e| states(e, "/time/value")));
                if events.is_empty() {
                    node.remove("events");
                }
            }
        }
        // `Row_regularity`, in which a name identifies the column.
        "ITEM_TABLE" => name_cells(node, value),
        _ => {}
    }
    whole
}

/// Takes the object `attribute` out of `node` unless it can be `judged`. A
/// member of another JSON kind is wrong and stays.
fn leave_out_unless(judged: bool, node: &mut Map<String, Value>, attribute: &str) {
    if !judged && node.get(attribute).is_some_and(Value::is_object) {
        node.remove(attribute);
    }
}

/// Whether `node` states a value at `pointer`; a `null` states nothing.
fn states(node: &Value, pointer: &str) -> bool {
    node.pointer(pointer).is_some_and(|value| !value.is_null())
}

/// Whether `range` states all that decides whether a value lies on the right side
/// of its limit `side`.
fn bounds(range: &Value, side: &str) -> bool {
    let unbounded = range.get(format!("{side}_unbounded"));
    unbounded == Some(&Value::Bool(true))
        || unbounded.is_some_and(Value::is_boolean)
            && states(range, &format!("/{side}_included"))
            && comparable(range.get(side))
}

/// Whether a `DV_ORDERED` states what a comparison reads of it.
fn comparable(limit: Option<&Value>) -> bool {
    limit.is_some_and(|limit| {
        let named = limit.get("_type").and_then(Value::as_str);
        states_all(named.and_then(class), limit)
    })
}

/// Whether `node` states every mandatory value of `spec` that orders it: the
/// `symbol` of a `DV_ORDINAL` or `DV_SCALE` does not.
fn states_all(spec: Option<&RmClass>, node: &Value) -> bool {
    spec.is_some_and(|spec| {
        spec.attributes
            .iter()
            .filter(|attr| attr.is_mandatory && attr.name != "symbol")
            .all(|attr| node.get(attr.name).is_some_and(|value| !value.is_null()))
    })
}

/// Gives every cell of the completed `table` that states no name one of its own,
/// so that it is of no column of another row.
fn name_cells(table: &mut Map<String, Value>, stated: &Value) {
    let rows = table.get_mut("rows").and_then(Value::as_array_mut);
    for (r, row) in rows.into_iter().flatten().enumerate() {
        let cells = row.get_mut("items").and_then(Value::as_array_mut);
        for (c, cell) in cells.into_iter().flatten().enumerate() {
            if !states(stated, &format!("/rows/{r}/items/{c}/name/value"))
                && let Some(name) = cell.pointer_mut("/name/value")
            {
                *name = json!(format!("-{r}.{c}"));
            }
        }
    }
}

/// [`completed`], with every member of a list of objects or, without `lists`,
/// its first alone, which is all the typed dispatch keeps.
fn fill(ty: &str, value: &Value, lists: bool) -> Value {
    let (Some(spec), Value::Object(node)) = (class(ty), value) else {
        return value.clone();
    };
    let mut whole = Map::with_capacity(node.len());
    for (key, member) in node {
        let attr = spec.attributes.iter().find(|a| a.name == *key);
        let filled = match (attr, member) {
            (Some(_), Value::Null) => continue,
            (Some(attr), Value::Array(items)) if is_list(attr) => {
                let kept = match items.first() {
                    None => continue,
                    Some(Value::Object(_)) if !lists => 1,
                    Some(_) => items.len(),
                };
                let items = items.iter().take(kept);
                Value::Array(items.map(|item| fill_member(attr, item, lists)).collect())
            }
            // The class of what a generic parameter types is a missing value of the
            // whole. In a node that is judged only that of `EVENT.data` is, which the
            // walk of a draft refuses (`openehr-sdt`, `event_data`).
            (Some(attr), Value::Object(member))
                if attr.formal.is_some()
                    && (attr.is_mandatory || lists)
                    && !member.contains_key("_type") =>
            {
                continue;
            }
            (Some(attr), member) => fill_member(attr, member, lists),
            (None, member) => member.clone(),
        };
        whole.insert(key.clone(), filled);
    }
    for attr in spec.attributes.iter().filter(|attr| attr.is_mandatory) {
        if !whole.contains_key(attr.name) {
            let value = stand_in(ty, attr, &whole);
            whole.insert(attr.name.to_owned(), value);
        }
    }
    Value::Object(whole)
}

/// Whether `attr` holds a JSON array; `List<Octet>` is a base64 string.
fn is_list(attr: &RmAttribute) -> bool {
    matches!(attr.container, Container::List | Container::Set) && attr.declared_type != "Octet"
}

/// [`fill`] of one member of `attr`; one that names no class where the attribute
/// declares an abstract one stays as it is, for the reader to refuse.
fn fill_member(attr: &RmAttribute, member: &Value, lists: bool) -> Value {
    if attr.container == Container::Hash {
        return member.clone();
    }
    let named = member.get("_type").and_then(Value::as_str);
    fill(named.unwrap_or(attr.declared_type), member, lists)
}

/// A value for the mandatory `attr` of the class `owner`, which `whole` holds
/// the other values of. Every invariant that reads no other attribute accepts it.
fn stand_in(owner: &str, attr: &RmAttribute, whole: &Map<String, Value>) -> Value {
    match attr.container {
        Container::None => {}
        Container::Hash => return json!({}),
        Container::List | Container::Set => {
            let demanded = attr.nonempty || attr.cardinality.is_some_and(|c| c.lower >= 1);
            let member = demanded.then(|| one(owner, attr, whole));
            return Value::Array(member.into_iter().collect());
        }
    }
    one(owner, attr, whole)
}

/// [`stand_in`] for a single value.
fn one(owner: &str, attr: &RmAttribute, whole: &Map<String, Value>) -> Value {
    let truth = |name: &str| whole.get(name) == Some(&Value::Bool(true));
    match (attr.declared_type, attr.name) {
        // An interval is bounded where it has a limit, and holds that limit.
        ("Boolean", "lower_unbounded") => {
            json!(!whole.contains_key("lower") && !truth("lower_included"))
        }
        ("Boolean", "upper_unbounded") => {
            json!(!whole.contains_key("upper") && !truth("upper_included"))
        }
        ("Boolean", "lower_included") => json!(!truth("lower_unbounded")),
        ("Boolean", "upper_included") => json!(!truth("upper_unbounded")),
        ("Boolean", _) => json!(false),
        ("Integer" | "Integer64", _) => json!(0),
        // RM `PROPORTION_KIND` 2 is a percentage, of 100.
        ("Real", "denominator") if whole.get("type") == Some(&json!(2)) => json!(100.0),
        ("Real", _) => json!(1.0),
        ("Character", _) => json!("="),
        ("String" | "Hrid", name) => json!(match (owner, name) {
            ("DV_DATE", "value") => "2000-01-01",
            ("DV_TIME", "value") => "00:00:00",
            ("DV_DATE_TIME", "value") => "2000-01-01T00:00:00",
            ("DV_DURATION", "value") => "PT0S",
            // BASE master05 §Syntaxes: these are read by a grammar, which `-` is not in.
            ("HIER_OBJECT_ID" | "ISO_OID" | "INTERNET_ID", "value") => "0",
            ("OBJECT_VERSION_ID", "value") => "0::0::1",
            ("VERSION_TREE_ID", "value") => "1",
            ("UUID", "value") => "00000000-0000-0000-0000-000000000000",
            ("ARCHETYPE_ID", "value") => "openEHR-EHR-ELEMENT.any.v1",
            // `Scheme_valid`.
            ("DV_EHR_URI", "value") => "ehr:/",
            (_, "formalism") => "HL7:PIVL",
            (_, "namespace") => "local",
            (_, "type") => "ANY",
            _ => "-",
        }),
        // The class itself, or the descendant that demands the least.
        (declared, _) => {
            let demands = |c: &&RmClass| {
                let mandatory = c.attributes.iter().filter(|a| a.is_mandatory);
                (c.name != declared, mandatory.count())
            };
            let descendants = class(declared).map_or(&[][..], |c| c.descendants);
            let concrete = descendants.iter().filter_map(|name| class(name));
            concrete.min_by_key(demands).map_or(Value::Null, |c| {
                fill(c.name, &json!({ "_type": c.name }), true)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{completed, for_invariants, name_classes};

    /// What is there stays, what the class demands is added, and an attribute
    /// that holds nothing goes.
    #[test]
    fn a_draft_is_completed_around_what_it_states() {
        let cluster = json!({ "_type": "CLUSTER", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": 5 }, "links": [], "uid": null, "items": [] });
        let whole = completed("CLUSTER", &cluster);
        assert_eq!(whole["name"]["value"], 5, "a wrong value stays");
        assert_eq!(whole["archetype_node_id"], "at0001");
        assert!(whole.get("links").is_none() && whole.get("uid").is_none());
        assert_eq!(whole["items"][0]["_type"], "ELEMENT");
        assert_eq!(whole["items"][0]["name"]["value"], "-");
    }

    /// A node that lacks nothing is its own completion.
    #[test]
    fn a_whole_node_is_left_alone() {
        let element = json!({ "_type": "ELEMENT", "archetype_node_id": "at0002",
            "name": { "_type": "DV_TEXT", "value": "e" },
            "value": { "_type": "DV_PROPORTION", "numerator": 1.0, "denominator": 100.0,
                "type": 2 } });
        assert_eq!(completed("ELEMENT", &element), element);
        let unknown = json!({ "_type": "NOT_AN_RM_CLASS", "x": 1 });
        assert_eq!(completed("NOT_AN_RM_CLASS", &unknown), unknown);
    }

    /// The limits of a range are of the class of the value that holds it.
    #[test]
    fn a_limit_is_of_the_class_its_holder_binds() {
        let limits = || json!({ "lower": { "magnitude": 1.0 }, "upper": { "magnitude": 2.0 } });
        let mut value = json!({ "magnitude": 1.0, "normal_range": limits(),
            "other_reference_ranges": [{ "range": limits() }] });
        name_classes(&mut value, "DV_QUANTITY");
        for limit in [
            "/normal_range/lower",
            "/normal_range/upper",
            "/other_reference_ranges/0/range/lower",
        ] {
            let named = value.pointer(limit).and_then(|l| l.get("_type"));
            assert_eq!(named, Some(&json!("DV_QUANTITY")), "{limit}");
        }
        let mut alone = json!({ "lower": { "magnitude": 1.0 } });
        name_classes(&mut alone, "DV_INTERVAL");
        assert!(alone["lower"].get("_type").is_none(), "nothing binds it");
    }

    /// A comparison with a value that is missing is not made.
    #[test]
    fn what_would_be_compared_with_a_stand_in_is_left_out() {
        let kg = |magnitude: f64| json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" });
        let interval = json!({ "_type": "DV_INTERVAL", "lower": kg(5.0),
            "upper": { "_type": "DV_QUANTITY", "magnitude": 2.0 } });
        let judged = for_invariants("DV_INTERVAL", &interval);
        assert!(judged.get("lower").is_some() && judged.get("upper").is_none());
        let table = json!({ "_type": "ITEM_TABLE", "rows": [
            { "items": [{ "_type": "ELEMENT" }] },
            { "items": [{ "_type": "ELEMENT", "name": { "value": "x" } }] }] });
        let judged = for_invariants("ITEM_TABLE", &table);
        let name = |row: usize| judged.pointer(&format!("/rows/{row}/items/0/name/value"));
        assert_eq!(name(1), Some(&json!("x")));
        assert_ne!(name(0), name(1), "an unnamed cell is of no column yet");
    }
}
