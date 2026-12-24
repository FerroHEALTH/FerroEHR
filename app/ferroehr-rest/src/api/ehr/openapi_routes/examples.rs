// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The example resources the EHR group's operations document, all of one
//! invented EHR. No specification governs an example: our own design.

use serde_json::{Value, json};

/// The object id of the example `EHR_STATUS`.
pub(super) const EHR_STATUS: &str = "8849182c-82ad-4088-a07f-48ead4180515";

/// The object id of the example directory.
pub(super) const DIRECTORY: &str = EHR_STATUS;

/// The object id of the example `COMPOSITION`.
pub(super) const COMPOSITION: &str = "df58b2ee-30bd-4b2c-9b7d-3a0f8e5c6d21";

/// The object id of the `EHR_STATUS` the example `CONTRIBUTION` changes.
pub(super) const CHANGED_EHR_STATUS: &str = "b1e6a0c4-6b2e-4f3a-9c1d-2f5a7e8b0c31";

const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";
const FIRST_COMMIT: &str = "2026-07-26T09:12:44.512331Z";
const SECOND_COMMIT: &str = "2026-07-26T11:04:02.880114Z";

/// Returns the example `EHR`.
pub(super) fn ehr() -> Value {
    json!({
        "_type": "EHR",
        "system_id": { "_type": "HIER_OBJECT_ID", "value": "openEHRSys.example.com" },
        "ehr_id": { "_type": "HIER_OBJECT_ID", "value": EHR },
        "ehr_status": object_ref("VERSIONED_EHR_STATUS", &object_id(EHR_STATUS)),
        "time_created": { "_type": "DV_DATE_TIME", "value": FIRST_COMMIT },
        "ehr_access": object_ref(
            "VERSIONED_EHR_ACCESS",
            &object_id("1f2a3b4c-5d6e-4f70-8192-a3b4c5d6e7f8")
        )
    })
}

/// Returns an `EHR_STATUS` as a client sends it, without a `uid`.
pub(super) fn ehr_status(is_modifiable: bool) -> Value {
    json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": {
            "_type": "PARTY_SELF",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": "demographic",
                "type": "PERSON",
                "id": { "_type": "GENERIC_ID", "value": "ins01", "scheme": "demographic" }
            }
        },
        "is_queryable": true,
        "is_modifiable": is_modifiable
    })
}

/// Returns a `COMPOSITION` that records `diagnosis`, as a client sends it,
/// without a `uid`.
pub(super) fn composition(diagnosis: &str) -> Value {
    json!({
        "_type": "COMPOSITION",
        "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-COMPOSITION.encounter.v1" },
            "template_id": { "_type": "TEMPLATE_ID", "value": "problem_list.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "Encounter" },
        "language": code_phrase("ISO_639-1", "en"),
        "territory": code_phrase("ISO_3166-1", "NL"),
        "category": openehr_term("event", "433"),
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jane Roe" },
        "context": {
            "_type": "EVENT_CONTEXT",
            "start_time": { "_type": "DV_DATE_TIME", "value": FIRST_COMMIT },
            "setting": openehr_term("other care", "238")
        },
        "content": [{
            "_type": "EVALUATION",
            "archetype_node_id": "openEHR-EHR-EVALUATION.problem_diagnosis.v1",
            "name": { "_type": "DV_TEXT", "value": "Problem/Diagnosis" },
            "language": code_phrase("ISO_639-1", "en"),
            "encoding": code_phrase("IANA_character-sets", "UTF-8"),
            "subject": { "_type": "PARTY_SELF" },
            "data": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0001",
                "name": { "_type": "DV_TEXT", "value": "Tree" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0002",
                    "name": { "_type": "DV_TEXT", "value": "Problem/Diagnosis name" },
                    "value": { "_type": "DV_TEXT", "value": diagnosis }
                }]
            }
        }]
    })
}

/// Returns a directory as a client sends it, without a `uid`.
pub(super) fn directory() -> Value {
    json!({
        "_type": "FOLDER",
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": folder_archetype(),
        "name": { "_type": "DV_TEXT", "value": "root" },
        "folders": [{
            "_type": "FOLDER",
            "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
            "archetype_details": folder_archetype(),
            "name": { "_type": "DV_TEXT", "value": "episodes" },
            "items": [object_ref("COMPOSITION", &version_id(COMPOSITION, 1))]
        }]
    })
}

/// Returns `resource` as the server stores it in version `trunk` of `object`,
/// its `uid` behind its `_type`.
pub(super) fn stored(resource: Value, object: &str, trunk: u32) -> Value {
    match resource {
        Value::Object(members) => {
            let uid = ("uid".to_owned(), version_id(object, trunk));
            let mut members = members.into_iter();
            members
                .next()
                .into_iter()
                .chain([uid])
                .chain(members)
                .collect()
        }
        other => other,
    }
}

/// Returns the `ORIGINAL_VERSION` that `committer` made of `resource` as the
/// second version of `object`.
pub(super) fn second_version(object: &str, committer: &str, resource: Value) -> Value {
    json!({
        "_type": "ORIGINAL_VERSION",
        "uid": version_id(object, 2),
        "preceding_version_uid": version_id(object, 1),
        "contribution": object_ref("CONTRIBUTION", &object_id("0826851c-c4c2-4d61-92b9-410fb8275ff0")),
        "commit_audit": audit(committer, SECOND_COMMIT, &openehr_term("modification", "251")),
        "lifecycle_state": openehr_term("complete", "532"),
        "data": stored(resource, object, 2)
    })
}

