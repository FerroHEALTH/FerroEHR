// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! A `DATA_BINDING` round-trips through the emitted canonical-JSON impls with
//! its elements under `elements`, the name every GDL2 example uses.

use openehr_cds::v2_0::guideline::data_binding::DataBinding;
use serde_json::{Value, json};

fn binding() -> Value {
    json!({
        "_type": "DATA_BINDING",
        "model_id": "openEHR-EHR-OBSERVATION.body_weight.v2",
        "elements": {
            "gt0003": { "_type": "GDL2_ELEMENT", "id": "gt0003", "path": "/data/events/data/items[at0004]/value" }
        },
        "type": "INPUT"
    })
}

#[test]
fn a_data_binding_round_trips() {
    let value = binding();
    let read: DataBinding = serde_json::from_value(value.clone()).expect("the binding reads");
    assert_eq!(
        read.elements.as_ref().map(std::collections::BTreeMap::len),
        Some(1)
    );
    assert_eq!(
        serde_json::to_value(&read).expect("the binding writes"),
        value
    );
}

#[test]
fn the_class_table_name_bindings_is_refused() {
    let mut value = binding();
    let elements = value["elements"].take();
    value["bindings"] = elements;
    assert!(serde_json::from_value::<DataBinding>(value).is_err());
}
