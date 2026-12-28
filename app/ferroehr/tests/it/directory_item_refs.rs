// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a FOLDER's `items` name is not judged: RM ehr master04 §Folders lets a
//! Folder refer to a COMPOSITION "or other target object", and BASE
//! `object_ref.adoc` to one that "may exist locally or be maintained outside
//! the current namespace". A query finds the objects of the EHR alone.

use serde_json::{Value, json};

use ferroehr::error::ServiceError;
use ferroehr::service::DEFAULT_SYSTEM_ID;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{commit_audit, composition, create_ehr, folder, lifecycle, service, uv};

/// An id no object of the store has.
const NOWHERE: &str = "8f8f0d7e-1111-4e6e-9c3a-000000000001";

/// A FOLDER named `root` with one reference per `(namespace, id)`.
fn folder_of(items: &[(&str, &str)]) -> Value {
    let mut root = folder("root");
    root["items"] = items
        .iter()
        .map(|(namespace, id)| {
            json!({ "_type": "OBJECT_REF", "namespace": namespace,
                "type": "VERSIONED_COMPOSITION",
                "id": { "_type": "HIER_OBJECT_ID", "value": id } })
        })
        .collect();
    root
}

#[tokio::test]
async fn a_reference_to_an_object_of_no_ehr_or_another_is_accepted_and_read_back() {
    let (_db, svc) = service().await;
    let (ehr, other) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let elsewhere = svc
        .create_composition(other, uv(&composition("elsewhere"), "249", None))
        .await
        .expect("the other EHR's composition")
        .vo_id
        .to_string();
    let named = folder_of(&[
        ("local", NOWHERE),
        (DEFAULT_SYSTEM_ID, NOWHERE),
        ("unknown", NOWHERE),
        ("local", &elsewhere),
    ]);
    let created = svc
        .create_directory(ehr, uv(&named, "249", None))
        .await
        .expect("POST /directory");
    svc.update_directory(ehr, uv(&named, "251", Some(&created.uid)))
        .await
        .expect("PUT /directory");
    let set = json!({
        "audit": commit_audit("249", "creation", "tester"),
        "versions": [{ "lifecycle_state": lifecycle("532"), "data": named,
            "commit_audit": commit_audit("249", "creation", "tester") }]
    });
    Box::pin(svc.create_ehr_contribution(ehr, set))
        .await
        .expect("a CONTRIBUTION");
    let read = svc
        .get_directory_at_time(ehr, None, None)
        .await
        .expect("the directory");
    assert_eq!(read.body["items"], named["items"], "as written");

    for (query, found) in [
        (
            "SELECT c/uid/value FROM EHR e CONTAINS FOLDER f CONTAINS COMPOSITION c",
            0,
        ),
        (
            "SELECT f/uid/value FROM EHR e CONTAINS FOLDER f NOT CONTAINS COMPOSITION c",
            2,
        ),
    ] {
        let answer = svc
            .execute_aql(query, None, &AqlQueryRequest::default())
            .await
            .expect("the query")
            .result_set
            .to_value()
            .expect("a RESULT_SET");
        let rows = answer["rows"].as_array().expect("rows").len();
        assert_eq!(rows, found, "{query}");
    }
}

/// The `If-Match` precondition is judged before the content checks (RFC 9110
/// §13.2.2 evaluates preconditions before processing the request content), so
/// an update naming a superseded version answers the precondition failure even
/// when its FOLDER would also be refused.
#[tokio::test]
async fn a_stale_if_match_wins_over_a_content_refusal() {
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    let root = folder("root");
    let v1 = svc
        .create_directory(ehr, uv(&root, "249", None))
        .await
        .expect("directory_create");
    svc.update_directory(ehr, uv(&root, "251", Some(&v1.uid)))
        .await
        .expect("directory_update supersedes v1");
    let mut refused = root;
    refused["archetype_details"]["archetype_id"]["value"] = json!("openEHR-EHR-FOLDER.another.v1");
    let err = svc
        .update_directory(ehr, uv(&refused, "251", Some(&v1.uid)))
        .await
        .expect_err("a stale If-Match is refused");
    assert!(
        matches!(err, ServiceError::VersionConflict(_)),
        "the precondition failure (→ 412) precedes the content refusal, got {err:?}"
    );
}
