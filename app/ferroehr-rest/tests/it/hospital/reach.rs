// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each person of the hospital reaches (#8287, #8288), and that the
//! answer is the same whatever the patient restricted (EHDS Art. 8, third
//! paragraph, `docs/law/eu/ehds/text.html`).

use http::StatusCode;
use serde_json::{Value, json};

use crate::common::EXT;
use crate::hospital::build::world;
use crate::hospital::world::{LAB_TEMPLATE, ROOT, World, call};

/// The reach `caller` reads, declaring treatment.
async fn reach(world: &World, caller: &str) -> Value {
    let uri = format!("{EXT}/access/reach");
    let answer = call(&world.app, caller, "GET", &uri, Some("TREAT"), None).await;
    assert_eq!(answer.status, StatusCode::OK, "{caller}: {}", answer.body);
    answer.json()
}

/// The rule that keeps the nurse from writing the diagnosis summary names its
/// template before anything is written, and to nobody it does not bind.
#[tokio::test]
async fn a_nurse_reads_which_template_the_policy_keeps_from_her() {
    let world = Box::pin(world()).await;
    let nurse = reach(&world, "devries").await;
    assert_eq!(nurse["barred_templates"], json!([LAB_TEMPLATE]), "{nurse}");
    let physician = reach(&world, "jansen").await;
    assert_eq!(physician["barred_templates"], json!([]), "{physician}");
}

#[tokio::test]
async fn only_the_administrator_reaches_the_admin_api() {
    let world = Box::pin(world()).await;
    for (caller, administrator) in [("devries", false), ("jansen", false), (ROOT, true)] {
        let read = reach(&world, caller).await;
        assert_eq!(
            read["administrator"],
            json!(administrator),
            "{caller}: {read}"
        );
        assert_eq!(read["access_log"], json!(administrator), "{caller}: {read}");
    }
}

/// The patient reads the access log of her own record and is no
/// administrator.
#[tokio::test]
async fn the_patient_reaches_the_access_log_of_her_record() {
    let world = Box::pin(world()).await;
    let read = reach(&world, &format!("eva:{}", world.ehr)).await;
    assert_eq!(read["access_log"], json!(true), "{read}");
    assert_eq!(read["administrator"], json!(false), "{read}");
    assert_eq!(read["records"], json!(true), "{read}");
}