/// Returns the versioned container of `object`, whose class is `rm_type`.
pub(super) fn versioned_object(rm_type: &str, object: &str) -> Value {
    json!({
        "_type": rm_type,
        "uid": object_id(object),
        "owner_id": object_ref("EHR", &object_id(EHR)),
        "time_created": { "_type": "DV_DATE_TIME", "value": FIRST_COMMIT }
    })
}

/// Returns the `REVISION_HISTORY` of `object` after `committer`'s two commits.
pub(super) fn revision_history(object: &str, committer: &str) -> Value {
    json!({
        "_type": "REVISION_HISTORY",
        "items": [
            {
                "_type": "REVISION_HISTORY_ITEM",
                "version_id": version_id(object, 1),
                "audits": [audit(committer, FIRST_COMMIT, &openehr_term("creation", "249"))]
            },
            {
                "_type": "REVISION_HISTORY_ITEM",
                "version_id": version_id(object, 2),
                "audits": [audit(committer, SECOND_COMMIT, &openehr_term("modification", "251"))]
            }
        ]
    })
}

/// Returns the stored `CONTRIBUTION` of a new `COMPOSITION` and a changed
/// `EHR_STATUS`.
pub(super) fn contribution() -> Value {
    json!({
        "_type": "CONTRIBUTION",
        "uid": object_id("0826851c-c4c2-4d61-92b9-410fb8275ff0"),
        "audit": {
            "_type": "AUDIT_DETAILS",
            "system_id": "openEHRSys.example.com",
            "time_committed": { "_type": "DV_DATE_TIME", "value": FIRST_COMMIT },
            "change_type": openehr_term("modification", "251"),
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jane Roe" },
            "description": { "_type": "DV_TEXT", "value": "Encounter recorded at triage; EHR status refreshed" }
        },
        "versions": [
            object_ref("COMPOSITION", &version_id(COMPOSITION, 1)),
            object_ref("EHR_STATUS", &version_id(CHANGED_EHR_STATUS, 2))
        ]
    })
}

/// Returns a `CONTRIBUTION` as a client commits it: a new `COMPOSITION` and a
/// changed `EHR_STATUS`.
pub(super) fn new_contribution() -> Value {
    json!({
        "versions": [
            {
                "lifecycle_state": openehr_term("complete", "532"),
                "data": composition("Asthma"),
                "commit_audit": {
                    "_type": "UPDATE_AUDIT",
                    "change_type": openehr_term("creation", "249"),
                    "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jane Roe" }
                }
            },
            {
                "preceding_version_uid": version_id(CHANGED_EHR_STATUS, 1),
                "lifecycle_state": openehr_term("complete", "532"),
                "data": ehr_status(true),
                "commit_audit": {
                    "_type": "UPDATE_AUDIT",
                    "change_type": openehr_term("modification", "251"),
                    "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jane Roe" }
                }
            }
        ],
        "audit": {
            "_type": "UPDATE_AUDIT",
            "change_type": openehr_term("modification", "251"),
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Jane Roe" },
            "description": { "_type": "DV_TEXT", "value": "Encounter recorded at triage; EHR status refreshed" }
        }
    })
}

/// Returns the `ITEM_TAG` that gives `target` the `value` under `key`.
pub(super) fn item_tag(key: &str, value: &str, target: &Value) -> Value {
    json!({
        "_type": "ITEM_TAG",
        "key": key,
        "value": value,
        "target": target,
        "owner_id": object_ref("EHR", &object_id(EHR))
    })
}

/// Returns the `ITEM_TAG` that flags the node at `target_path` of `target` for
/// a follow-up.
pub(super) fn follow_up_tag(target_path: &str, target: &Value) -> Value {
    json!({
        "_type": "ITEM_TAG",
        "key": "flag",
        "value": "follow-up",
        "target_path": target_path,
        "target": target,
        "owner_id": object_ref("EHR", &object_id(EHR))
    })
}

/// Returns the `HIER_OBJECT_ID` of `object`.
pub(super) fn object_id(object: &str) -> Value {
    json!({ "_type": "HIER_OBJECT_ID", "value": object })
}

/// Returns the `OBJECT_VERSION_ID` of version `trunk` of `object`.
pub(super) fn version_id(object: &str, trunk: u32) -> Value {
    json!({
        "_type": "OBJECT_VERSION_ID",
        "value": format!("{object}::openEHRSys.example.com::{trunk}")
    })
}

/// Returns the `DV_CODED_TEXT` of a term of the openEHR terminology.
pub(super) fn openehr_term(rubric: &str, code: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": rubric,
        "defining_code": code_phrase("openehr", code)
    })
}

fn code_phrase(terminology: &str, code: &str) -> Value {
    json!({
        "_type": "CODE_PHRASE",
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
        "code_string": code
    })
}

fn object_ref(rm_type: &str, id: &Value) -> Value {
    json!({ "_type": "OBJECT_REF", "namespace": "local", "type": rm_type, "id": id })
}

fn folder_archetype() -> Value {
    json!({
        "_type": "ARCHETYPED",
        "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
        "rm_version": "1.1.0"
    })
}

fn audit(committer: &str, time: &str, change_type: &Value) -> Value {
    json!({
        "_type": "AUDIT_DETAILS",
        "system_id": "openEHRSys.example.com",
        "committer": { "_type": "PARTY_IDENTIFIED", "name": committer },
        "time_committed": { "_type": "DV_DATE_TIME", "value": time },
        "change_type": change_type
    })
}
