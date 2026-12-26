// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A care relationship ended today admits its carer no more, from the commit
//! on: its period closes on the day of the end and leaves that day out (draft
//! access control package, Care Relationships; #8028). One that began that
//! same day is left with a period of no day, which commits and admits nobody.
//! The day is the one in UTC the decision judges by. Our own design over that
//! package.

use serde_json::{Value, json};

use crate::care_writer_scope::{care_of, person, replica, ward};
use crate::fixtures::{if_match, written_vo};
use crate::policy_fixtures::{CARE_PROVIDER, as_admin, care_provider, create};
use ferroehr::access_eval::procedure::Policy;
use ferroehr::party_binding::grants::caller::CareTeam;
use ferroehr::party_binding::grants::caller::care_of::ProviderKey;
use ferroehr::party_binding::grants::caller::facts::CallerFacts;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;

/// The day of the end, in UTC.
const TODAY: &str = "2026-12-22";

/// The period from `lower` that runs past [`TODAY`], with the end a policy
/// without a default period asks for.
fn running(lower: &str) -> Value {
    json!({ "_type": "DV_INTERVAL",
        "lower": { "_type": "DV_DATE", "value": lower },
        "upper": { "_type": "DV_DATE", "value": "2027-06-01" },
        "lower_unbounded": false, "upper_unbounded": false,
        "lower_included": true, "upper_included": false })
}

/// The period from `lower` that ends on [`TODAY`] and leaves it out, as the
/// viewer writes an end.
fn ended(lower: &str) -> Value {
    json!({ "_type": "DV_INTERVAL",
        "lower": { "_type": "DV_DATE", "value": lower },
        "upper": { "_type": "DV_DATE", "value": TODAY },
        "lower_unbounded": false, "upper_unbounded": false,
        "lower_included": true, "upper_included": false })
}

/// How many patients a member of `team` cares for on [`TODAY`].
async fn cared(svc: &FerroEhrService, team: uuid::Uuid) -> usize {
    svc.grants().refresh().await.expect("the copy reads");
    let facts = CallerFacts::new(Vec::new(), vec![CareTeam::spanning(team, None, None)])
        .with_providers([ProviderKey::new(CARE_PROVIDER.0, CARE_PROVIDER.1)]);
    let principals = facts.principals();
    let day = TODAY.parse().expect("a date");
    svc.grants()
        .cared_for_by(&facts, &principals, day, &Policy::default())
        .await
        .expect("the census reads")
        .len()
}

/// Commits a relationship over `before`, then its end over `after`, and
/// compares whom the team cares for on [`TODAY`] before and after it.
async fn ends(before: &Value, after: &Value) {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    care_provider(&svc, CARE_PROVIDER).await;
    let (team, _) = create(&svc, PartyKind::Group, &ward("Cardiology"))
        .await
        .expect("the GROUP commits");
    let (patient, _) = create(&svc, PartyKind::Person, &person("Mr E"))
        .await
        .expect("the patient commits");
    let mut body = care_of(patient, team);
    body["time_validity"] = before.clone();
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some("532".to_owned());
    let created = as_admin(async { Box::pin(svc.party_relationship_create(write)).await })
        .await
        .expect("the relationship commits");
    let relationship = written_vo(&created);
    let version = created.meta.expect("a version").uid;
    assert_eq!(
        1,
        cared(&svc, team.0).await,
        "the team cares for the patient"
    );

    body["time_validity"] = after.clone();
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some("532".to_owned());
    write.preceding = Some(version.parse().expect("an OBJECT_VERSION_ID"));
    as_admin(async {
        Box::pin(svc.party_relationship_update(relationship, if_match(&version), write)).await
    })
    .await
    .expect("the end commits");
    assert_eq!(0, cared(&svc, team.0).await, "nobody is admitted on it");
}

#[tokio::test]
async fn a_relationship_ended_today_admits_nobody_from_the_commit_on() {
    Box::pin(ends(&running("2026-12-16"), &ended("2026-12-16"))).await;
}

#[tokio::test]
async fn a_relationship_that_began_today_and_ends_today_commits_and_admits_nobody() {
    Box::pin(ends(&running(TODAY), &ended(TODAY))).await;
}
