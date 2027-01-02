// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The holds an EHR Extract tells of: which of its COMPOSITIONs a professional
//! withholds from the person, and until when (Regulation (EU) 2025/327
//! Art. 3(3), `docs/law/eu/ehds/text.html`).
//!
//! The list is an `ITEM_TREE` of an archetype of our own in the
//! `other_details` of the extract's `specification` (RM `ehr_extract`,
//! `EXTRACT_SPEC.other_details`, "Other specification items. Archetypable."). It
//! names the object and the end of its hold, and neither the note nor who placed it. No openEHR spec governs it:
//! our own design/extension (#8837).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::BTreeMap;

use jiff::Timestamp;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::prelude::{Cluster, DataValue, Item, ItemStructure, ItemTree};
use serde_json::Value;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::grants::bootstrap::element;
use crate::service::FerroEhrService;
use crate::service::ehr::service::archetyped;
use crate::service::message::received::Received;
use crate::storage::access_delay::held_until;
use crate::versioning::Kind;
use crate::versioning::audit::{dv_date_time, dv_text};
use crate::versioning::import::ImportContainer;

/// The archetype of the list.
const ARCHETYPE: &str = "openEHR-EHR-ITEM_TREE.person_access_holds.v1";

/// The `CLUSTER` of one held object.
const HELD: &str = "id11";

/// The `ELEMENT` with the id of the object, a `DV_TEXT`.
const OBJECT: &str = "id12";

/// The `ELEMENT` with the end of its hold, a `DV_DATE_TIME`.
const UNTIL: &str = "id13";

impl FerroEhrService {
    /// `specification` with the list of the holds professionals placed on the COMPOSITIONs
    /// of `items`, in the place of the `other_details` a request stated.
    ///
    /// Without such a hold, or with the access-delay register off, it has no list: one that
    /// a request brought is taken out, since the extract would state it as its own.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the holds cannot be read.
    pub(super) async fn with_holds(
        &self,
        mut specification: Value,
        items: &[Value],
    ) -> Result<Value, ServiceError> {
        let holds = if self.access_delay_hours().is_some() {
            held_until(&self.pool, &compositions(items), &["professional"]).await?
        } else {
            BTreeMap::new()
        };
        if let Value::Object(stated) = &mut specification {
            if let Some(list) = self.list(&holds) {
                stated.insert("other_details".to_owned(), list);
            } else if stated.get("other_details").is_some_and(is_list) {
                stated.remove("other_details");
            }
        }
        Ok(specification)
    }

    /// The list of `holds`; `None` when there is none.
    fn list(&self, holds: &BTreeMap<Uuid, Timestamp>) -> Option<Value> {
        let held: Vec<Item> = holds
            .iter()
            .map(|(object, until)| {
                let object = DataValue::DvText(dv_text(&object.to_string()));
                let until = DataValue::DvDateTime(dv_date_time(until));
                let mut items = NonEmptyVec::of(element(OBJECT, dv_text("object"), object));
                items.push(element(UNTIL, dv_text("held until"), until));
                Item::Cluster(Box::new(Cluster {
                    name: dv_text("held composition"),
                    archetype_node_id: HELD.to_owned(),
                    uid: None,
                    links: None,
                    archetype_details: None,
                    feeder_audit: None,
                    items,
                }))
            })
            .collect();
        (!held.is_empty()).then(|| {
            openehr_its::json::to_canonical_value(&ItemStructure::ItemTree(Box::new(ItemTree {
                name: dv_text("compositions a professional holds from the person"),
                archetype_node_id: ARCHETYPE.to_owned(),
                uid: None,
                links: None,
                archetype_details: Some(Box::new(archetyped(ARCHETYPE, self.spec_profile.rm()))),
                feeder_audit: None,
                items: Some(held),
            })))
        })
    }
}

