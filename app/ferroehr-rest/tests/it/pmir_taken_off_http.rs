// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An administrator puts a merge right that the Registry cannot undo (#8869): the pseudonym is
//! taken off the survivor's `PERSON` and written on the merged patient's, over the Demographic
//! API. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own
//! design.

use http::StatusCode;
use serde_json::Value;

use crate::access_log_reads_http::get;
use crate::common::{self, BASE};
use crate::pmir_approved_http::approved;
use crate::pmir_signed_in_http::{Reader, Somebody, World};

/// The path of the `PERSON` of `one`.
fn path(one: &Somebody) -> String {
    format!("{BASE}/demographic/person/{}", one.person)
}

/// The latest version of the `PERSON` of `one`, as the administrator reads it.
async fn person(w: &World, one: &Somebody) -> Value {
    let (status, body) = get(&w.app, &path(one), &common::basic_credential("root")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// The administrator writes `body` as the next version of the `PERSON` of `one`.
async fn write(w: &World, one: &Somebody, body: &Value) {
    let version = body["uid"]["value"].as_str().expect("a version uid");
    let request = common::req("PUT", path(one))
        .auth(common::basic_credential("root"))
        .if_match(format!("\"{version}\""))
        .json(body.to_string())
        .build();
    let (status, said) = common::send_body(&w.app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{said}");
}

/// The elements of the details of a `PERSON`.
fn details(person: &mut Value) -> &mut Vec<Value> {
    person["details"]["items"]
        .as_array_mut()
        .expect("the details")
}

/// The administrator takes Ben's pseudonym off Eva's `PERSON` and writes it on Ben's.
async fn gives_back(w: &World) {
    let mut eva = person(w, &w.eva).await;
    let pseudonym = w.ben.pseudonym.as_str();
    let (moved, kept): (Vec<Value>, Vec<Value>) = std::mem::take(details(&mut eva))
        .into_iter()
        .partition(|element| element["value"]["id"] == pseudonym);
    assert_eq!(moved.len(), 1, "the merge wrote it on Eva's");
    *details(&mut eva) = kept;
    write(w, &w.eva, &eva).await;
    let mut ben = person(w, &w.ben).await;
    details(&mut ben).extend(moved);
    write(w, &w.ben, &ben).await;
}

#[tokio::test]
async fn a_pseudonym_taken_off_a_deleted_survivor_gives_each_their_own_record() {
    let w = World::known(Reader::Representative, Reader::Themself).await;
    w.merges().await;
    approved(&w).await;
    w.deletes_eva().await;
    w.assert_reaches("eva", &[&w.eva, &w.ben], &[], "deleted")
        .await;

    gives_back(&w).await;

    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "given back")
        .await;
    w.assert_reaches("ben", &[&w.ben], &[&w.eva], "given back")
        .await;
}

/// The Registry states the same once more: the pseudonym waits for an administrator.
#[tokio::test]
async fn a_pseudonym_taken_off_stays_off_when_the_registry_states_it_again() {
    let w = World::known(Reader::Representative, Reader::Nobody).await;
    w.merges().await;
    approved(&w).await;
    let mut eva = person(&w, &w.eva).await;
    details(&mut eva).retain(|element| element["value"]["id"] != w.ben.pseudonym.as_str());
    write(&w, &w.eva, &eva).await;

    w.states_both("again").await;

    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "stated again")
        .await;
}
