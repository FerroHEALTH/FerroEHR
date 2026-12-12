// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    reason = "test fixtures: a malformed vendored schema should fail loudly"
)]
//! The `Hash` attributes whose ITS-JSON form cannot carry the hash key read
//! and write as a JSON object keyed by it, and the lossy ITS-JSON form is
//! refused: `RM_OVERLAY.rm_visibility`, `OPERATIONAL_TEMPLATE.terminology_extracts`
//! and `P_OPERATIONAL_TEMPLATE.component_terminologies` (#7427),
//! `OPERATIONAL_TEMPLATE.component_terminologies` (#7428),
//! `RESOURCE_DESCRIPTION_ITEM.original_resource_uri` and
//! `GENERIC_CONTENT_ITEM.other_details` (#7429).

use std::path::Path;

use openehr_its::json::{from_canonical_value, to_canonical_value};

/// The vendored ITS-JSON property definition at `pointer` in `file`.
fn schema_property(file: &str, pointer: &str) -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("schemas/json")
        .join(file);
    let schema: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read the schema"))
            .expect("parse the schema");
    schema
        .pointer(pointer)
        .cloned()
        .expect("the property definition")
}

/// Asserts the vendored schema still writes the property as an array, the
/// form the upstream report names; an upstream fix fails here, so the codec
/// and the report are revisited together.
fn assert_lossy_array(file: &str, pointer: &str) {
    let property = schema_property(file, pointer);
    assert_eq!(
        property.get("type").and_then(serde_json::Value::as_str),
        Some("array"),
        "{file}{pointer} no longer writes an array: revisit the codec and the upstream report"
    );
}

/// `Hash<String, RM_ATTRIBUTE_VISIBILITY>`, keyed by an RM attribute path
/// (AOM2 `rm_overlay` class table §Attributes); `RM_ATTRIBUTE_VISIBILITY`
/// carries only `visibility` and `alias`.
#[test]
fn rm_visibility_round_trips_as_an_object_keyed_by_path() {
    use openehr_am::v2_4::aom2::rm_overlay::rm_overlay::RmOverlay;
    assert_lossy_array(
        "AM/Release-2.2.0/Aom2/RM_OVERLAY.json",
        "/properties/rm_visibility",
    );
    let json = serde_json::json!({
        "rm_visibility": {
            "/subject": { "visibility": "hide" },
            "/data[id2]/events[id3]/math_function": { "visibility": "show" }
        }
    });
    let read: RmOverlay = from_canonical_value(&json).expect("the keyed object reads");
    let visibility = read.rm_visibility.as_ref().expect("rm_visibility");
    assert_eq!(
        visibility.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/data[id2]/events[id3]/math_function", "/subject"]
    );
    let written = to_canonical_value(&read);
    assert!(
        written["rm_visibility"].is_object(),
        "the hash keeps its keys: {written}"
    );
    let again: RmOverlay = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);

    let lossy = serde_json::json!({ "rm_visibility": [{ "visibility": "hide" }] });
    assert!(
        from_canonical_value::<RmOverlay>(&lossy).is_err(),
        "an array whose items carry no key must be refused"
    );
}

/// `Hash<String, String>` keyed by meaning (BASE `resource_description_item`
/// class table §Attributes).
#[test]
fn original_resource_uri_round_trips_as_an_object() {
    use openehr_base::v1_3::resource::resource_description_item::ResourceDescriptionItem;
    for file in [
        "BASE/Release-1.1.0/Resource/RESOURCE_DESCRIPTION_ITEM.json",
        "RM/Release-1.0.3/Common/RESOURCE_DESCRIPTION_ITEM.json",
    ] {
        assert_lossy_array(
            file,
            "/definitions/RESOURCE_DESCRIPTION_ITEM/properties/original_resource_uri",
        );
    }
    let item = |uri: serde_json::Value| {
        serde_json::json!({
            "language": { "terminology_id": "ISO_639-1", "code_string": "en" },
            "purpose": "Purpose",
            "original_resource_uri": uri
        })
    };
    let json = item(serde_json::json!({ "guideline": "https://example.org/guideline" }));
    let read: ResourceDescriptionItem = from_canonical_value(&json).expect("the object reads");
    assert_eq!(
        read.original_resource_uri
            .as_ref()
            .and_then(|uris| uris.get("guideline"))
            .map(String::as_str),
        Some("https://example.org/guideline")
    );
    let written = to_canonical_value(&read);
    assert_eq!(
        written["original_resource_uri"],
        json["original_resource_uri"]
    );

    let lossy = item(serde_json::json!([{ "guideline": "https://example.org/guideline" }]));
    assert!(
        from_canonical_value::<ResourceDescriptionItem>(&lossy).is_err(),
        "the ITS-JSON array of untyped objects must be refused"
    );
}

