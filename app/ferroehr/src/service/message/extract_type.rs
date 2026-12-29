// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The checks of an Extract request before anything is read: its `extract_type`,
//! of the TERM `extract_content_type` vocabulary or an RM-named content type, and
//! its lists of what to include.

use openehr_rm::v1_2::ehr_extract::common::extract_spec::ExtractSpec;
use serde_json::Value;

use crate::error::ServiceError;

/// The RM-named string tokens `EXTRACT_SPEC.extract_type` may carry, beside
/// the TERM `extract_content_type` codes.
///
/// RM `ehr_extract` `master04-common_package.adoc` §Content Criteria
/// Specification names these tokens with an "etc", and TERM
/// `SupportTerminology/master03-terminology.adoc` §Vocabularies binds the
/// attribute to the `extract_content_type` group, checked in
/// [`validate_extract_type`]. Both value spaces are accepted, and nothing
/// else, so an Extract never misdescribes itself.
const EXTRACT_CONTENT_TYPES: [&str; 6] = [
    "openehr-ehr",
    "openehr-demographic",
    "openehr-synchronisation",
    "openehr-generic",
    "generic-emr",
    "other",
];

/// `EXTRACT_SPEC.extract_type` must be coded from the TERM
/// `extract_content_type` vocabulary (openEHR terminology, concepts 803–808 —
/// TERM `SupportTerminology/master03-terminology.adoc` §Vocabularies) or from
/// the RM-named tokens in [`EXTRACT_CONTENT_TYPES`].
pub(super) fn validate_extract_type(spec: &ExtractSpec) -> Result<(), ServiceError> {
    let value = openehr_its::json::to_canonical_value(&spec.extract_type);
    let code = value
        .pointer("/defining_code/code_string")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let terminology = value
        .pointer("/defining_code/terminology_id/value")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if terminology == "openehr"
        && openehr_term::bundle::openehr().is_valid_code("extract_content_type", code)
    {
        return Ok(());
    }
    if EXTRACT_CONTENT_TYPES.contains(&code) {
        return Ok(());
    }
    Err(ServiceError::precondition(format!(
        "EXTRACT_SPEC.extract_type {code:?} is neither a member of the openEHR \
         extract_content_type vocabulary nor an RM-named extract content type \
         ({})",
        EXTRACT_CONTENT_TYPES.join(" | ")
    )))
}

/// Refuses an `EXTRACT_SPEC` that lists nothing to include of an entity: an empty
/// `item_list`, or empty `criteria` for an entity without one.
///
/// Both are `0..1` (RM `ehr_extract` `extract_entity_manifest.adoc`,
/// `extract_spec.adoc`), and leaving both out asks for the whole record.
///
/// NOTE: no openEHR text says what an empty list asks for; our own design refuses it, since the
/// whole record would be more than was named and an empty chapter would say there is nothing.
///
/// # Errors
/// `precondition_violation` (`400`) naming the attribute.
pub(super) fn refuse_empty_selection(spec: &ExtractSpec) -> Result<(), ServiceError> {
    let empty = |attribute: &str| {
        Err(ServiceError::precondition(format!(
            "`{attribute}` is an empty list, which names nothing to include; leave it out to \
             export the whole record, or list what to include"
        )))
    };
    for entity in &spec.manifest.entities {
        match (&entity.item_list, &spec.criteria) {
            (Some(items), _) if items.is_empty() => {
                return empty("EXTRACT_ENTITY_MANIFEST.item_list");
            }
            (None, Some(criteria)) if criteria.is_empty() => return empty("EXTRACT_SPEC.criteria"),
            _ => {}
        }
    }
    Ok(())
}
