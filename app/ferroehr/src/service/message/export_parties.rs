// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parties the content of an EHR Extract refers to, and how the extract
//! says of one that the requestor may not have it (RM `ehr_extract`
//! `master09-semantics.adoc` §Creation Semantics).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use openehr_rm::v1_2::ehr_extract::openehr_extract::openehr_content_item::OpenehrContentItem;
use serde_json::Value;
use uuid::Uuid;

use crate::ids::VoId;

/// The content item that stands for `party` in an extract whose requestor may
/// not read the demographic store: it names the party the content refers to and
/// says that it was left out.
///
/// NOTE: RM `ehr_extract` `extract_content_item.adoc`, `is_masked`: "True if the content of
/// this item has not been included due to insufficient access rights of requestor."
pub(super) fn masked(party: VoId) -> Value {
    openehr_its::json::to_canonical_value(&OpenehrContentItem {
        name: DvText::DvText(DvTextData {
            value: "PARTY".to_owned(),
            hyperlink: None,
            formatting: None,
            mappings: None,
            language: None,
            encoding: None,
        }),
        archetype_node_id: "OPENEHR_CONTENT_ITEM".to_owned(),
        uid: Some(UidBasedId::HierObjectId(HierObjectId::from(party.0))),
        links: None,
        archetype_details: None,
        feeder_audit: None,
        is_primary: false,
        is_changed: None,
        is_masked: Some(true),
        item: None,
    })
}

/// Walks one built content item, appending every distinct versioned-object
/// UUID a `PARTY_REF` in the `demographic` namespace names.
pub(super) fn collect_party_ids(value: &Value, out: &mut Vec<VoId>) {
    match value {
        Value::Object(map) => {
            if map.get("_type").and_then(Value::as_str) == Some("PARTY_REF")
                && map.get("namespace").and_then(Value::as_str) == Some("demographic")
                && let Some(raw) = value.pointer("/id/value").and_then(Value::as_str)
                && let Ok(uuid) = raw.parse::<Uuid>()
                && !out.contains(&VoId(uuid))
            {
                out.push(VoId(uuid));
            }
            for v in map.values() {
                collect_party_ids(v, out);
            }
        }
        Value::Array(list) => {
            for v in list {
                collect_party_ids(v, out);
            }
        }
        _ => {}
    }
}