/// `Hash<String, String>` (RM `generic_content_item` class table
/// §Attributes), an object in RM Release-1.0.3 and an array of strings since.
#[test]
fn generic_content_item_other_details_round_trip_as_an_object() {
    use openehr_rm::v1_1::ehr_extract::generic_extract::generic_content_item::GenericContentItem;
    for release in ["1.0.4", "1.1.0"] {
        assert_lossy_array(
            &format!("RM/Release-{release}/Ehr_extract/GENERIC_CONTENT_ITEM.json"),
            "/definitions/GENERIC_CONTENT_ITEM/properties/other_details",
        );
    }
    let content = |details: serde_json::Value| {
        serde_json::json!({
            "name": { "value": "Item" },
            "archetype_node_id": "at0001",
            "is_primary": true,
            "other_details": details
        })
    };
    let json = content(serde_json::json!({ "source": "lab", "batch": "7" }));
    let read: GenericContentItem = from_canonical_value(&json).expect("the object reads");
    let written = to_canonical_value(&read);
    assert_eq!(written["other_details"], json["other_details"]);
    let again: GenericContentItem = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);

    let lossy = content(serde_json::json!(["lab", "7"]));
    assert!(
        from_canonical_value::<GenericContentItem>(&lossy).is_err(),
        "the ITS-JSON array of strings drops the keys and must be refused"
    );
}

/// A flat `ARCHETYPE_TERMINOLOGY` of the archetype whose concept is `id1`.
fn archetype_terminology(text: &str) -> serde_json::Value {
    serde_json::json!({
        "is_differential": false,
        "original_language": "[ISO_639-1::en]",
        "concept_code": "id1",
        "term_definitions": {
            "en": { "id1": { "code": "id1", "text": text, "description": text } }
        }
    })
}

/// An `OPERATIONAL_TEMPLATE` carrying `value` at `field` beside its required
/// attributes.
fn operational_template(field: &str, value: serde_json::Value) -> serde_json::Value {
    let mut template = serde_json::json!({
        "archetype_id": {
            "rm_publisher": "openEHR",
            "rm_package": "EHR",
            "rm_class": "COMPOSITION",
            "concept_id": "report",
            "release_version": "1.0.0",
            "version_status": "released",
            "build_count": "0"
        },
        "is_differential": false,
        "definition": { "_type": "C_COMPLEX_OBJECT", "rm_type_name": "COMPOSITION", "node_id": "id1" },
        "terminology": archetype_terminology("Report"),
        "original_language": { "terminology_id": "ISO_639-1", "code_string": "en" },
        "rm_release": "1.1.0",
        "is_generated": true,
        "other_meta_data": {}
    });
    if let Some(object) = template.as_object_mut() {
        object.insert(field.to_owned(), value);
    }
    template
}

/// `Hash<String, ARCHETYPE_TERMINOLOGY>` keyed by archetype identifier (AOM2
/// `operational_template` class table §Attributes); `ARCHETYPE_TERMINOLOGY`
/// carries no archetype identifier.
#[test]
fn terminology_extracts_round_trip_as_an_object_keyed_by_archetype() {
    use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
    for release in ["2.1.0", "2.2.0"] {
        assert_lossy_array(
            &format!("AM/Release-{release}/Aom2/OPERATIONAL_TEMPLATE.json"),
            "/properties/terminology_extracts",
        );
    }
    let json = operational_template(
        "terminology_extracts",
        serde_json::json!({
            "openEHR-EHR-OBSERVATION.lab_test.v1.0.0": archetype_terminology("Lab test")
        }),
    );
    let read: OperationalTemplate = from_canonical_value(&json).expect("the keyed object reads");
    assert_eq!(
        read.terminology_extracts
            .as_ref()
            .map(|extracts| extracts.keys().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["openEHR-EHR-OBSERVATION.lab_test.v1.0.0"])
    );
    let written = to_canonical_value(&read);
    assert!(
        written["terminology_extracts"].is_object(),
        "the hash keeps its keys: {written}"
    );
    let again: OperationalTemplate = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);

    let lossy = operational_template(
        "terminology_extracts",
        serde_json::json!([archetype_terminology("Lab test")]),
    );
    let refused = from_canonical_value::<OperationalTemplate>(&lossy)
        .expect_err("an array whose items carry no archetype identifier must be refused");
    assert!(
        format!("{refused:?}").contains("terminology_extracts"),
        "refused at the hash: {refused:?}"
    );
}

/// A `P_ARCHETYPE_TERMINOLOGY`, the persisted form of an archetype's terminology.
fn p_archetype_terminology(text: &str) -> serde_json::Value {
    serde_json::json!({
        "is_differential": false,
        "original_language": "[ISO_639-1::en]",
        "term_definitions": {
            "en": { "id1": { "code": "id1", "text": text, "description": text } }
        }
    })
}

