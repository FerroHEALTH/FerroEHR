// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access records of the parties a read served beside the one it
//! addressed, read from the audit store (#7240): a team's
//! `reverse_relationships` serves the source of the membership that names
//! it and reveals the subject of each care relationship under it, and each
//! party served gets one record, a subject without an EHR included (#7232).
//! One record per subject follows IHE BALP 1.1.4 §1:52.4.1.6 and EHDS Annex
//! II 3.2 (b) and (c); the reverse relationships are ITS-REST Release-1.1.0,
//! and the care relationships the draft access control package.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ferroehr::config::profile::SpecProfile;
use ferroehr::system_log::sender::start;
use http::StatusCode;

use crate::common::{self, BASE, EXT};
use crate::hospital::build::{audit, world};
use crate::hospital::world::{PATIENTS, World, addressed, call, care, day, replica, router, vo_of};

/// The parties the request `request_id` recorded as served, sorted, once
/// `expected` many have landed or ten seconds have passed.
async fn served_parties(world: &World, request_id: &str, expected: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut parties: Vec<String> = sqlx::query_scalar(
            "SELECT resource_id FROM audit.audit_event \
             WHERE request_id = $1 AND resource_class = 'demographic' \
               AND resource_id IS NOT NULL",
        )
        .bind(request_id)
        .fetch_all(&world.pool)
        .await
        .expect("read the audit store");
        if parties.len() >= expected || Instant::now() >= deadline {
            parties.sort();
            return parties;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Cardiology's `reverse_relationships` lists Dr. Jansen's membership, Eva's
/// ward stay and a care relationship of Noor, who has no EHR: the ADT system,
/// which writes the hospital's care relationships, reads all three, and the
/// audit store holds one record for Dr. Jansen as the membership's source
/// and one for Noor by her `PERSON`.
#[tokio::test]
async fn a_read_records_each_source_and_each_subject_without_an_ehr() {
    let world = Box::pin(world()).await;
    let noor = common::shipped_patient(&world.svc, (PATIENTS, "noor-login"), "Noor Bos").await;
    let team = &world.teams["Cardiology"];
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &format!("{EXT}/care_relationship?subject_id={noor}&subject_namespace=demographic"),
        None,
        Some(&addressed(care("ATND", &noor, team, (&day(0), None)))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let mut stable = world.config.clone();
    stable.spec_profile = SpecProfile::Stable;
    let (sender, _drain) = start(audit(), None, world.pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(replica(&stable, &world.pool, Some(sender)).await);
    let listed = call(
        &router(&stable, &svc).await,
        "client:adt",
        "GET",
        &format!("{BASE}/demographic/group/{team}"),
        Some("TREAT"),
        None,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert!(
        listed.body.contains(&vo_of(&created.etag())),
        "Noor's care relationship is listed"
    );
    let jansen = world.people["jansen"].person.clone();
    let mut expected = vec![jansen, noor];
    expected.sort();
    assert_eq!(
        served_parties(&world, &listed.request_id(), expected.len()).await,
        expected,
        "one record for the membership's source and one for the subject without an EHR"
    );
}
