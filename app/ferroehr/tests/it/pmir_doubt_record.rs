// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What holds of a record while nobody knows which of two patients it is of (#8840):
//! it takes no new document, a restriction of either patient reaches it (GDPR Art. 18),
//! and an erased patient leaves no pseudonym behind (Art. 17). No openEHR spec governs
//! it: our own design.

use ihe_iti::pmir::server::notification::Notice;
use sqlx::PgPool;

use crate::fixtures::{composition, create_ehr_subject, record_notices, uv};
use crate::patient_index::NATIONAL;
use crate::pmir_doubt::{ASKED, Two};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{consumer, declared, expected, reopened};
use crate::pmir_refusals::{national, receive, trc};
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::telemetry::metrics::{OTHER_PATIENT_RESTRICTED, PMIR_RECORDS_IN_DOUBT};

/// The two, taken apart with the record under the doubtful pseudonym at neither.
pub(crate) async fn apart(svc: &FerroEhrService) -> Two {
    let two = Two::as_one(svc).await;
    receive(svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    applied(svc).await;
    two
}

/// The two, taken apart with the doubtful pseudonym still at the first, and the record of
/// the second one's own.
pub(crate) async fn asked_in_place(svc: &FerroEhrService) -> (Two, EhrId) {
    let two = Two::as_one(svc).await;
    receive(svc, "asked", &two.asked_in_place()).await;
    applied(svc).await;
    let subject = SubjectRef::person(&two.of_second, crate::ehr_index_ihe::CLINICAL);
    let own = create_ehr_subject(svc, &subject).await;
    svc.settle_records_in_doubt().await.expect("settled");
    (two, own)
}

/// Restricts the processing of the whole of `ehr`.
pub(crate) async fn restricts(svc: &FerroEhrService, ehr: EhrId) {
    svc.restrict_processing(ehr, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
}

/// Writes a new document into `ehr`; since when its answer says the record is in doubt.
pub(crate) async fn writes(
    svc: &FerroEhrService,
    ehr: EhrId,
) -> Result<Option<jiff::Timestamp>, ServiceError> {
    let body = composition("a new document");
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .map(|committed| committed.in_doubt_since)
}

/// Whether `ehr` is restricted.
pub(crate) async fn restricted(pool: &PgPool, ehr: EhrId) -> bool {
    sqlx::query_scalar("SELECT restricted_at IS NOT NULL FROM clinical.ehr WHERE id = $1")
        .bind(ehr)
        .fetch_one(pool)
        .await
        .expect("the EHR")
}

/// Erases the `PERSON` that declares `pseudonym`.
pub(crate) async fn erases(svc: &FerroEhrService, pool: &PgPool, pseudonym: &str) {
    let person: VoId = sqlx::query_scalar(
        "SELECT holder_id FROM party.binding_record_subject WHERE subject_id = $1",
    )
    .bind(pseudonym)
    .fetch_one(pool)
    .await
    .expect("the PERSON");
    svc.physical_party_delete(person).await.expect("erased");
}

/// How many rows of the register of the identity feed still hold `pseudonym`.
pub(crate) async fn kept(pool: &PgPool, pseudonym: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM party.pmir_identity i WHERE i.announced::text LIKE $1) \
              + (SELECT count(*) FROM party.pmir_question q WHERE q.value LIKE $1) \
              + (SELECT count(*) FROM clinical.record_doubt d WHERE d.value LIKE lower($1))",
    )
    .bind(format!("%{pseudonym}%"))
    .fetch_one(pool)
    .await
    .expect("the register")
}

#[tokio::test]
async fn a_record_in_doubt_takes_no_new_document_until_the_answer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;

    let refused = writes(&svc, two.ehr).await.expect_err("nobody knows whose");
    assert!(
        matches!(&refused, ServiceError::Conflict(why) if why.to_string().contains("which of two patients")),
        "{refused}"
    );

    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    let told = writes(&svc, two.ehr).await.expect("it is the second one's");
    assert_eq!(told, None, "nothing is in doubt any more");
}

#[tokio::test]
async fn the_patients_own_record_takes_a_new_document() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let own = create_ehr_subject(
        &svc,
        &SubjectRef::person(&two.of_first, crate::ehr_index_ihe::CLINICAL),
    )
    .await;

    let told = writes(&svc, own).await.expect("their own record");
    assert_eq!(told, None, "this document is theirs");
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [own]);
}

