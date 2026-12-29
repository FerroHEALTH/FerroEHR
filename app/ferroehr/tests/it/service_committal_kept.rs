// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A CONTRIBUTION states nothing of its commit that is dropped without a word
//! (#8244): what a member says of its audit, state and attestations is stored
//! or refused, and an incomplete `EHR_STATUS` opens no EHR that was closed. Each
//! case names the text it rests on.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::content::Content;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::version_update::WriteRequest;
use openehr_base::prelude::ObjectVersionId;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::fixtures::{
    attestation_by, commit_audit, composition, create_ehr, lifecycle, service, status_for_subject,
    status_naming, uid, uv,
};

/// The path of the `422` of `versions[0]` that the CONTRIBUTION of `member`
/// under an audit by `committer` is answered with.
async fn refused(svc: &FerroEhrService, ehr: EhrId, member: Value, committer: &str) -> String {
    let body = json!({
        "audit": commit_audit("251", "modification", committer),
        "versions": [member]
    });
    match Box::pin(svc.create_ehr_contribution(ehr, body))
        .await
        .map_err(ServiceError::flattened)
    {
        Err(ServiceError::Unprocessable { violation, .. }) => {
            violation.path().expect("the member it refuses").to_owned()
        }
        other => panic!("expected the 422 of the member, got {other:?}"),
    }
}

/// A composition of `ehr`, by its version uid.
async fn committed(svc: &FerroEhrService, ehr: EhrId) -> String {
    svc.create_composition(ehr, uv(&composition("c"), "249", None))
        .await
        .expect("the composition")
        .version_uid()
}

/// A `666|attestation|` member that attests `uid` by "reviewer".
fn attesting(uid: &str) -> Value {
    json!({
        "preceding_version_uid": { "value": uid },
        "lifecycle_state": lifecycle("532"),
        "commit_audit": commit_audit("666", "attestation", "reviewer"),
        "attestations": [attestation_by("reviewer", "authorised", false)]
    })
}

/// A plain `DV_TEXT`.
fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// RM common master06 §Contributions: a `666|attestation|` adds an attestation
/// to an existing version and commits none, so a signature or an audit of its
/// own has no place to be kept.
#[tokio::test]
async fn what_an_attesting_member_would_lose_is_refused() {
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    let version = committed(&svc, ehr).await;

    let mut signed = attesting(&version);
    signed["signature"] = json!("a signature");
    assert!(
        refused(&svc, ehr, signed, "clerk")
            .await
            .contains("signature")
    );

    let mut by_another = attesting(&version);
    by_another["commit_audit"] = commit_audit("666", "attestation", "someone else");
    let path = refused(&svc, ehr, by_another, "clerk").await;
    assert!(path.contains("commit_audit.committer"), "{path}");

    let mut described = attesting(&version);
    described["commit_audit"]["description"] = text("signed at the desk");
    described["attestations"][0]["description"] = text("signed on the ward");
    let path = refused(&svc, ehr, described, "clerk").await;
    assert!(path.contains("commit_audit.description"), "{path}");

    let mut elsewhere = attesting(&version);
    elsewhere["commit_audit"]["system_id"] = json!("desk.example.org");
    elsewhere["attestations"][0]["system_id"] = json!("ward.example.org");
    let path = refused(&svc, ehr, elsewhere, "clerk").await;
    assert!(path.contains("commit_audit.system_id"), "{path}");
}

