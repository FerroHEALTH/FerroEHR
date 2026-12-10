// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The decision-map checks that read the loaded schemas.
//!
//! The ordered-hash table, the existence contradictions, the ITS-JSON
//! `minItems` refusals, the ITS-JSON keyed arrays and the ITS-JSON forms that
//! drop a hash key, each still grounded in its vendored input.

use super::{DeclEntry, DeclMap, Error, compose, crate_keys};
use crate::load::bmm::{BmmPropKind, BmmProperty, BmmType};
use crate::plan::elided_arguments::ELIDED_ARGUMENTS;
use crate::plan::its_json_bounds::ITS_JSON_MIN_ITEMS;
use crate::plan::its_json_keyed::{ITS_JSON_KEYED_ARRAYS, ITS_JSON_KEYLESS_HASHES};
use crate::plan::ordered_hashes::ORDERED_HASHES;
use crate::plan::overrides;

/// The ordered-hash table as a declarative decision map.
pub(super) fn ordered_hash_map() -> DeclMap {
    DeclMap {
        map: "ordered_hash",
        check_existence: true,
        entries: ORDERED_HASHES
            .iter()
            .map(|e| DeclEntry {
                key: format!("{}.{}", e.owner, e.field),
                decision: "indexmap::IndexMap".to_string(),
                citation: e.citation.to_string(),
                reason: e.reason.to_string(),
            })
            .collect(),
    }
}

/// The ITS-JSON keyed arrays as a declarative decision map.
pub(super) fn keyed_array_map() -> DeclMap {
    DeclMap {
        map: "its_json_keyed_array",
        check_existence: true,
        entries: ITS_JSON_KEYED_ARRAYS
            .iter()
            .map(|e| DeclEntry {
                key: format!("{}.{}", e.owner, e.field),
                decision: format!("array of {} keyed by {}", e.item, e.key_path.join(".")),
                citation: e.citation.to_string(),
                reason: format!("ITS-JSON writes an array: {}", e.its_json.join(", ")),
            })
            .collect(),
    }
}

/// The ITS-JSON forms that drop a hash key as a declarative decision map.
pub(super) fn keyless_hash_map() -> DeclMap {
    DeclMap {
        map: "its_json_keyless_hash",
        check_existence: true,
        entries: ITS_JSON_KEYLESS_HASHES
            .iter()
            .map(|e| DeclEntry {
                key: format!("{}.{}", e.owner, e.field),
                decision: "JSON object keyed by the hash key".to_string(),
                citation: e.citation.to_string(),
                reason: format!(
                    "ITS-JSON drops the key ({}): {}",
                    e.report,
                    e.its_json.join(", ")
                ),
            })
            .collect(),
    }
}

/// The ancestor-generic class bindings as a declarative decision map.
pub(super) fn class_binding_map() -> DeclMap {
    DeclMap {
        map: "class_binding",
        check_existence: true,
        entries: overrides::CLASS_BINDINGS
            .iter()
            .map(|e| DeclEntry {
                key: e.class.to_string(),
                decision: format!("{} → {}", e.param, e.concrete),
                citation: e.citation.to_string(),
                reason: e.reason.to_string(),
            })
            .collect(),
    }
}

/// The elided generic arguments as a declarative decision map.
pub(super) fn elided_argument_map() -> DeclMap {
    DeclMap {
        map: "elided_argument",
        check_existence: true,
        entries: ELIDED_ARGUMENTS
            .iter()
            .map(|e| DeclEntry {
                key: format!("{}.{}", e.class, e.property),
                decision: format!("{}<{}>", e.root, e.arguments.join(", ")),
                citation: e.citation.to_string(),
                reason: e.reason.to_string(),
            })
            .collect(),
    }
}

/// Every declaration of `owner.field` across the loaded schemas, each with the
/// `<crate>/<file>` it comes from and whether it is mandatory and a `Hash`.
fn declarations(owner: &str, field: &str) -> Result<Vec<(String, bool, bool)>, Error> {
    Ok(props(owner, field)?
        .into_iter()
        .map(|(source, prop)| {
            let hash = matches!(&prop.kind,
                BmmPropKind::Single(BmmType::Generic { root, .. }) if root == "Hash");
            (source, prop.is_mandatory, hash)
        })
        .collect())
}