#[tokio::test]
async fn a_record_in_doubt_is_restricted_while_a_patient_it_can_be_of_is() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let subject = SubjectRef::person(&two.of_second, crate::ehr_index_ihe::CLINICAL);
    let own = create_ehr_subject(&svc, &subject).await;
    svc.settle_records_in_doubt().await.expect("settled");
    assert!(!restricted(&db.pool(), two.ehr).await);

    svc.restrict_processing(own, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    assert!(restricted(&db.pool(), two.ehr).await, "with the patient");

    svc.lift_restriction(own, None).await.expect("lifted");
    assert!(!restricted(&db.pool(), two.ehr).await, "and no longer");
}

#[tokio::test]
async fn a_followed_restriction_ends_with_the_answer_and_an_own_one_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let subject = SubjectRef::person(&two.of_first, crate::ehr_index_ihe::CLINICAL);
    let own = create_ehr_subject(&svc, &subject).await;
    svc.settle_records_in_doubt().await.expect("settled");
    svc.restrict_processing(own, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    assert!(restricted(&db.pool(), two.ehr).await);

    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;

    assert!(
        !restricted(&db.pool(), two.ehr).await,
        "it is the other one's"
    );
    assert!(restricted(&db.pool(), own).await, "whose own was asked for");
}

#[tokio::test]
async fn an_erased_patient_leaves_no_pseudonym_in_the_register() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    assert!(kept(&db.pool(), &two.of_first).await > 0);

    erases(&svc, &db.pool(), &two.of_first).await;
    assert_eq!(kept(&db.pool(), &two.of_first).await, 0);
}

/// The record can still be the other patient's, so it stays, and is listed once it
/// turns out to be the erased one's.
#[tokio::test]
async fn a_record_that_turns_out_to_be_an_erased_patients_is_still_to_erase() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    erases(&svc, &db.pool(), &two.of_second).await;
    let to_do = async || {
        let listed =
            serde_json::to_value(svc.pmir_refused().await.expect("the list")).expect("it writes");
        listed["records_in_doubt"][0]["to_do"].clone()
    };
    assert_eq!(to_do().await, "open");

    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    assert_eq!(to_do().await, "still-to-erase");

    svc.admin_ehr_delete(two.ehr).await.expect("erased");
    svc.settle_records_in_doubt().await.expect("settled");
    assert_eq!(kept(&db.pool(), &two.doubtful).await, 0);
}

/// Results of theirs may stand in the record nobody opens now, whatever the other
/// patient had restricted.
#[tokio::test]
async fn a_patient_is_told_of_the_doubt_while_the_other_ones_restriction_holds() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let mut own = Vec::new();
    for pseudonym in [&two.of_first, &two.of_second] {
        let subject = SubjectRef::person(pseudonym, crate::ehr_index_ihe::CLINICAL);
        own.push(create_ehr_subject(&svc, &subject).await);
    }
    svc.settle_records_in_doubt().await.expect("settled");
    let [first, second] = own[..] else {
        panic!("two records")
    };
    let before = record_notices(&svc, first).await.in_doubt_since;
    assert_eq!(before, Some(ASKED.parse().expect("an instant")));

    svc.restrict_processing(second, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    assert!(restricted(&db.pool(), two.ehr).await);
    assert_eq!(record_notices(&svc, first).await.in_doubt_since, before);
}

#[test]
fn an_alert_says_that_a_record_waits_for_a_person() {
    let alerts = include_str!("../../../../docker/observability/alerts.yml");
    for rule in [
        format!("expr: max({PMIR_RECORDS_IN_DOUBT}) > 0"),
        format!("expr: max({PMIR_RECORDS_IN_DOUBT}{{{OTHER_PATIENT_RESTRICTED}=\"true\"}}) > 0"),
    ] {
        assert!(alerts.contains(&rule), "{rule}");
    }
}

/// It is the first patient's current pseudonym, so all their results arrive under it.
#[tokio::test]
async fn a_record_its_patient_still_has_takes_a_new_document_and_says_that_it_is_in_doubt() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    let asked = Some(ASKED.parse().expect("an instant"));

    let told = writes(&svc, two.ehr).await.expect("the first one's record");
    assert_eq!(told, asked, "the answer says it");
    for ehr in [two.ehr, own] {
        assert_eq!(record_notices(&svc, ehr).await.in_doubt_since, asked);
    }
}

