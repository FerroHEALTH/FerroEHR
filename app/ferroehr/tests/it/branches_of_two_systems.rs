// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two systems may each hold a branch version of one number (RM common master06
//! §Distributed Versioning), so a change to one of them is judged by the version it
//! follows and not by the other: who inserted it (EHDS Art. 5,
//! `docs/law/eu/ehds/text.html`) and whom it names as its composer.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::committer_binding::{ISSUER, KEY, bound, placeholder, professional, service};
use crate::extract_parties::{extract_of, item, received};
use crate::fixtures::{change_type, composition, lifecycle};
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::{DEFAULT_SYSTEM_ID, FerroEhrService};
use ferroehr::versioning::committer::{CommitterIdentity, with_committer};

/// Two other systems, one of an id before this server's and one after it.
const OTHERS: [&str; 2] = ["a.example", "z.example"];

/// The composition named `name` that `composer` composed.
fn composed(name: &str, composer: &Value) -> Value {
    let mut body = composition(name);
    body["composer"] = composer.clone();
    body
}

/// The composer of the name `name` alone.
fn doctor(name: &str) -> Value {
    json!({ "_type": "PARTY_IDENTIFIED", "name": name })
}

/// Imports `data` into `ehr` as the version `tail` of the composition `vo`, as
/// `identity`.
async fn import(
    (svc, ehr): (&FerroEhrService, EhrId),
    identity: Option<CommitterIdentity>,
    (vo, tail): (Uuid, &str),
    data: &Value,
) {
    let mut version = received(vo, 1, data);
    version["uid"]["value"] = json!(format!("{vo}::{tail}"));
    let extract = extract_of(&[item("X_VERSIONED_COMPOSITION", vo, &[version])]);
    let run = Box::pin(svc.import_ehr_extract(ehr, extract, &Unscoped));
    with_committer(identity, run)
        .await
        .unwrap_or_else(|error| panic!("the import of {tail}: {error:?}"));
}

/// Changes the version `tail` of the composition `vo` to `data`, as `identity`
/// under the committer `committer`.
async fn modify(
    (svc, ehr): (&FerroEhrService, EhrId),
    (identity, committer): (Option<CommitterIdentity>, &Value),
    (vo, tail): (Uuid, &str),
    data: &Value,
) -> Result<(), ServiceError> {
    let audit =
        json!({ "change_type": change_type("251", "modification"), "committer": committer });
    let body = json!({ "audit": audit, "versions": [{
        "data": data, "lifecycle_state": lifecycle("532"), "commit_audit": audit,
        "preceding_version_uid": { "_type": "OBJECT_VERSION_ID", "value": format!("{vo}::{tail}") }
    }] });
    let run = Box::pin(svc.ehr_contribution_commit(ehr, body, false, &Unscoped));
    with_committer(identity, run)
        .await
        .map(drop)
        .map_err(ServiceError::flattened)
}

/// Asserts that `answer` is the `403` that says `told`.
fn assert_refused(answer: &Result<(), ServiceError>, told: &str, what: &str) {
    match answer {
        Err(ServiceError::Forbidden(refusal)) => {
            assert!(refusal.message.contains(told), "{what}: {refusal}");
        }
        other => panic!("{what}: expected 403, got {other:?}"),
    }
}

/// The credential of the record's own person.
fn person() -> CommitterIdentity {
    CommitterIdentity {
        subject: "jane".to_owned(),
        id_type: "oauth2",
        issuer: Some(ISSUER.to_owned()),
        local_issuer: DEFAULT_SYSTEM_ID.into(),
        client: None,
        person: true,
        party: None,
        representative: false,
        bound: None,
        system: false,
        agent: None,
        external: None,
    }
}