/// Every declaration of `owner.field` across the loaded schemas, each with the
/// `<crate>/<file>` it comes from.
fn props(owner: &str, field: &str) -> Result<Vec<(String, BmmProperty)>, Error> {
    let mut out = Vec::new();
    for key in crate_keys() {
        for u in compose(key)?.generations.iter().flat_map(|g| &g.units) {
            let Some(prop) = u
                .model
                .get(owner)
                .and_then(|cls| cls.properties.iter().find(|p| p.name == field))
            else {
                continue;
            };
            out.push((format!("{key}/{}", u.spec.file), prop.clone()));
        }
    }
    Ok(out)
}

/// Every ordered-hash entry whose owner no longer declares a `Hash<K, V>`.
///
/// # Errors
/// Returns an error if any composition's BMM files cannot be loaded.
pub fn stale_ordered_hashes() -> Result<Vec<String>, Error> {
    let mut stale = Vec::new();
    for entry in ORDERED_HASHES {
        let found = declarations(entry.owner, entry.field)?;
        if !found.iter().any(|(_, _, hash)| *hash) {
            stale.push(format!(
                "{}.{}: no loaded schema declares it as a Hash on its owner",
                entry.owner, entry.field
            ));
        }
    }
    Ok(stale)
}

/// Every existence-contradiction entry whose attribute is no longer a
/// mandatory `Hash<K, V>` on its owner, one message each.
///
/// # Errors
/// Returns an error if any composition's BMM files cannot be loaded.
pub fn stale_existence_contradictions() -> Result<Vec<String>, Error> {
    let mut stale = Vec::new();
    for entry in overrides::SPEC_CONTRADICTIONS
        .iter()
        .filter(|c| c.kind == overrides::ContradictionKind::Existence)
    {
        let found = declarations(entry.owner, entry.field)?;
        for (source, mandatory, hash) in &found {
            if !mandatory || !hash {
                stale.push(format!(
                    "{source}: {}.{} is no longer a mandatory Hash",
                    entry.owner, entry.field
                ));
            }
        }
        if found.is_empty() {
            stale.push(format!(
                "{}.{}: no loaded schema declares the attribute on its owner",
                entry.owner, entry.field
            ));
        }
    }
    Ok(stale)
}

/// Every ITS-JSON `minItems` entry whose ground is gone, one message each.
///
/// # Errors
/// Returns an error if the ITS-JSON schema or any composition's BMM files
/// cannot be loaded.
pub fn stale_its_json_min_items() -> Result<Vec<String>, Error> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/openehr-its/schemas/json/openehr_rm_1.1.0_all.json");
    let schema: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let mut stale = Vec::new();
    for entry in ITS_JSON_MIN_ITEMS {
        for class in entry.its_json_classes {
            let pointer = format!("/definitions/{class}/properties/{}/minItems", entry.field);
            if schema.pointer(&pointer).and_then(serde_json::Value::as_u64) != Some(1) {
                stale.push(format!(
                    "{}.{} on {class}: ITS-JSON states no minItems 1, which the entry cites as {:?}",
                    entry.owner, entry.field, entry.citation
                ));
            }
        }
        let optional_container = props(entry.owner, entry.field)?
            .iter()
            .any(|(_, p)| !p.is_mandatory && matches!(p.kind, BmmPropKind::Container { .. }));
        if !optional_container {
            stale.push(format!(
                "{}.{}: no loaded schema declares it an optional container",
                entry.owner, entry.field
            ));
        }
    }
    Ok(stale)
}

