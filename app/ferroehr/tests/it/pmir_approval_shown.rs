// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An approval holds for what the administrator was shown, and for nothing that came after
//! it (#8867). PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: our own design.

use uuid::Uuid;

use crate::caller_facts::{care_of, day, interval, relate_as, team};
use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::{if_match, object};
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_apart::opens;
use crate::pmir_operator::{list, operator, retry};
use crate::pmir_person::{Patient, consumer, reopened};
use crate::pmir_refusals::{CLIENT, apply};
use crate::pmir_signed_in::worked_in;
use crate::pmir_waiting::{Held, Pair, waiting};
use crate::policy_fixtures::{CARE_PROVIDER, as_admin, care_provider, create};
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::approval::{Decided, Waiting};
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::committer::with_committer;

/// The one thing that waits, as it is printed for the administrator.
pub(crate) async fn shown(svc: &FerroEhrService) -> Waiting {
    let listed = with_committer(Some(operator()), svc.pmir_refused())
        .await
        .expect("the list reads");
    let [one] = listed.waiting.as_slice() else {
        panic!("one thing waits");
    };
    one.clone()
}

/// The administrator approves `one` as it was shown to them.
pub(crate) async fn approve(svc: &FerroEhrService, one: &Waiting) -> Result<Decided, ServiceError> {
    with_committer(Some(operator()), svc.pmir_approve(one.id, &one.digest)).await
}

/// An administrator writes the `PERSON` of Ben with the record of `other` beside their own.
async fn declares_another(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    pair: &Pair,
    other: &Patient,
) {
    let (system, version): (String, i32) = sqlx::query_as(
        "SELECT creating_system_id, trunk_version FROM party.version WHERE vo_id = $1 \
         ORDER BY trunk_version DESC LIMIT 1",
    )
    .bind(pair.ben_person)
    .fetch_one(&db.pool())
    .await
    .expect("the version reads");
    let vo = VoId(pair.ben_person);
    let uid = format!("{vo}::{system}::{version}");
    let own = [&pair.ben.pseudonym, &other.pseudonym].map(|one| identifier(CLINICAL, one, "PI"));
    let body = patient("Ben", &[identifier(NATIONAL, "NAT-BEN", "NI")], &own);
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some("532".to_owned());
    write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
    as_admin(async {
        Box::pin(svc.party_update(
            PartyKind::Person,
            object(vo.to_string()),
            if_match(&uid),
            write,
        ))
        .await
    })
    .await
    .expect("the PERSON commits");
}

/// Somebody represents `subject` from now on.
pub(crate) async fn is_represented(db: &testkit::TestDb, subject: Uuid) {
    sqlx::query(
        "INSERT INTO party.binding_representation (representative_id, subject_id, validity, \
           relationship_id, basis_terminology, basis_code, provider_issuer, provider_id) \
         VALUES ($1, $2, '{[2020-01-01,)}', $3, 'urn:basis', 'LEGAL', 'urn:x', '1')",
    )
    .bind(Uuid::now_v7())
    .bind(subject)
    .bind(Uuid::now_v7())
    .execute(&db.pool())
    .await
    .expect("the representation is written");
}

#[tokio::test]
async fn a_record_written_after_the_look_refuses_the_approval() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = shown(&svc).await;
    let other = Patient::registered(&svc).await;
    declares_another(&db, &svc, &pair, &other).await;

    let decided = approve(&svc, &one).await.expect("the store answers");

    let Decided::Changed(now) = decided else {
        panic!("a record was added");
    };
    assert_eq!((now.id, now.ehr_ids.len()), (one.id, 2), "both are shown");
    assert_ne!(now.digest, one.digest);
    assert_eq!(apply(&svc).await, None, "nothing is approved");
    assert_eq!(opens(&svc, "NAT-EVA").await, [pair.eva.ehr], "Eva's own");
    assert_eq!(waiting(&db).await, 1, "it waits on");
}

#[tokio::test]
async fn a_representative_written_after_the_approval_has_the_merge_wait_on() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = shown(&svc).await;
    let first = stored(approve(&svc, &one).await);
    is_represented(&db, pair.eva_person).await;

    let applied = apply(&svc).await;

    let outdated = Applied::Refused(first.clone(), Refusal::ApprovalOutdated);
    assert_eq!(applied, Some(outdated.clone()));
    pair.assert_apart(&db, &svc).await;
    assert_eq!(waiting(&db).await, 1, "it waits on");

    retry(&svc, &first).await.expect("a retry is taken");
    assert_eq!(
        apply(&svc).await,
        Some(outdated),
        "a retry approves nothing"
    );

    let now = shown(&svc).await;
    let survivor = now.survivor.as_ref().expect("the survivor");
    assert_eq!(survivor.represented_by.len(), 1, "the new state is shown");
    let second = stored(approve(&svc, &now).await);
    assert!(list(&svc).await.is_empty(), "the first approval made way");
    assert_eq!(apply(&svc).await, Some(Applied::Applied(second)));
    pair.assert_merged(&db, &svc).await;
}

