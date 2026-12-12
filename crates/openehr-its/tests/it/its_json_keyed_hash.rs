// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    reason = "test fixtures: a malformed vendored schema should fail loudly"
)]
//! The `Hash` attributes ITS-JSON writes as an array of their values
//! (`RESOURCE_DESCRIPTION.details`, `AOM_PROFILE.aom_rm_type_mappings`,
//! `AOM_TYPE_MAPPING.property_mappings`) read and write in that form, keyed by
//! the value's own key attribute, and refuse a repeated key.

use std::collections::BTreeSet;
use std::path::Path;

use openehr_its::json::{from_canonical_value, to_canonical_value};

/// The property names a vendored ITS-JSON definition declares.
fn schema_properties(file: &str, pointer: &str) -> BTreeSet<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("schemas/json")
        .join(file);
    let schema: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read the schema"))
            .expect("parse the schema");
    schema
        .pointer(pointer)
        .and_then(serde_json::Value::as_object)
        .expect("the definition's properties")
        .keys()
        .cloned()
        .collect()
}

/// Asserts `written` is an array of objects whose members the item definition
/// declares, returning each entry's key at `key`; `_type` is the canonical
/// writer's own discriminator, which the open AM definitions do not list.
fn assert_items(written: &serde_json::Value, file: &str, pointer: &str, key: &str) -> Vec<String> {
    let declared = schema_properties(file, pointer);
    let items = written
        .as_array()
        .expect("ITS-JSON writes the hash as an array");
    items
        .iter()
        .map(|item| {
            let members = item.as_object().expect("an entry is an object");
            let undeclared: Vec<&String> = members
                .keys()
                .filter(|k| *k != "_type" && !declared.contains(*k))
                .collect();
            assert!(
                undeclared.is_empty(),
                "{file}: undeclared members {undeclared:?}"
            );
            item.pointer(key)
                .and_then(serde_json::Value::as_str)
                .expect("the entry carries its key")
                .to_owned()
        })
        .collect()
}

fn base_description(details: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "original_author": { "name": "A. Author" },
        "lifecycle_state": "published",
        "details": details
    })
}

fn base_item(language: &str, purpose: &str) -> serde_json::Value {
    serde_json::json!({
        "language": { "terminology_id": "ISO_639-1", "code_string": language },
        "purpose": purpose
    })
}

const ITEM_SCHEMA: &str = "BASE/Release-1.1.0/Resource/RESOURCE_DESCRIPTION_ITEM.json";
const ITEM_PROPS: &str = "/definitions/RESOURCE_DESCRIPTION_ITEM/properties";

#[test]
fn base_resource_description_details_round_trip_as_an_array() {
    use openehr_base::v1_3::resource::resource_description::ResourceDescription;
    let json = base_description(&serde_json::json!([
        base_item("nl", "Doel"),
        base_item("en", "Purpose")
    ]));
    let read: ResourceDescription =
        from_canonical_value(&json).expect("the ITS-JSON array form reads");
    let details = read.details.as_ref().expect("details");
    assert_eq!(
        details.keys().map(String::as_str).collect::<Vec<_>>(),
        ["en", "nl"]
    );
    assert_eq!(details["nl"].purpose, "Doel");

    let written = to_canonical_value(&read);
    let keys = assert_items(
        &written["details"],
        ITEM_SCHEMA,
        ITEM_PROPS,
        "/language/code_string",
    );
    assert_eq!(keys, ["en", "nl"], "the values are written in key order");
    let again: ResourceDescription = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);
}

#[test]
fn base_resource_description_refuses_the_keyed_object_a_repeat_and_empty() {
    use openehr_base::v1_3::resource::resource_description::ResourceDescription;
    let keyed = base_description(&serde_json::json!({ "en": base_item("en", "Purpose") }));
    let repeated = base_description(&serde_json::json!([
        base_item("en", "One"),
        base_item("en", "Two")
    ]));
    let empty = base_description(&serde_json::json!([]));
    for (case, json) in [
        ("keyed object", keyed),
        ("repeated key", repeated),
        ("empty array", empty),
    ] {
        assert!(
            from_canonical_value::<ResourceDescription>(&json).is_err(),
            "{case} must be refused"
        );
    }
}

#[test]
fn rm_resource_description_details_round_trip_as_an_array() {
    use openehr_rm::v1_1::common::resource::resource_description::ResourceDescription;
    let item = |language: &str| {
        serde_json::json!({
            "language": {
                "terminology_id": { "value": "ISO_639-1" },
                "code_string": language
            },
            "purpose": "Purpose"
        })
    };
    let json = base_description(&serde_json::json!([item("de"), item("en")]));
    let read: ResourceDescription =
        from_canonical_value(&json).expect("the ITS-JSON array form reads");
    let written = to_canonical_value(&read);
    let keys = assert_items(
        &written["details"],
        "RM/Release-1.0.3/Common/RESOURCE_DESCRIPTION_ITEM.json",
        ITEM_PROPS,
        "/language/code_string",
    );
    assert_eq!(keys, ["de", "en"]);
    let repeated = base_description(&serde_json::json!([item("en"), item("en")]));
    assert!(from_canonical_value::<ResourceDescription>(&repeated).is_err());
}

/// The openEHR AOM profile mapping of `master11-rm_adaptation.adoc` §Mapping RM
/// Entities to AOM Entities, in its ITS-JSON form.
#[test]
fn aom_profile_type_and_property_mappings_round_trip_as_arrays() {
    use openehr_am::v2_4::aom2::profile::aom_profile::AomProfile;
    let mapping = |source: &str, target: &str| serde_json::json!({ "source_property_name": source, "target_property_name": target });
    let json = serde_json::json!({
        "profile_name": "openEHR",
        "aom_rm_type_mappings": [{
            "source_class_name": "TERMINOLOGY_CODE",
            "target_class_name": "CODE_PHRASE",
            "property_mappings": [
                mapping("terminology_id", "terminology_id"),
                mapping("code_string", "code_string")
            ]
        }]
    });
    let read: AomProfile = from_canonical_value(&json).expect("the ITS-JSON array form reads");
    let types = read.aom_rm_type_mappings.as_ref().expect("type mappings");
    let properties = types["TERMINOLOGY_CODE"]
        .property_mappings
        .as_ref()
        .expect("property mappings");
    assert_eq!(
        properties.keys().map(String::as_str).collect::<Vec<_>>(),
        ["code_string", "terminology_id"]
    );

    let written = to_canonical_value(&read);
    let profile = "AM/Release-2.2.0/Aom2_profile/";
    let type_keys = assert_items(
        &written["aom_rm_type_mappings"],
        &format!("{profile}AOM_TYPE_MAPPING.json"),
        "/properties",
        "/source_class_name",
    );
    assert_eq!(type_keys, ["TERMINOLOGY_CODE"]);
    let property_keys = assert_items(
        &written["aom_rm_type_mappings"][0]["property_mappings"],
        &format!("{profile}AOM_PROPERTY_MAPPING.json"),
        "/properties",
        "/source_property_name",
    );
    assert_eq!(property_keys, ["code_string", "terminology_id"]);
    let again: AomProfile = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);
}
