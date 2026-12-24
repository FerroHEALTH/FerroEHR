// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The directory read at a time answers the hierarchy that was the EHR's
//! directory then (#8242): ITS-REST 1.1.0 `directory_get_at_time`, "retrieves
//! the version extant at specified time". A directory created after a deletion
//! is another `VERSIONED_FOLDER`, so the read spans every hierarchy the EHR
//! ever had. The instants are the server's own commit times.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::response::ResourceMeta;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::fixtures::{commit_audit, deleting, folder, lifecycle, uv};

/// When the version `meta` names was committed.
fn committed(meta: &ResourceMeta) -> Timestamp {
    meta.last_modified.expect("a commit time")
}

/// The directory of `ehr` in force at `at`: its name, `None` for a deleted
/// one.
async fn name_at(
    svc: &FerroEhrService,
    ehr: EhrId,
    at: Timestamp,
) -> Result<Option<String>, ServiceError> {
    let read = Box::pin(svc.get_directory_at_time(ehr, Some(at.to_string()), None)).await?;
    Ok(read
        .body
        .pointer("/name/value")
        .and_then(Value::as_str)
        .map(str::to_owned))
}

#[tokio::test]
async fn a_directory_deleted_and_created_again_reads_as_it_was_at_each_time() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let first = Box::pin(svc.create_directory(ehr, uv(&folder("first"), "249", None)))
        .await
        .expect("the first directory");
    let deleted =
        Box::pin(svc.delete_directory(ehr, deleting(Some(first.uid.parse().expect("ovid")))))
            .await
            .expect("the deletion")
            .meta
            .expect("its metadata");
    let second = Box::pin(svc.create_directory(ehr, uv(&folder("second"), "249", None)))
        .await
        .expect("the second directory");
    let instants = [committed(&first), committed(&deleted), committed(&second)];
    assert!(instants.is_sorted(), "{instants:?}");

    let mut names = Vec::new();
    for at in instants {
        names.push(name_at(&svc, ehr, at).await.expect("a directory then"));
    }
    assert_eq!(
        names,
        [Some("first".to_owned()), None, Some("second".to_owned())]
    );
    let before = committed(&first) - SignedDuration::from_micros(1);
    let refused = name_at(&svc, ehr, before)
        .await
        .expect_err("no directory before the first");
    assert!(matches!(refused, ServiceError::NotFound(..)), "{refused:?}");
}

#[tokio::test]
async fn a_hierarchy_that_takes_the_slot_over_is_not_the_directory_before_it_did() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let primary = Box::pin(svc.create_directory(ehr, uv(&folder("primary"), "249", None)))
        .await
        .expect("the directory");
    let mut secondary = folder("secondary");
    secondary["archetype_node_id"] = json!("openEHR-EHR-FOLDER.episodes.v1");
    secondary["archetype_details"]["archetype_id"]["value"] =
        json!("openEHR-EHR-FOLDER.episodes.v1");
    let contribution = json!({
        "audit": commit_audit("251", "modification", "tester"),
        "versions": [{
            "lifecycle_state": lifecycle("532"),
            "data": secondary,
            "commit_audit": commit_audit("249", "creation", "tester")
        }]
    });
    let added = Box::pin(svc.create_ehr_contribution(ehr, contribution))
        .await
        .expect("the second hierarchy");
    let both_live = committed(added.meta.as_ref().expect("its metadata"));
    let deleted =
        Box::pin(svc.delete_directory(ehr, deleting(Some(primary.uid.parse().expect("ovid")))))
            .await
            .expect("the deletion")
            .meta
            .expect("its metadata");

    assert_eq!(
        name_at(&svc, ehr, both_live).await.expect("a directory"),
        Some("primary".to_owned())
    );
    assert_eq!(
        name_at(&svc, ehr, committed(&deleted))
            .await
            .expect("a directory"),
        Some("secondary".to_owned())
    );
}