#[tokio::test]
async fn a_record_its_patient_still_has_stays_open_while_the_other_one_is_restricted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    let marked = async || {
        let listed =
            serde_json::to_value(svc.pmir_refused().await.expect("the list")).expect("it writes");
        listed["records_in_doubt"][0]["other_patient_restricted"].clone()
    };
    assert_eq!(marked().await, false);

    restricts(&svc, own).await;
    assert!(
        !restricted(&db.pool(), two.ehr).await,
        "the first one's care"
    );
    let told = record_notices(&svc, two.ehr).await.in_doubt_since;
    assert!(told.is_some(), "with the notice");
    assert_eq!(marked().await, true, "an operator sees it");
}

#[tokio::test]
async fn a_record_that_turns_out_to_be_a_restricted_patients_is_restricted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    restricts(&svc, own).await;

    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    assert!(restricted(&db.pool(), two.ehr).await, "with the answer");

    svc.lift_restriction(own, None).await.expect("lifted");
    assert!(!restricted(&db.pool(), two.ehr).await, "and no longer");
}

/// While the clinical store does not take the restriction, the answer waits.
#[tokio::test]
async fn an_answer_opens_no_record_before_the_restriction_of_its_patient_is_in_force() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    restricts(&svc, own).await;
    for statement in [
        "CREATE FUNCTION clinical.refuses() RETURNS trigger LANGUAGE plpgsql \
         AS $$ BEGIN RAISE EXCEPTION 'no'; END $$",
        "CREATE TRIGGER refuses BEFORE INSERT ON clinical.restriction \
         FOR EACH ROW EXECUTE FUNCTION clinical.refuses()",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("the store refuses");
    }

    receive(&svc, "answer", &two.the_seconds()).await;
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer waits");
    assert!(!trc(&svc, NATIONAL, "NAT-B").await.contains(&two.ehr));

    sqlx::query("DROP TRIGGER refuses ON clinical.restriction")
        .execute(&db.pool())
        .await
        .expect("it takes it again");
    applied(&svc).await;
    assert!(trc(&svc, NATIONAL, "NAT-B").await.contains(&two.ehr));
    assert!(restricted(&db.pool(), two.ehr).await);
}

/// The Registry deletes the patient `pix` with the number `number`.
async fn deletes(svc: &FerroEhrService, pix: &str, number: &str) {
    let gone = Notice::Deleted(Box::new(national(pix, &[number])));
    receive(svc, "deleted", &[gone]).await;
    applied(svc).await;
}

/// How many records wait for a person.
async fn waiting(svc: &FerroEhrService) -> usize {
    svc.pmir_refused()
        .await
        .expect("the list")
        .records_in_doubt
        .len()
}

/// The Registry says no last word on it, and the record stays the `PERSON`'s who has it.
#[tokio::test]
async fn a_question_ends_when_the_patient_who_has_the_record_is_deleted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    assert_eq!(waiting(&svc).await, 1);

    deletes(&svc, &two.first, "NAT-A").await;
    assert_eq!(waiting(&svc).await, 0);
    for ehr in [two.ehr, own] {
        assert_eq!(record_notices(&svc, ehr).await.in_doubt_since, None);
    }
    assert_eq!(
        declared(&db).await,
        expected(&[&[&two.doubtful], &[&two.of_second]])
    );
}

#[tokio::test]
async fn a_question_stays_when_the_other_patient_is_deleted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _) = asked_in_place(&svc).await;

    deletes(&svc, &two.second, "NAT-B").await;
    assert_eq!(waiting(&svc).await, 1);
    let told = record_notices(&svc, two.ehr).await.in_doubt_since;
    assert!(told.is_some(), "documents of the other one can stand in it");
}

/// The record at neither can still be theirs (GDPR Art. 18).
#[tokio::test]
async fn a_followed_restriction_stays_when_its_patient_is_deleted_at_the_registry() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    let subject = SubjectRef::person(&two.of_second, crate::ehr_index_ihe::CLINICAL);
    let own = create_ehr_subject(&svc, &subject).await;
    svc.settle_records_in_doubt().await.expect("settled");
    restricts(&svc, own).await;
    assert!(restricted(&db.pool(), two.ehr).await);

    deletes(&svc, &two.second, "NAT-B").await;
    assert!(restricted(&db.pool(), two.ehr).await);
}