/// What the CONTRIBUTION's audit or the attestation holds is kept: a clerk
/// commits what a reviewer attests, and the member's description goes to the
/// attestation that has none.
#[tokio::test]
async fn what_an_attesting_member_states_is_found_where_it_is_kept() {
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    let version = committed(&svc, ehr).await;
    let mut member = attesting(&version);
    member["commit_audit"] = commit_audit("666", "attestation", "clerk");
    member["commit_audit"]["description"] = text("signed at the desk");
    let created = Box::pin(svc.create_ehr_contribution(
        ehr,
        json!({
            "audit": commit_audit("666", "attestation", "clerk"),
            "versions": [member]
        }),
    ))
    .await
    .expect("the attestation commits");
    assert_eq!(created.body["audit"]["committer"]["name"], "clerk");
    let uid: ObjectVersionId = version.parse().expect("a version uid");
    let read = svc
        .composition_version_envelope(ehr, uid)
        .await
        .expect("the attested version");
    let attestation = &read.body["attestations"][0];
    assert_eq!(attestation["committer"]["name"], "reviewer");
    assert_eq!(attestation["description"]["value"], "signed at the desk");
}

/// `AUDIT_DETAILS.Change_type_valid` and `VERSION.Lifecycle_state_valid` name a
/// code of the openEHR terminology, and an attestation's change type is
/// `666|attestation|` (RM common master06 §Contributions). Nothing else is
/// replaced by them.
#[tokio::test]
async fn a_code_the_version_would_not_carry_is_refused() {
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    let member = || {
        json!({
            "lifecycle_state": lifecycle("532"),
            "commit_audit": commit_audit("249", "creation", "author"),
            "data": composition("c")
        })
    };
    let code = "/defining_code/code_string";
    let terminology = "/defining_code/terminology_id/value";
    for (coded, at, stated) in [
        ("/commit_audit/change_type", terminology, "SNOMED-CT"),
        ("/commit_audit/change_type", code, "creation"),
        ("/lifecycle_state", terminology, "local"),
        ("/lifecycle_state", code, "complete"),
    ] {
        let mut member = member();
        *member
            .pointer_mut(&format!("{coded}{at}"))
            .expect("the fixture states it") = json!(stated);
        let path = refused(&svc, ehr, member, "author").await;
        let attribute = coded.rsplit('/').next().expect("an attribute");
        assert!(path.contains(attribute), "{coded}{at}: {path}");
    }

    let mut attested = member();
    let mut attestation = attestation_by("author", "authorised", false);
    attestation["change_type"] = commit_audit("249", "creation", "author")["change_type"].clone();
    attested["attestations"] = json!([attestation]);
    let path = refused(&svc, ehr, attested, "author").await;
    assert!(path.contains("ATTESTATION.change_type"), "{path}");
}

/// The promoted flags of `ehr`: whether it is queryable and modifiable.
async fn flags(pool: &PgPool, ehr: EhrId) -> (bool, bool) {
    sqlx::query_as("SELECT is_queryable, is_modifiable FROM ehr WHERE id = $1")
        .bind(ehr)
        .fetch_one(pool)
        .await
        .expect("the EHR's row")
}

/// The CONTRIBUTION that commits `status` as the next version of the
/// `EHR_STATUS` in the state `state`.
async fn commit_status(svc: &FerroEhrService, ehr: EhrId, state: &str, status: &Value) {
    let current = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the current status")
        .body;
    Box::pin(svc.create_ehr_contribution(
        ehr,
        json!({
            "audit": commit_audit("251", "modification", "author"),
            "versions": [{
                "preceding_version_uid": { "value": uid(&current) },
                "lifecycle_state": lifecycle(state),
                "commit_audit": commit_audit("251", "modification", "author"),
                "data": status
            }]
        }),
    ))
    .await
    .expect("the status commits");
}

