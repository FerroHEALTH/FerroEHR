// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An attribute of an OPT 1.4 with an `ARCHETYPE_INTERNAL_REF` among its objects.
//!
//! The reference is "a constraint defined by proxy" (AOM 1.4 `archetype_internal_ref.adoc`):
//! one more object of the attribute, which takes nothing away from the others.

use openehr_its::opt14::types::{ArchetypeInternalRef, CObject};
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::json;

use super::allowed_instances::with_named_events;
use super::renamed_nodes::{bounds, elements, elements_changed, kinds, set_elements};

/// The element "X", a `DV_COUNT` of zero to ten, beside a reference to it as `at0005`.
fn referring() -> WebTemplate {
    elements_changed(&[(&["X"], bounds(0, Some(1)))], |elements| {
        elements.push(CObject::ArchetypeInternalRef(ArchetypeInternalRef {
            rm_type_name: "ELEMENT".to_owned(),
            occurrences: bounds(0, Some(1)),
            node_id: "at0005".to_owned(),
            target_path: "/data[at0001]/events[at0002]/data[at0003]/items[at0004]".to_owned(),
        }));
    })
}

/// What `wt` finds in a record with one element "X" of `magnitude` under `id`.
fn found(wt: &WebTemplate, id: &str, magnitude: i64) -> Vec<ValidationKind> {
    let mut record = with_named_events(wt, &["Baseline"]);
    set_elements(&mut record, &[("X", magnitude)]);
    record["content"][0]["data"]["events"][0]["data"]["items"][0]["archetype_node_id"] = json!(id);
    kinds(&record, wt)
}

/// A node under an id that none of the objects has is refused, as beside no reference.
#[test]
fn a_node_of_no_object_is_refused_beside_a_reference() {
    let alone = elements(&[(&["X"], bounds(0, Some(1)))]);
    assert_eq!(found(&alone, "at0099", 1), [ValidationKind::Unexpected]);
    assert_eq!(found(&referring(), "at0004", 1), []);
    assert_eq!(
        found(&referring(), "at0099", 1),
        [ValidationKind::Unexpected]
    );
}

/// The node of the reference is accepted.
#[test]
fn a_node_of_the_reference_is_accepted() {
    assert_eq!(found(&referring(), "at0005", 1), []);
}

/// The node of the reference is held to the rules of the object it names.
#[test]
fn a_node_of_the_reference_is_held_to_its_target() {
    let of_the_target = found(&referring(), "at0004", 99);
    assert_eq!(of_the_target.len(), 1, "{of_the_target:?}");
    assert_eq!(found(&referring(), "at0005", 99), of_the_target);
}