/// The message of an approval that is stored.
fn stored(decided: Result<Decided, ServiceError>) -> String {
    match decided {
        Ok(Decided::Approved(approved)) => approved.message_id,
        other => panic!("it stands as it was shown: {other:?}"),
    }
}

#[tokio::test]
async fn another_digest_than_the_one_shown_approves_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = shown(&svc).await;
    assert_eq!(
        shown(&svc).await.digest,
        one.digest,
        "one state, one digest"
    );
    let other = Waiting {
        digest: "0000000000000000".to_owned(),
        ..one.clone()
    };

    let decided = approve(&svc, &other).await.expect("the store answers");

    assert_eq!(decided, Decided::Changed(Box::new(one)));
    assert_eq!(apply(&svc).await, None, "nothing is approved");
    pair.assert_apart(&db, &svc).await;
}

#[tokio::test]
async fn a_number_that_came_after_the_look_refuses_the_approval() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = shown(&svc).await;
    let numbers = ["NAT-EVA", "NAT-NEW", "NAT-BEN"];
    worked_in(&svc, "number", &pair.merge(&numbers)).await;

    let decided = approve(&svc, &one).await.expect("the store answers");

    assert!(matches!(decided, Decided::Changed(_)), "{decided:?}");
    assert_eq!(waiting(&db).await, 1, "it waits on");
}

#[tokio::test]
async fn a_care_team_is_named_and_a_new_one_refuses_the_approval() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    care_provider(&svc, CARE_PROVIDER).await;
    let losing = in_care(&svc, pair.ben_person).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = shown(&svc).await;
    assert_eq!(one.patient.cared_for_by[0].party, losing);
    let told = one.after_approval.join("\n");
    assert!(told.contains(&format!("GROUP {losing}")), "{told}");
    let gaining = in_care(&svc, pair.eva_person).await;

    let decided = approve(&svc, &one).await.expect("the store answers");

    let Decided::Changed(now) = decided else {
        panic!("a care team came");
    };
    let told = now.after_approval.join("\n");
    assert!(told.contains(&format!("GROUP {gaining}")), "{told}");
    pair.assert_apart(&db, &svc).await;
}

/// A care team in whose care `person` is for a month from today.
async fn in_care(svc: &FerroEhrService, person: Uuid) -> Uuid {
    stays(svc, person, (0, 30)).await
}

/// A care team in whose care `person` is from and until a day counted from today.
async fn stays(svc: &FerroEhrService, person: Uuid, (from, until): (i64, i64)) -> Uuid {
    let (ward, _) = create(svc, PartyKind::Group, &team())
        .await
        .expect("the team commits");
    let stay = care_of(VoId(person), ward, &interval(&day(from), Some(&day(until))));
    relate_as(svc, CLIENT, &stay)
        .await
        .expect("the patient is admitted");
    ward.0
}

/// A merge that waits, whose merged patient was discharged five days ago, over a store whose
/// policy lets a care team read for fourteen days more: `writer` wrote that policy, and the
/// care team is the second of the two.
async fn discharged(
    db: &testkit::TestDb,
    svc: &FerroEhrService,
    writer: &FerroEhrService,
) -> (Pair, Uuid) {
    let pair = Pair::known(db, svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    care_provider(writer, CARE_PROVIDER).await;
    let team = stays(writer, pair.ben_person, (-20, -5)).await;
    crate::access_policy::create(writer, &crate::access_policy::policy(false)).await;
    (pair, team)
}

#[tokio::test]
async fn a_care_team_in_the_grace_of_the_policy_is_named_by_whoever_looks_first() {
    let db = testkit::db().await.expect("testkit database");
    let server = consumer(&db).await;
    let (_, team) = discharged(&db, &server, &server).await;
    let command_line = reopened(&db).await;

    let one = shown(&command_line).await;

    let named: Vec<Uuid> = one
        .patient
        .cared_for_by
        .iter()
        .map(|one| one.party)
        .collect();
    assert_eq!(named, [team], "the team still reads");
    assert_eq!(one.digest, shown(&server).await.digest, "one digest");
}

#[tokio::test]
async fn an_approval_from_the_command_line_is_worked_in_by_the_server() {
    let db = testkit::db().await.expect("testkit database");
    let server = consumer(&db).await;
    let (pair, _) = discharged(&db, &server, &server).await;
    let command_line = reopened(&db).await;
    let one = shown(&command_line).await;
    let message = stored(approve(&command_line, &one).await);

    assert_eq!(apply(&server).await, Some(Applied::Applied(message)));
    pair.assert_merged(&db, &server).await;
}

#[tokio::test]
async fn an_approval_is_worked_in_by_a_server_that_held_an_older_policy() {
    let db = testkit::db().await.expect("testkit database");
    let server = consumer(&db).await;
    let elsewhere = reopened(&db).await;
    let (pair, _) = discharged(&db, &server, &elsewhere).await;
    let one = shown(&elsewhere).await;
    let message = stored(approve(&elsewhere, &one).await);

    assert_eq!(apply(&server).await, Some(Applied::Applied(message)));
    pair.assert_merged(&db, &server).await;
}
