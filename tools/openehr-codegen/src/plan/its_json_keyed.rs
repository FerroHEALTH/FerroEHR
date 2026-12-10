// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `Hash<String, T>` attributes ITS-JSON writes as an array of `T`, each
//! entry's key carried by the entry itself.
//!
//! The model keeps the BMM `Hash` (a `BTreeMap`); only the canonical-JSON
//! codec writes the values in key order and reads them back keyed by
//! [`KeyedArray::key_path`], refusing a repeated key. Every other `Hash` is a
//! JSON object keyed by the hash key, as ITS-JSON writes `Hash<String,
//! String>` and the AM `Hash_of_String_…` definitions (`"type": "object"`).
//! The ITS-JSON forms that cannot carry the key stay objects, as
//! [`ITS_JSON_KEYLESS_HASHES`] records (#7427, #7428, #7429).

/// One `Hash` attribute written as an ITS-JSON array.
pub(crate) struct KeyedArray {
    /// The declaring BMM class; the entry reaches every descendant.
    pub owner: &'static str,
    /// The `Hash`-typed attribute.
    pub field: &'static str,
    /// The BMM class of the hash values.
    pub item: &'static str,
    /// The attribute path from a value to its `String` key.
    pub key_path: &'static [&'static str],
    /// Whether ITS-JSON bounds the array `minItems: 1`.
    pub min_one: bool,
    /// The ITS-JSON schema statements, as paths under
    /// `crates/openehr-its/schemas/json/` to the property definition.
    pub its_json: &'static [&'static str],
    /// The text that names the key.
    pub citation: &'static str,
}

/// Every `Hash` attribute whose ITS-JSON form is an array of its values.
pub(crate) const ITS_JSON_KEYED_ARRAYS: &[KeyedArray] = &[
    KeyedArray {
        owner: "RESOURCE_DESCRIPTION",
        field: "details",
        item: "RESOURCE_DESCRIPTION_ITEM",
        key_path: &["language", "code_string"],
        min_one: true,
        its_json: &[
            "BASE/Release-1.1.0/Resource/RESOURCE_DESCRIPTION.json#/definitions/RESOURCE_DESCRIPTION/properties/details",
            "RM/Release-1.0.3/Common/RESOURCE_DESCRIPTION.json#/definitions/RESOURCE_DESCRIPTION/properties/details",
        ],
        citation: "docs/specs/openehr/BASE/docs/UML/classes/org.openehr.base.resource.resource_description.adoc \
                   \u{a7}Attributes: `details` is \"Details of all parts of resource description that are \
                   natural language-dependent, keyed by language code\", the item's `language`",
    },
    KeyedArray {
        owner: "AUTHORED_RESOURCE",
        field: "translations",
        item: "TRANSLATION_DETAILS",
        key_path: &["language", "code_string"],
        min_one: false,
        its_json: &[
            "AM/Release-2.2.0/Aom2/AUTHORED_ARCHETYPE.json#/properties/translations",
            "AM/Release-2.2.0/P_aom2/P_AUTHORED_RESOURCE.json#/properties/translations",
        ],
        citation: "docs/specs/openehr/BASE/docs/UML/classes/org.openehr.base.resource.authored_resource.adoc \
                   \u{a7}Attributes: `translations` is \"List of details for each natural translation made \
                   of this resource, keyed by language code\", the item's `language`",
    },
    KeyedArray {
        owner: "AOM_PROFILE",
        field: "aom_rm_type_mappings",
        item: "AOM_TYPE_MAPPING",
        key_path: &["source_class_name"],
        min_one: false,
        its_json: &[
            "AM/Release-2.2.0/Aom2_profile/AOM_PROFILE.json#/properties/aom_rm_type_mappings",
        ],
        citation: "docs/specs/openehr/AM/docs/AOM2/master11-rm_adaptation.adoc \u{a7}Mapping RM Entities to AOM Entities: \
                   each `aom_rm_type_mappings` entry is keyed by its `source_class_name`",
    },
    KeyedArray {
        owner: "AOM_TYPE_MAPPING",
        field: "property_mappings",
        item: "AOM_PROPERTY_MAPPING",
        key_path: &["source_property_name"],
        min_one: false,
        its_json: &[
            "AM/Release-2.2.0/Aom2_profile/AOM_TYPE_MAPPING.json#/properties/property_mappings",
        ],
        citation: "docs/specs/openehr/AM/docs/AOM2/master11-rm_adaptation.adoc \u{a7}Mapping RM Entities to AOM Entities: \
                   each `property_mappings` entry is keyed by its `source_property_name`",
    },
];

/// The [`ITS_JSON_KEYED_ARRAYS`] entry for `field` declared on `owner`.
#[must_use]
pub(crate) fn keyed_array(owner: &str, field: &str) -> Option<&'static KeyedArray> {
    ITS_JSON_KEYED_ARRAYS
        .iter()
        .find(|e| e.owner == owner && e.field == field)
}

/// The key path of an item class, if any entry keys its values.
#[must_use]
pub(crate) fn item_key_path(item: &str) -> Option<&'static [&'static str]> {
    ITS_JSON_KEYED_ARRAYS
        .iter()
        .find(|e| e.item == item)
        .map(|e| e.key_path)
}

