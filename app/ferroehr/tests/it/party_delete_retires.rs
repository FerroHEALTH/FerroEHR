// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A logical party delete retires the relationships whose source the party
//! is (#7251): RM demographic `master02-demographic_package.adoc`
//! §Versioning Semantics makes them part of the party's data, so each is
//! deleted in the delete's CONTRIBUTION, under the delete's own authority,
//! and no fact of a deleted party remains. Our own design.

use uuid::Uuid;

use crate::care_writer_scope::{as_client, care_of, person, relate, replica, rostered, ward};
use crate::policy_fixtures::{
    CARE_PROVIDER, as_admin, capability, care_provider, care_writer, create, granted, provider_team,
};
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::response::ServiceResponse;
use ferroehr::service::version_update::WriteRequest;

/// The lifecycle state and CONTRIBUTION of the head of each relationship
/// whose source is `source`, and of `source`'s own head, last.
async fn heads(pool: &sqlx::PgPool, source: VoId) -> Vec<(String, Uuid)> {
    sqlx::query_as(
        "SELECT v.lifecycle_state, v.contribution_id FROM party.vo_head h \
         JOIN party.version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
              AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1 OR h.vo_id IN (SELECT vo_id FROM party.version \
               WHERE kind = 'PARTY_RELATIONSHIP' AND body::jsonb #>> '{source,id,value}' = $2) \
         ORDER BY h.vo_id = $1, h.vo_id",
    )
    .bind(source.0)
    .bind(source.to_string())
    .fetch_all(pool)
    .await
    .expect("the heads read")
}

#[tokio::test]
async fn a_party_delete_retires_its_relationships_with_no_grant_of_their_own() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (adt, _) = granted(&svc, "adt", &[care_writer()]).await;
    let (registry, _) = granted(&svc, "registry", &[capability("access_demographic", &[])]).await;
    let hospital = care_provider(&svc, CARE_PROVIDER).await;
    let (team, _) = provider_team(&svc, hospital, &ward("Cardiology")).await;
    let (patient, uid) = create(&svc, PartyKind::Person, &person("Mr E"))
        .await
        .expect("the patient commits");
    relate(&svc, ("adt", adt), &care_of(patient, team))
        .await
        .expect("the care relationship commits");
    relate(
        &svc,
        ("adt", adt),
        &rostered("", patient, team)["relationships"][0],
    )
    .await
    .expect("the membership commits");
    svc.grants().refresh().await.expect("the copy reads");
    assert_eq!(
        svc.grants()
            .under_care_of(patient.0)
            .await
            .expect("the care reads")
            .len(),
        1
    );

    as_client(&svc, ("registry", registry), async {
        Box::pin(svc.party_delete(
            PartyKind::Person,
            crate::fixtures::object(&uid),
            crate::fixtures::delete_precondition(&uid, None),
            WriteRequest::new(()),
        ))
        .await
    })
    .await
    .expect("a party delete needs no care writer's grant for its relationships");

    let held = heads(&db.pool(), patient).await;
    assert_eq!(held.len(), 3, "two relationships and the PERSON: {held:?}");
    assert!(held.iter().all(|(state, _)| state == "523"), "{held:?}");
    assert!(
        held.iter()
            .all(|(_, contribution)| *contribution == held[2].1),
        "one CONTRIBUTION: {held:?}"
    );
    svc.grants().refresh().await.expect("the copy reads");
    assert!(
        svc.grants()
            .under_care_of(patient.0)
            .await
            .expect("the care reads")
            .is_empty(),
        "no care fact of the deleted party"
    );
    assert!(
        svc.grants()
            .facts_of(patient.0, jiff::Timestamp::now())
            .care_teams()
            .is_empty(),
        "no membership fact of the deleted party"
    );
}

/// Commits a `PERSON` under the care of a team, with the care relationship
/// that names it as its source; its container and version uid.
async fn patient_under_care(svc: &FerroEhrService) -> (VoId, String) {
    let (adt, _) = granted(svc, "adt", &[care_writer()]).await;
    let hospital = care_provider(svc, CARE_PROVIDER).await;
    let (team, _) = provider_team(svc, hospital, &ward("Cardiology")).await;
    let (patient, uid) = create(svc, PartyKind::Person, &person("Mr E"))
        .await
        .expect("the patient commits");
    relate(svc, ("adt", adt), &care_of(patient, team))
        .await
        .expect("the care relationship commits");
    (patient, uid)
}

/// Deletes the `PERSON` at its version `uid` as an administrator.
async fn delete_person(svc: &FerroEhrService, uid: &str) -> Result<ServiceResponse, ServiceError> {
    as_admin(async {
        Box::pin(svc.party_delete(
            PartyKind::Person,
            crate::fixtures::object(uid),
            crate::fixtures::delete_precondition(uid, None),
            WriteRequest::new(()),
        ))
        .await
    })
    .await
}

/// ITS-REST `responses/409_PERSON_with_uid_based_id.yaml`: a delete that
/// names a version other than the latest is refused, and none of the set is
/// deleted.
#[tokio::test]
async fn a_stale_delete_of_a_party_with_relationships_deletes_none_of_them() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (patient, first) = patient_under_care(&svc).await;
    let mut write = WriteRequest::new(crate::typed_body::typed(&person("Mr F")));
    write.lifecycle_state = Some("532".to_owned());
    as_admin(async {
        Box::pin(svc.party_update(
            PartyKind::Person,
            patient,
            crate::fixtures::if_match(&first),
            write,
        ))
        .await
    })
    .await
    .expect("the patient's second version commits");

    let refused = delete_person(&svc, &first)
        .await
        .expect_err("a delete of the first version");

    assert!(
        matches!(refused, ServiceError::VersionConflict(_)),
        "{refused:?}"
    );
    let held = heads(&db.pool(), patient).await;
    assert_eq!(held.len(), 2, "the relationship and the PERSON: {held:?}");
    assert!(held.iter().all(|(state, _)| state == "532"), "{held:?}");
}

/// ITS-REST `responses/400_already_deleted.yaml`.
#[tokio::test]
async fn a_second_delete_of_a_party_is_refused_as_already_deleted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (_, uid) = patient_under_care(&svc).await;
    delete_person(&svc, &uid)
        .await
        .expect("the first delete commits");

    let refused = delete_person(&svc, &uid)
        .await
        .expect_err("a delete of a deleted party");

    assert!(
        matches!(refused, ServiceError::BadRequest(_)),
        "{refused:?}"
    );
}