/// `table` refuses each new or changed row `when` holds of, until [`takes_again`].
pub(crate) async fn refuses(pool: &PgPool, table: &str, when: &str) {
    for statement in [
        "CREATE FUNCTION clinical.refuses() RETURNS trigger LANGUAGE plpgsql \
         AS $$ BEGIN RAISE EXCEPTION 'no'; END $$"
            .to_owned(),
        format!(
            "CREATE TRIGGER refuses BEFORE INSERT OR UPDATE ON {table} \
             FOR EACH ROW WHEN ({when}) EXECUTE FUNCTION clinical.refuses()"
        ),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(pool)
            .await
            .expect("the store refuses");
    }
}

/// Every table takes its rows again.
pub(crate) async fn takes_again(pool: &PgPool) {
    sqlx::query("DROP FUNCTION clinical.refuses() CASCADE")
        .execute(pool)
        .await
        .expect("it takes them again");
}

/// The two apart, and the record of the second one's own, which is restricted.
async fn apart_and_restricted(svc: &FerroEhrService) -> Two {
    let two = apart(svc).await;
    let subject = SubjectRef::person(&two.of_second, crate::ehr_index_ihe::CLINICAL);
    let own = create_ehr_subject(svc, &subject).await;
    svc.settle_records_in_doubt().await.expect("settled");
    restricts(svc, own).await;
    two
}

/// The party store fails once the clinical store has the restriction, and the server
/// restarts there.
#[tokio::test]
async fn a_restriction_holds_when_the_answer_fails_behind_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    restricts(&svc, own).await;
    refuses(&db.pool(), "party.binding_record_subject", "true").await;
    receive(&svc, "answer", &two.the_seconds()).await;
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer waits");
    drop(svc);

    let svc = reopened(&db).await;
    for number in ["NAT-A", "NAT-B"] {
        assert!(!trc(&svc, NATIONAL, number).await.contains(&two.ehr));
    }
    assert!(restricted(&db.pool(), two.ehr).await, "it is in force");

    takes_again(&db.pool()).await;
    applied(&svc).await;
    assert!(trc(&svc, NATIONAL, "NAT-B").await.contains(&two.ehr));
    assert!(restricted(&db.pool(), two.ehr).await, "and stays");
}

/// It opens for nobody until the answer is worked in.
#[tokio::test]
async fn a_record_takes_no_new_document_while_its_answer_waits() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart(&svc).await;
    refuses(&db.pool(), "party.binding_record_subject", "true").await;
    receive(&svc, "answer", &two.the_seconds()).await;
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer waits");

    let refused = writes(&svc, two.ehr).await.expect_err("still closed");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused}");

    takes_again(&db.pool()).await;
    applied(&svc).await;
    writes(&svc, two.ehr).await.expect("it is the second one's");
}

/// The server stops between the answer in the party store and the word to the clinical one.
#[tokio::test]
async fn a_record_opened_by_an_answer_is_restricted_when_the_server_stops_there() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_and_restricted(&svc).await;
    refuses(
        &db.pool(),
        "clinical.record_doubt",
        "NEW.standing = 'answered'",
    )
    .await;
    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    drop(svc);

    let svc = reopened(&db).await;
    assert!(trc(&svc, NATIONAL, "NAT-B").await.contains(&two.ehr));
    assert!(
        restricted(&db.pool(), two.ehr).await,
        "before the next look"
    );

    takes_again(&db.pool()).await;
    svc.settle_records_in_doubt().await.expect("the next look");
    assert!(restricted(&db.pool(), two.ehr).await, "and after it");
}

#[tokio::test]
async fn a_restriction_lifted_after_the_answer_stays_lifted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = apart_and_restricted(&svc).await;
    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    assert!(restricted(&db.pool(), two.ehr).await);

    svc.lift_restriction(two.ehr, None).await.expect("lifted");
    svc.settle_records_in_doubt().await.expect("the next look");
    assert!(!restricted(&db.pool(), two.ehr).await);
}