/// RM common master06 §Incomplete Content: in a `553|incomplete|` version
/// "mandatory attributes may be absent". A status that leaves a flag out states
/// nothing about it, so the EHR stays as closed as it was.
#[tokio::test]
async fn an_incomplete_status_leaves_the_flags_it_does_not_state() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = create_ehr(&svc).await;
    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the first status")
        .body;
    status.as_object_mut().expect("an object").remove("uid");
    status["is_queryable"] = json!(false);
    status["is_modifiable"] = json!(false);
    commit_status(&svc, ehr, "532", &status).await;
    assert_eq!(flags(&pool, ehr).await, (false, false));

    let mut draft = status.clone();
    let stated = draft.as_object_mut().expect("an object");
    stated.remove("is_queryable");
    stated.remove("is_modifiable");
    commit_status(&svc, ehr, "553", &draft).await;
    assert_eq!(flags(&pool, ehr).await, (false, false), "still closed");
    let refused = svc
        .create_composition(ehr, uv(&composition("c"), "249", None))
        .await;
    assert!(
        matches!(
            refused.map_err(ServiceError::flattened),
            Err(ServiceError::Conflict(_))
        ),
        "an EHR that is not modifiable takes no content"
    );

    draft["is_modifiable"] = json!(true);
    commit_status(&svc, ehr, "553", &draft).await;
    assert_eq!(
        flags(&pool, ehr).await,
        (false, true),
        "the stated one alone"
    );
}

/// The promoted subject of `ehr`, with the digest its care relationships are
/// matched by.
async fn subject_of(pool: &PgPool, ehr: EhrId) -> (Option<String>, Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT subject_id, subject_namespace, encode(subject_digest, 'hex') FROM ehr \
         WHERE id = $1",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the EHR's row")
}

/// Replaces the `EHR_STATUS` of `ehr` by `status` in the state `state`, as
/// `PUT …/ehr_status` does.
async fn put_status(svc: &FerroEhrService, ehr: EhrId, state: &str, status: &Value) {
    let mut request = WriteRequest::new(Content::Lacking(status.clone()));
    request.lifecycle_state = Some(state.to_owned());
    Box::pin(svc.replace_ehr_status_content(ehr, request))
        .await
        .expect("the status is replaced");
}

/// RM common master06 §Incomplete Content: a draft that states no subject says
/// less and takes nothing away. The EHR is still found by its subject, keeps the
/// digest its care relationships are matched by, and is the one EHR of that
/// subject, whichever door the draft came by. A subject that is stated without
/// an `external_ref` ends the reference.
#[tokio::test]
async fn a_draft_status_without_a_subject_leaves_the_patient() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    for by_contribution in [false, true] {
        let patient = uuid::Uuid::now_v7().to_string();
        let first = WriteRequest::new(Some(status_naming(&patient, "patients", "PERSON")));
        let (ehr, _) = Box::pin(svc.create_ehr_meta(first))
            .await
            .expect("the EHR of the patient");
        let commit = async |state: &str, status: &Value| {
            if by_contribution {
                commit_status(&svc, ehr, state, status).await;
            } else {
                put_status(&svc, ehr, state, status).await;
            }
        };
        let held = subject_of(&pool, ehr).await;
        assert_eq!(held.0.as_deref(), Some(patient.as_str()));
        assert!(held.2.is_some(), "the digest of the subject");

        let mut draft = status_for_subject(&patient);
        draft.as_object_mut().expect("an object").remove("subject");
        let mut half = status_for_subject(&patient);
        half["subject"]["external_ref"]
            .as_object_mut()
            .expect("a reference")
            .remove("id");
        for (state, status) in [("553", &draft), ("801", &draft), ("553", &half)] {
            commit(state, status).await;
            assert_eq!(subject_of(&pool, ehr).await, held, "{state}: {status}");
            let found = svc.ehr_id_for_subject(&patient, "patients").await;
            assert_eq!(found.expect("the lookup"), Some(ehr), "{state}: {status}");
            let second = WriteRequest::new(Some(status_naming(&patient, "patients", "PERSON")));
            let refused = Box::pin(svc.create_ehr_meta(second)).await;
            assert!(
                matches!(
                    refused.map_err(ServiceError::flattened),
                    Err(ServiceError::Conflict(_))
                ),
                "a second EHR of the patient"
            );
        }

        draft["subject"] = json!({ "_type": "PARTY_SELF" });
        commit("553", &draft).await;
        assert_eq!(subject_of(&pool, ehr).await, (None, None, None));
    }
}
