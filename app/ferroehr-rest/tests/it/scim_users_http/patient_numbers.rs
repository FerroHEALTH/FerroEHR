// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A User who is a patient as well carries their patient numbers beside the sign-in, which
//! the identity feed writes (#8867): a SCIM `PUT` (RFC 7644 §3.5.1) replaces what SCIM
//! maps and leaves them. No openEHR spec governs SCIM: our own design.

use ferroehr::service::demographic::types::PartyKind;
use http::StatusCode;
use serde_json::json;

use super::leaving::{administered, stored};
use super::{CLIENT, app_with_service, call, create_body, created};

#[tokio::test]
async fn a_put_keeps_the_patient_number_beside_the_sign_in() {
    let (_db, service, app) = app_with_service().await;
    let key = "2819c223-7f76-453a-919d-413861904646";
    let (id, _) = created(&app, CLIENT, "eva", key).await;
    let number = json!({ "_type": "ELEMENT", "archetype_node_id": "id3",
        "name": { "_type": "DV_TEXT", "value": "Patient identifier" },
        "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.4.1", "id": "NAT-EVA",
            "type": "NI" } });
    let (version, mut person) = stored(&service, PartyKind::Person, &id).await;
    let items = person["details"]["items"].as_array_mut();
    items.expect("the identifiers").push(number.clone());
    administered(&service, (PartyKind::Person, &id, &version), "532", &person).await;

    let mut put = create_body("eva.new", "eva", key);
    put["name"]["formatted"] = json!("Eva Example");
    let path = format!("/Users/{id}");
    let (status, _, body) = call(&app, "PUT", &path, CLIENT, Some(&put), &[]).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["userName"], "eva.new");
    let (_, person) = stored(&service, PartyKind::Person, &id).await;
    let items = person["details"]["items"].as_array();
    let numbers: Vec<_> = items
        .expect("the identifiers")
        .iter()
        .filter(|item| item["value"]["type"] == "NI")
        .map(|item| &item["value"])
        .collect();
    assert_eq!(numbers, [&number["value"]], "{person}");
}