/// Every ITS-JSON keyed-array entry whose ground is gone, one message each.
///
/// Gone means the schema no longer writes an array of the item, the `minItems` bound
/// differs, the owner no longer declares `Hash<String, item>`, or the item no
/// longer carries its key attribute.
///
/// # Errors
/// Returns an error if an ITS-JSON schema or any composition's BMM files
/// cannot be loaded.
pub fn stale_its_json_keyed_arrays() -> Result<Vec<String>, Error> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/openehr-its/schemas/json");
    let mut stale = Vec::new();
    for entry in ITS_JSON_KEYED_ARRAYS {
        let at = format!("{}.{}", entry.owner, entry.field);
        for statement in entry.its_json {
            let (file, pointer) = statement.split_once('#').unwrap_or((statement, ""));
            let schema: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(root.join(file))?)?;
            let Some(prop) = schema.pointer(pointer) else {
                stale.push(format!("{at}: {statement} names no property"));
                continue;
            };
            let item_ref = prop
                .pointer("/items/$ref")
                .and_then(serde_json::Value::as_str);
            if prop.get("type").and_then(serde_json::Value::as_str) != Some("array")
                || !item_ref.is_some_and(|r| r.ends_with(&format!("/{}", entry.item)))
            {
                stale.push(format!(
                    "{at}: {statement} is not an array of {}",
                    entry.item
                ));
            }
            let min_one = prop.get("minItems").and_then(serde_json::Value::as_u64) == Some(1);
            if min_one != entry.min_one {
                stale.push(format!("{at}: {statement} states minItems 1 = {min_one}"));
            }
        }
        let hash_of_item = props(entry.owner, entry.field)?.iter().any(|(_, p)| {
            matches!(&p.kind, BmmPropKind::Single(BmmType::Generic { root, params })
                if root == "Hash" && params.last() == Some(&BmmType::Simple(entry.item.to_owned())))
        });
        if !hash_of_item {
            stale.push(format!(
                "{at}: no loaded schema declares it Hash<String, {}>",
                entry.item
            ));
        }
        let Some(first) = entry.key_path.first() else {
            stale.push(format!("{at}: the key path is empty"));
            continue;
        };
        if props(entry.item, first)?
            .iter()
            .all(|(_, p)| !p.is_mandatory)
        {
            stale.push(format!(
                "{at}: {} declares no mandatory `{first}`",
                entry.item
            ));
        }
    }
    Ok(stale)
}

/// Every ITS-JSON keyless-hash entry whose ground is gone, one message each.
///
/// Gone means the schema writes the property as a keyed object now (a
/// `"type": "object"` or a `Hash_of_String_…` definition), the owner no longer
/// declares a `Hash`, or the attribute is a keyed array as well. An upstream fix
/// fails here, so the codec and the report are revisited together.
///
/// # Errors
/// Returns an error if an ITS-JSON schema or any composition's BMM files
/// cannot be loaded.
pub fn stale_its_json_keyless_hashes() -> Result<Vec<String>, Error> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/openehr-its/schemas/json");
    let mut stale = Vec::new();
    for entry in ITS_JSON_KEYLESS_HASHES {
        let at = format!("{}.{} ({})", entry.owner, entry.field, entry.report);
        for statement in entry.its_json {
            let (file, pointer) = statement.split_once('#').unwrap_or((statement, ""));
            let schema: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(root.join(file))?)?;
            let Some(prop) = schema.pointer(pointer) else {
                stale.push(format!("{at}: {statement} names no property"));
                continue;
            };
            let object = prop.get("type").and_then(serde_json::Value::as_str) == Some("object");
            let hash_ref = prop
                .get("$ref")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|r| r.contains("/Hash_of_String_"));
            if object || hash_ref {
                stale.push(format!(
                    "{at}: {statement} writes a keyed object now; adopt it and close the report"
                ));
            }
        }
        let hash = props(entry.owner, entry.field)?.iter().any(|(_, p)| {
            matches!(&p.kind, BmmPropKind::Single(BmmType::Generic { root, .. }) if root == "Hash")
        });
        if !hash {
            stale.push(format!("{at}: no loaded schema declares it a Hash"));
        }
        if ITS_JSON_KEYED_ARRAYS
            .iter()
            .any(|k| k.owner == entry.owner && k.field == entry.field)
        {
            stale.push(format!("{at}: it is a keyed array as well"));
        }
    }
    Ok(stale)
}