/// The COMPOSITIONs of which `items` carry a version.
fn compositions(items: &[Value]) -> Vec<Uuid> {
    items
        .iter()
        .filter_map(|item| item.get("item"))
        .filter(|object| {
            object.get("_type").and_then(Value::as_str) == Some("X_VERSIONED_COMPOSITION")
                && object
                    .get("versions")
                    .and_then(Value::as_array)
                    .is_some_and(|versions| !versions.is_empty())
        })
        .filter_map(|object| object.pointer("/uid/value")?.as_str()?.parse().ok())
        .collect()
}

/// Whether `details` are a list of holds.
fn is_list(details: &Value) -> bool {
    node(details) == Some(ARCHETYPE)
}

/// The `archetype_node_id` of `locatable`.
fn node(locatable: &Value) -> Option<&str> {
    locatable.get("archetype_node_id").and_then(Value::as_str)
}

/// Notes on each of `containers` until when `received` says a professional holds it from
/// the person. An extract without the list says nothing of holds.
///
/// A list that cannot be followed is refused: the person could read at once what it meant
/// to hold, and nobody would know.
///
/// # Errors
/// [`ServiceError::precondition`] when the list is malformed, names an object twice, or
/// names one of which the extract carries no COMPOSITION version.
pub(super) fn note_told(
    received: &Received,
    containers: &mut [ImportContainer],
) -> Result<(), ServiceError> {
    let Some(list) = received
        .canonical()
        .pointer("/specification/other_details")
        .filter(|details| is_list(details))
    else {
        return Ok(());
    };
    let told = members(list, "ITEM_TREE")
        .filter(|told| !told.is_empty())
        .ok_or_else(|| refused("is no ITEM_TREE with at least one item"))?;
    for (index, held) in told.iter().enumerate() {
        let (object, until) = hold(held).ok_or_else(|| {
            refused(&format!(
                "has an items[{index}] that is no CLUSTER {HELD} of the ELEMENT {OBJECT} with \
                 the id of an object and the ELEMENT {UNTIL} with a date and time in a time zone"
            ))
        })?;
        let container = containers
            .iter_mut()
            .find(|container| container.vo_id == object && container.kind == Kind::Composition)
            .ok_or_else(|| {
                refused(&format!(
                    "names {object}, of which the extract carries no COMPOSITION version"
                ))
            })?;
        if container.told_until.replace(until).is_some() {
            return Err(refused(&format!("names {object} twice")));
        }
    }
    Ok(())
}

/// The refusal of a list for what it `does` wrong.
fn refused(does: &str) -> ServiceError {
    ServiceError::precondition(format!(
        "the list of holds in specification.other_details ({ARCHETYPE}) {does}"
    ))
}

/// The `items` of `structure`, when it is of the RM type `class`.
fn members<'a>(structure: &'a Value, class: &str) -> Option<&'a Vec<Value>> {
    structure
        .get("items")
        .and_then(Value::as_array)
        .filter(|_| structure.get("_type").and_then(Value::as_str) == Some(class))
}

/// The object and the end of the hold that `held` tells of; `None` when it has another form
/// than [`FerroEhrService::list`] writes.
fn hold(held: &Value) -> Option<(VoId, Timestamp)> {
    let [object, until] = members(held, "CLUSTER")?.as_slice() else {
        return None;
    };
    if node(held) != Some(HELD) {
        return None;
    }
    let id = stated(object, OBJECT, "DV_TEXT")?;
    let object: VoId = id.parse().ok()?;
    let until = stated(until, UNTIL, "DV_DATE_TIME")?.parse().ok()?;
    (object.to_string() == id).then_some((object, until))
}

/// The value of the `ELEMENT` at `at`, a data value of the RM type `class`.
fn stated<'a>(element: &'a Value, at: &str, class: &str) -> Option<&'a str> {
    let value = element.get("value")?;
    (element.get("_type").and_then(Value::as_str) == Some("ELEMENT")
        && node(element) == Some(at)
        && value.get("_type").and_then(Value::as_str) == Some(class))
    .then(|| value.get("value")?.as_str())?
}
