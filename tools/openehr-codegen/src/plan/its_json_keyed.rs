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
//! The ITS-JSON arrays whose items carry no key stay objects (#7427, #7428,
//! #7429).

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