/// `P_OPERATIONAL_TEMPLATE` persists `component_terminologies`, the
/// `Hash<String, ARCHETYPE_TERMINOLOGY>` of the AOM2 `operational_template`
/// class table §Attributes, keyed by archetype identifier.
#[test]
fn p_component_terminologies_round_trip_as_an_object_keyed_by_archetype() {
    use openehr_am::v2_4::aom2::persistence::archetype::p_operational_template::POperationalTemplate;
    for release in ["2.1.0", "2.2.0"] {
        assert_lossy_array(
            &format!("AM/Release-{release}/P_aom2/P_OPERATIONAL_TEMPLATE.json"),
            "/properties/component_terminologies",
        );
    }
    let template = |terminologies: serde_json::Value| {
        serde_json::json!({
            "archetype_id": {
                "rm_publisher": "openEHR",
                "rm_package": "EHR",
                "rm_class": "COMPOSITION",
                "concept_id": "report",
                "release_version": "1.0.0",
                "version_status": "released",
                "build_count": "0"
            },
            "is_differential": false,
            "definition": {
                "_type": "P_C_COMPLEX_OBJECT",
                "rm_type_name": "COMPOSITION",
                "node_id": "id1",
                "default_value": {}
            },
            "terminology": p_archetype_terminology("Report"),
            "original_language": "[ISO_639-1::en]",
            "rm_release": "1.1.0",
            "is_generated": true,
            "other_meta_data": {},
            "component_terminologies": terminologies
        })
    };
    let json = template(serde_json::json!({
        "openEHR-EHR-OBSERVATION.lab_test.v1.0.0": p_archetype_terminology("Lab test")
    }));
    let read: POperationalTemplate = from_canonical_value(&json).expect("the keyed object reads");
    assert_eq!(
        read.component_terminologies
            .as_ref()
            .map(|terminologies| terminologies.keys().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["openEHR-EHR-OBSERVATION.lab_test.v1.0.0"])
    );
    let written = to_canonical_value(&read);
    assert!(
        written["component_terminologies"].is_object(),
        "the hash keeps its keys: {written}"
    );
    let again: POperationalTemplate = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);

    let lossy = template(serde_json::json!([p_archetype_terminology("Lab test")]));
    let refused = from_canonical_value::<POperationalTemplate>(&lossy)
        .expect_err("an array whose items carry no archetype identifier must be refused");
    assert!(
        format!("{refused:?}").contains("component_terminologies"),
        "refused at the hash: {refused:?}"
    );
}

/// `Hash<String, ARCHETYPE_TERMINOLOGY>` keyed by archetype identifier (AOM2
/// `operational_template` class table §Attributes), the
/// `Hash_of_String_ARCHETYPE_TERMINOLOGY` of AM Release-2.1.0; AM
/// Release-2.2.0 refers to one `ARCHETYPE_TERMINOLOGY` instead.
#[test]
fn component_terminologies_round_trip_as_an_object_keyed_by_archetype() {
    use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
    let pointer = "/properties/component_terminologies/$ref";
    assert_eq!(
        schema_property("AM/Release-2.1.0/Aom2/OPERATIONAL_TEMPLATE.json", pointer).as_str(),
        Some("all.json#/definitions/Hash_of_String_ARCHETYPE_TERMINOLOGY")
    );
    assert_eq!(
        schema_property("AM/Release-2.2.0/Aom2/OPERATIONAL_TEMPLATE.json", pointer).as_str(),
        Some("all.json#/definitions/ARCHETYPE_TERMINOLOGY"),
        "AM Release-2.2.0 no longer refers to a single terminology: revisit the codec and the upstream report"
    );
    let json = operational_template(
        "component_terminologies",
        serde_json::json!({
            "openEHR-EHR-OBSERVATION.lab_test.v1.0.0": archetype_terminology("Lab test"),
            "openEHR-EHR-CLUSTER.specimen.v1.0.0": archetype_terminology("Specimen")
        }),
    );
    let read: OperationalTemplate = from_canonical_value(&json).expect("the keyed object reads");
    assert_eq!(
        read.component_terminologies
            .as_ref()
            .map(|terminologies| terminologies.keys().map(String::as_str).collect::<Vec<_>>()),
        Some(vec![
            "openEHR-EHR-CLUSTER.specimen.v1.0.0",
            "openEHR-EHR-OBSERVATION.lab_test.v1.0.0"
        ])
    );
    let written = to_canonical_value(&read);
    let again: OperationalTemplate = from_canonical_value(&written).expect("reads back");
    assert_eq!(again, read);

    let single = operational_template("component_terminologies", archetype_terminology("Lab test"));
    let refused = from_canonical_value::<OperationalTemplate>(&single)
        .expect_err("one terminology with no archetype identifier must be refused");
    assert!(
        format!("{refused:?}").contains("component_terminologies"),
        "refused at the hash: {refused:?}"
    );
}