/// One `Hash` attribute whose ITS-JSON form cannot carry the hash key, so the
/// codec keeps the JSON object keyed by it.
pub(crate) struct KeylessHash {
    /// The declaring BMM class.
    pub owner: &'static str,
    /// The `Hash`-typed attribute.
    pub field: &'static str,
    /// The ITS-JSON schema statements of the lossy form, as paths under
    /// `crates/openehr-its/schemas/json/` to the property definition.
    pub its_json: &'static [&'static str],
    /// The upstream report that records the defect.
    pub report: &'static str,
    /// The text that types the attribute a keyed `Hash`.
    pub citation: &'static str,
}

/// Every `Hash` attribute ITS-JSON writes in a form that drops the key: an
/// array whose items carry no key, or a single value.
pub(crate) const ITS_JSON_KEYLESS_HASHES: &[KeylessHash] = &[
    KeylessHash {
        owner: "RM_OVERLAY",
        field: "rm_visibility",
        its_json: &["AM/Release-2.2.0/Aom2/RM_OVERLAY.json#/properties/rm_visibility"],
        report: "#7427",
        citation: "docs/specs/openehr/AM/docs/UML/classes/org.openehr.am.aom2.rm_overlay.adoc \
                   \u{a7}Attributes: `rm_visibility` is `Hash<String, RM_ATTRIBUTE_VISIBILITY>`, \
                   \"Key is path to an RM attribute\"",
    },
    KeylessHash {
        owner: "OPERATIONAL_TEMPLATE",
        field: "terminology_extracts",
        its_json: &[
            "AM/Release-2.1.0/Aom2/OPERATIONAL_TEMPLATE.json#/properties/terminology_extracts",
            "AM/Release-2.2.0/Aom2/OPERATIONAL_TEMPLATE.json#/properties/terminology_extracts",
        ],
        report: "#7427",
        citation: "docs/specs/openehr/AM/docs/UML/classes/org.openehr.am.aom2.operational_template.adoc \
                   \u{a7}Attributes: `terminology_extracts` is `Hash<String, ARCHETYPE_TERMINOLOGY>`",
    },
    KeylessHash {
        owner: "P_OPERATIONAL_TEMPLATE",
        field: "component_terminologies",
        its_json: &[
            "AM/Release-2.1.0/P_aom2/P_OPERATIONAL_TEMPLATE.json#/properties/component_terminologies",
            "AM/Release-2.2.0/P_aom2/P_OPERATIONAL_TEMPLATE.json#/properties/component_terminologies",
        ],
        report: "#7427",
        citation: "docs/specs/openehr/AM/docs/UML/classes/org.openehr.am.aom2.operational_template.adoc \
                   \u{a7}Attributes: `component_terminologies` is `Hash<String, ARCHETYPE_TERMINOLOGY>`, \
                   which `P_OPERATIONAL_TEMPLATE` persists",
    },
    KeylessHash {
        owner: "OPERATIONAL_TEMPLATE",
        field: "component_terminologies",
        its_json: &[
            "AM/Release-2.2.0/Aom2/OPERATIONAL_TEMPLATE.json#/properties/component_terminologies",
        ],
        report: "#7428",
        citation: "docs/specs/openehr/AM/docs/UML/classes/org.openehr.am.aom2.operational_template.adoc \
                   \u{a7}Attributes: `component_terminologies` is `Hash<String, ARCHETYPE_TERMINOLOGY>`, \
                   keyed by archetype identifier",
    },
    KeylessHash {
        owner: "RESOURCE_DESCRIPTION_ITEM",
        field: "original_resource_uri",
        its_json: &[
            "BASE/Release-1.1.0/Resource/RESOURCE_DESCRIPTION_ITEM.json#/definitions/RESOURCE_DESCRIPTION_ITEM/properties/original_resource_uri",
            "RM/Release-1.0.3/Common/RESOURCE_DESCRIPTION_ITEM.json#/definitions/RESOURCE_DESCRIPTION_ITEM/properties/original_resource_uri",
        ],
        report: "#7429",
        citation: "docs/specs/openehr/BASE/docs/UML/classes/org.openehr.base.resource.resource_description_item.adoc \
                   \u{a7}Attributes: `original_resource_uri` is `Hash<String, String>`, \"keyed by meaning\"",
    },
    KeylessHash {
        owner: "GENERIC_CONTENT_ITEM",
        field: "other_details",
        its_json: &[
            "RM/Release-1.0.4/Ehr_extract/GENERIC_CONTENT_ITEM.json#/definitions/GENERIC_CONTENT_ITEM/properties/other_details",
            "RM/Release-1.1.0/Ehr_extract/GENERIC_CONTENT_ITEM.json#/definitions/GENERIC_CONTENT_ITEM/properties/other_details",
        ],
        report: "#7429",
        citation: "docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.ehr_extract.generic_content_item.adoc \
                   \u{a7}Attributes: `other_details` is `Hash<String, String>`",
    },
];
