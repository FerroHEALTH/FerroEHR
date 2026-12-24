// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The example resources the demographic group's operations document, all of
//! invented parties. No specification governs an example: our own design.

use serde_json::{Value, json};

use crate::api::example_identity::{object_id, version_id};

/// The object id of the example party.
pub(super) const PARTY: &str = "8849182c-82ad-4088-a07f-48ead4180515";

const CONTRIBUTION: &str = "0826851c-c4c2-4d61-92b9-410fb8275ff0";

/// Returns a party of class `rm_type`, as a client sends it, without a `uid`.
///
/// It is called `name`, and `concept` is the concept of its archetype.
pub(super) fn party(rm_type: &str, concept: &str, name: &str) -> Value {
    let archetype = format!("openEHR-DEMOGRAPHIC-{rm_type}.{concept}.v1");
    json!({
        "_type": rm_type,
        "name": { "_type": "DV_TEXT", "value": rm_type },
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0"
        },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "name": { "_type": "DV_TEXT", "value": "legal identity" },
            "archetype_node_id": "at0001",
            "details": {
                "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "identity details" },
                "archetype_node_id": "at0002",
                "items": [{
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "name" },
                    "archetype_node_id": "at0003",
                    "value": { "_type": "DV_TEXT", "value": name }
                }]
            }
        }]
    })
}

/// Returns the versioned container of the example party.
pub(super) fn versioned_party() -> Value {
    json!({
        "_type": "VERSIONED_PARTY",
        "uid": object_id(PARTY),
        "owner_id": this_system(),
        "time_created": { "_type": "DV_DATE_TIME", "value": "2015-01-20T19:30:22.765+01:00" }
    })
}

/// Returns a `CONTRIBUTION` as a client commits it: a new `PERSON`.
pub(super) fn new_contribution() -> Value {
    json!({
        "uid": object_id(CONTRIBUTION),
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "lifecycle_state": openehr_term("complete", "532"),
            "commit_audit": {
                "_type": "UPDATE_AUDIT",
                "change_type": openehr_term("creation", "249"),
                "committer": { "_type": "PARTY_IDENTIFIED", "name": "A user name" }
            },
            "data": party("PERSON", "person", "Jane Doe")
        }],
        "audit": {
            "_type": "UPDATE_AUDIT",
            "change_type": openehr_term("creation", "249"),
            "description": { "_type": "DV_TEXT", "value": "Description text" },
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "A user name" }
        }
    })
}

/// Returns the stored `CONTRIBUTION` of a new `PERSON`.
pub(super) fn contribution() -> Value {
    json!({
        "_type": "CONTRIBUTION",
        "uid": object_id(CONTRIBUTION),
        "versions": [{
            "_type": "OBJECT_REF",
            "namespace": "local",
            "type": "PERSON",
            "id": version_id(PARTY, 1)
        }],
        "audit": {
            "_type": "AUDIT_DETAILS",
            "system_id": "openEHRSys.example.com",
            "time_committed": { "_type": "DV_DATE_TIME", "value": "2026-07-26T09:12:44.512331Z" },
            "change_type": openehr_term("creation", "249"),
            "description": { "_type": "DV_TEXT", "value": "Description text" },
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "A user name" }
        }
    })
}

/// Returns two item tags: one on the example party, and one on a node of
/// `reviewed`, the object id of a party.
pub(super) fn item_tags(reviewed: &str) -> Value {
    json!([
        {
            "_type": "ITEM_TAG",
            "key": "flag",
            "value": "follow-up",
            "target": object_id(PARTY),
            "owner_id": this_system()
        },
        {
            "_type": "ITEM_TAG",
            "key": "reviewed",
            "value": "true",
            "target_path": "/details/items[at0001]/value",
            "target": object_id(reviewed),
            "owner_id": this_system()
        }
    ])
}

fn this_system() -> Value {
    json!({
        "_type": "OBJECT_REF",
        "namespace": "local",
        "type": "SYSTEM",
        "id": object_id("openEHRSys.example.com")
    })
}

/// Returns a `DV_CODED_TEXT` in the short form ITS-REST prints in its
/// examples, without the `_type` of what it holds.
fn openehr_term(rubric: &str, code: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": rubric,
        "defining_code": {
            "terminology_id": { "value": "openehr" },
            "code_string": code
        }
    })
}