/// A person changes the branch version they inserted, and not the one of the same
/// number that somebody else brought in from another system.
#[tokio::test]
async fn a_person_changes_their_own_branch_version_alone() {
    let (_db, svc, ehr) = service().await;
    let at = (&svc, ehr);
    let themselves = json!({ "_type": "PARTY_SELF" });
    let own = composed("mine", &themselves);
    for other in OTHERS {
        let vo = Uuid::now_v7();
        let (copy, here, there) = (
            format!("{other}::1"),
            format!("{DEFAULT_SYSTEM_ID}::1.1.1"),
            format!("{other}::1.1.1"),
        );
        import(at, Some(person()), (vo, &copy), &own).await;
        modify(at, (Some(person()), &themselves), (vo, &copy), &own)
            .await
            .expect("the copy they brought in themselves");
        import(
            at,
            None,
            (vo, &there),
            &composed("theirs", &doctor("Dr There")),
        )
        .await;

        let answer = modify(at, (Some(person()), &themselves), (vo, &there), &own).await;
        assert_refused(&answer, "EHDS Art. 5", &format!("the version of {other}"));
        modify(at, (Some(person()), &themselves), (vo, &here), &own)
            .await
            .unwrap_or_else(|error| panic!("their own beside that of {other}: {error:?}"));
    }
}

/// A professional who changes a branch version keeps the composer of that version,
/// and may not state the one of the other system's version as unchanged.
#[tokio::test]
async fn a_correction_keeps_the_composer_of_the_branch_it_follows() {
    let (_db, svc, ehr) = service().await;
    let at = (&svc, ehr);
    professional(&svc, "Dr Jane Roe", KEY).await;
    let jane = bound(&svc, "sub-a", KEY).await;
    let caller = placeholder(ISSUER, "sub-a");
    let (first, here, there) = (doctor("Dr First"), doctor("Dr Here"), doctor("Dr There"));
    for other in OTHERS {
        let vo = Uuid::now_v7();
        let copy = format!("{other}::1");
        import(at, None, (vo, &copy), &composed("first", &first)).await;
        modify(
            at,
            (None, &doctor("Tester")),
            (vo, &copy),
            &composed("changed here", &here),
        )
        .await
        .expect("a change made here");
        let elsewhere = format!("{other}::1.1.1");
        import(
            at,
            None,
            (vo, &elsewhere),
            &composed("changed there", &there),
        )
        .await;

        for (tail, stated, kept) in [
            (elsewhere, &here, &there),
            (format!("{DEFAULT_SYSTEM_ID}::1.1.1"), &there, &here),
        ] {
            let of = async |composer: &Value| {
                let body = composed("corrected", composer);
                modify(at, (Some(jane.clone()), &caller), (vo, &tail), &body).await
            };
            assert_refused(&of(stated).await, "COMPOSITION.composer", &tail);
            of(kept)
                .await
                .unwrap_or_else(|error| panic!("{tail} keeps its composer: {error:?}"));
        }
    }
}

/// A resolved CONTRIBUTION shows the version it committed, and not the other
/// system's of the same number (RM common master06 §Contributions).
#[tokio::test]
async fn a_resolved_contribution_shows_the_version_it_committed() {
    let (db, svc, ehr) = service().await;
    let at = (&svc, ehr);
    for other in OTHERS {
        let vo = Uuid::now_v7();
        let copy = format!("{other}::1");
        import(at, None, (vo, &copy), &composition("first")).await;
        let tester = doctor("Tester");
        modify(at, (None, &tester), (vo, &copy), &composition("made here"))
            .await
            .expect("a change made here");
        let elsewhere = format!("{other}::1.1.1");
        import(at, None, (vo, &elsewhere), &composition("made there")).await;

        for (system, own, others) in [
            (DEFAULT_SYSTEM_ID, "made here", "made there"),
            (other, "made there", "made here"),
        ] {
            let contribution: Uuid = sqlx::query_scalar(
                "SELECT contribution_id FROM clinical.version \
                 WHERE vo_id = $1 AND creating_system_id = $2 AND branch_number = 1",
            )
            .bind(vo)
            .bind(system)
            .fetch_one(&db.pool())
            .await
            .expect("the CONTRIBUTION of the version");
            let resolved = svc
                .ehr_contribution(ehr, contribution, true)
                .await
                .expect("the resolved CONTRIBUTION")
                .body
                .to_string();
            assert!(resolved.contains(own), "{system}: {resolved}");
            assert!(!resolved.contains(others), "{system}: {resolved}");
        }
    }
}
