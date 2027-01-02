// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person sorts the documents of a record two patients can be of (#8847): each goes to
//! the patient it is about, a restriction of processing of either stays in force (GDPR
//! Art. 18), and the doubt ends once a record nobody can place is empty. No openEHR spec
//! governs it: our own design.

use openehr_base::prelude::ObjectVersionId;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::{composition, create_ehr_subject, record_notices, uv};
use crate::operator_acts::{drained, recording};
use crate::pmir_apart::unknown;
use crate::pmir_doubt::{ANSWERED, ASKED, Two};
use crate::pmir_doubt_record::{
    asked_in_place, erases, refuses, restricted, restricts, takes_again, writes,
};
use crate::pmir_no_holder::applied;
use crate::pmir_operator::operator;
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::receive;
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::{Sorted, SortedRecord};
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::committer::with_committer;

/// Who says whose a document is, by name and role.
pub(crate) const DECIDER: &str = "J. de Vries, data steward";

/// Writes a document into `ehr`; its version.
pub(crate) async fn document(svc: &FerroEhrService, ehr: EhrId) -> ObjectVersionId {
    let body = composition("a finding");
    let written = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("written");
    written.version_uid().parse().expect("a version id")
}

/// The object a version is of.
pub(crate) fn object(version: &ObjectVersionId) -> Uuid {
    let (object, _) = version.value().split_once("::").expect("three parts");
    object.parse().expect("a UUID")
}

/// Moves `objects` of `ehr` to the record `to`.
pub(crate) async fn moves(
    svc: &FerroEhrService,
    ehr: EhrId,
    objects: &[Uuid],
    to: Option<EhrId>,
) -> Result<SortedRecord, ServiceError> {
    moves_signed(svc, ehr, objects, to, false).await
}

/// [`moves`], with the word on a document somebody attested or signed.
pub(crate) async fn moves_signed(
    svc: &FerroEhrService,
    ehr: EhrId,
    objects: &[Uuid],
    to: Option<EhrId>,
    even_if_signed: bool,
) -> Result<SortedRecord, ServiceError> {
    let mut read = Vec::with_capacity(objects.len());
    for object in objects {
        read.push(latest(svc, ehr, *object).await);
    }
    moves_read(svc, ehr, &read, to, even_if_signed).await
}

/// The version of `object` whoever sorts `ehr` reads; one that does not stand there has none.
pub(crate) async fn latest(svc: &FerroEhrService, ehr: EhrId, object: Uuid) -> String {
    let read = Box::pin(svc.document_in_doubt(ehr, object)).await;
    read.ok()
        .and_then(|body| body["uid"]["value"].as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{object}::nowhere.example::1"))
}

/// Moves the documents of `ehr` whose `versions` were read to the record `to`.
pub(crate) async fn moves_read(
    svc: &FerroEhrService,
    ehr: EhrId,
    versions: &[String],
    to: Option<EhrId>,
    even_if_signed: bool,
) -> Result<SortedRecord, ServiceError> {
    let sorted = Sorted {
        versions,
        to: to.map(|to| to.0),
        reason: "of the other patient",
        even_if_from_a_system: false,
        decided_by: DECIDER,
        even_if_signed,
    };
    let work = svc.sort_record_in_doubt(ehr, sorted);
    Box::pin(with_committer(Some(operator()), work)).await
}

/// Says that no document stands in `ehr` any more.
pub(crate) async fn empties(
    svc: &FerroEhrService,
    ehr: EhrId,
) -> Result<SortedRecord, ServiceError> {
    let work = svc.record_in_doubt_is_empty(ehr, (DECIDER, "each is moved"));
    Box::pin(with_committer(Some(operator()), work)).await
}

/// The first document of `record` as it is now in the record it was moved to.
pub(crate) async fn moved(
    svc: &FerroEhrService,
    pool: &sqlx::PgPool,
    record: &SortedRecord,
    to: EhrId,
) -> VoId {
    let [document] = record.documents.as_slice() else {
        panic!("one document: {record:?}")
    };
    assert!(document.deleted, "it is deleted where it stood");
    let decided = document.decided.as_ref().expect("a move");
    assert_eq!(decided.to_ehr_id, Some(to.0), "the record it went to");
    let became = decided.moved_to.as_deref().expect("the copy");
    let became = VoId(object(&became.parse().expect("a version id")));
    if !restricted(pool, to).await {
        let read = svc
            .read_composition_raw(to, became, None)
            .await
            .expect("it is read there");
        let body = read.into_value_response().expect("a body").body;
        assert_eq!(body["name"]["value"], "a finding", "what it says");
    }
    became
}

/// Whether a clinician is refused the document `vo_id` of `ehr` for a restriction.
pub(crate) async fn withheld(svc: &FerroEhrService, ehr: EhrId, vo_id: VoId) -> bool {
    matches!(
        svc.read_composition_raw(ehr, vo_id, None).await,
        Err(ServiceError::Restricted(_))
    )
}

/// A document in the record of two patients, who are taken apart with the answer that
/// nobody can tell whose the record is, and the record of the second one's own.
pub(crate) async fn nobodys(svc: &FerroEhrService) -> (Two, Uuid, EhrId) {
    let two = Two::as_one(svc).await;
    let document = object(&document(svc, two.ehr).await);
    let own = nobody_can_tell(svc, &two).await;
    (two, document, own)
}

/// Takes the patients of `two` apart with the answer that nobody can tell whose the record
/// is; the record of the second one's own.
pub(crate) async fn nobody_can_tell(svc: &FerroEhrService, two: &Two) -> EhrId {
    receive(svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    applied(svc).await;
    let own = own_record(svc, &two.of_second).await;
    let neither = two.at_neither(Some(("neither", ANSWERED)));
    receive(svc, "neither", &neither).await;
    applied(svc).await;
    own
}

/// A new record under `pseudonym`.
pub(crate) async fn own_record(svc: &FerroEhrService, pseudonym: &str) -> EhrId {
    let own = create_ehr_subject(svc, &SubjectRef::person(pseudonym, CLINICAL)).await;
    svc.settle_records_in_doubt().await.expect("settled");
    own
}

/// Whether who opens `ehr` is told that it is in doubt.
pub(crate) async fn told(svc: &FerroEhrService, ehr: EhrId) -> bool {
    record_notices(svc, ehr).await.in_doubt_since.is_some()
}

#[tokio::test]
async fn a_document_goes_to_a_restricted_patient_and_stays_restricted() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    restricts(&svc, own).await;
    svc.settle_records_in_doubt().await.expect("settled");
    assert!(restricted(&db.pool(), two.ehr).await, "it follows");

    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("the restriction is no bar");
    let became = moved(&svc, &db.pool(), &record, own).await;
    assert!(withheld(&svc, own, became).await, "the copy");
    assert!(
        restricted(&db.pool(), own).await,
        "the patient's own stands"
    );

    empties(&svc, two.ehr).await.expect("it is empty");
    assert!(!restricted(&db.pool(), two.ehr).await, "it follows nobody");
    assert!(
        restrictions_of(&db.pool(), document).await > 0,
        "its earlier versions stay restricted"
    );
    svc.lift_restriction(own, None).await.expect("lifted");
    svc.settle_records_in_doubt().await.expect("settled");
    assert_eq!(
        restrictions_of(&db.pool(), document).await,
        0,
        "with theirs"
    );
}

/// How many restrictions in force name the document `object`.
pub(crate) async fn restrictions_of(pool: &sqlx::PgPool, object: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM clinical.restriction WHERE vo_id = $1 AND lifted_at IS NULL",
    )
    .bind(object)
    .fetch_one(pool)
    .await
    .expect("the register")
}

#[tokio::test]
async fn a_document_leaves_a_record_restricted_because_of_the_other_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let first = own_record(&svc, &two.of_first).await;
    restricts(&svc, own).await;
    svc.settle_records_in_doubt().await.expect("settled");

    let read = svc
        .document_in_doubt(two.ehr, document)
        .await
        .expect("whoever sorts it reads it");
    assert_eq!(read["name"]["value"], "a finding");
    let record = moves(&svc, two.ehr, &[document], Some(first))
        .await
        .expect("it is the first one's");
    let became = moved(&svc, &db.pool(), &record, first).await;
    assert!(!withheld(&svc, first, became).await, "nobody restricted it");
}

#[tokio::test]
async fn a_document_leaves_a_record_its_patient_still_has() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, own) = asked_in_place(&svc).await;
    let document = object(&document(&svc, two.ehr).await);
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved while the question is open");
    moved(&svc, &db.pool(), &record, own).await;
    writes(&svc, two.ehr).await.expect("their care goes on");
    let refused = empties(&svc, two.ehr).await.expect_err("a steward answers");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused}");
}

#[tokio::test]
async fn a_document_of_the_other_patient_leaves_the_record_after_the_answer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let document = object(&document(&svc, two.ehr).await);
    receive(&svc, "apart", &two.at_neither(Some(("open", ASKED)))).await;
    applied(&svc).await;
    receive(&svc, "answer", &two.the_seconds()).await;
    applied(&svc).await;
    let first = own_record(&svc, &two.of_first).await;

    let record = moves(&svc, two.ehr, &[document], Some(first))
        .await
        .expect("it was the first one's");
    moved(&svc, &db.pool(), &record, first).await;
}

#[tokio::test]
async fn a_record_nobody_can_place_is_in_doubt_until_it_is_empty() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let refused = empties(&svc, two.ehr).await.expect_err("one stands in it");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused}");
    assert!(told(&svc, own).await);

    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let record = empties(&svc, two.ehr).await.expect("it is empty");
    assert_eq!(record.to_do, None);
    assert!(!told(&svc, own).await, "nothing of theirs is missing");
    writes(&svc, two.ehr).await.expect("the refusal ended");
    let listed = svc.pmir_refused().await.expect("the list");
    assert!(listed.records_in_doubt.is_empty(), "{listed:?}");

    let again = two.at_neither(Some(("neither", ANSWERED)));
    receive(&svc, "again", &again).await;
    applied(&svc).await;
    assert!(
        !told(&svc, own).await,
        "the same answer opens nothing again"
    );
}

#[tokio::test]
async fn a_move_names_a_record_of_one_of_the_patients() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, _) = nobodys(&svc).await;
    let stranger = own_record(&svc, &unknown()).await;
    for to in [None, Some(stranger), Some(two.ehr)] {
        let refused = moves(&svc, two.ehr, &[document], to)
            .await
            .expect_err("not theirs");
        assert!(
            matches!(refused, ServiceError::BadRequest(_)),
            "{refused:?}"
        );
    }
    let refused = moves(&svc, stranger, &[document], Some(two.ehr))
        .await
        .expect_err("no pseudonym was in question for it");
    assert!(matches!(refused, ServiceError::NotFound(_)), "{refused:?}");
}

#[tokio::test]
async fn a_document_with_a_restriction_of_its_own_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    svc.restrict_processing(two.ehr, Some(VoId(document)), "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    let refused = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect_err("the copy would lose it");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
}

#[tokio::test]
async fn a_move_is_in_the_access_log_of_both_records() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, handle) = recording(consumer(&db).await, &pool).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    drained(svc, handle).await;
    for (ehr, action) in [(two.ehr, "D"), (own, "C")] {
        let named: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.access_trail \
              WHERE ehr_id = $1 AND action = $2 AND resource_id LIKE 'record-in-doubt:%'",
        )
        .bind(ehr.0.to_string())
        .bind(action)
        .fetch_one(&pool)
        .await
        .expect("the access trail reads");
        assert_eq!(named, 1, "{action}");
    }
}

#[tokio::test]
async fn an_erasure_says_that_a_record_in_doubt_can_hold_more() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (_, _, own) = nobodys(&svc).await;
    let stranger = own_record(&svc, &unknown()).await;
    let said = svc.admin_ehr_delete(stranger).await.expect("erased");
    assert_eq!(said, None);
    let said = svc.admin_ehr_delete(own).await.expect("erased");
    assert!(said.is_some(), "documents of theirs can stand in the other");
}

#[tokio::test]
async fn the_erasure_of_a_person_says_that_a_record_in_doubt_can_hold_more() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _, _) = nobodys(&svc).await;
    let person: VoId = sqlx::query_scalar(
        "SELECT holder_id FROM party.binding_record_subject WHERE subject_id = $1",
    )
    .bind(&two.of_second)
    .fetch_one(&db.pool())
    .await
    .expect("the PERSON");
    let erased = svc.physical_party_delete(person).await.expect("erased");
    assert!(erased.in_doubt);
}

/// The erasure of a patient no record is in doubt for says nothing.
#[tokio::test]
async fn an_erasure_of_another_patient_says_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let said = svc.admin_ehr_delete(two.ehr).await.expect("erased");
    assert_eq!(said, None);
    erases(&svc, &db.pool(), &two.doubtful).await;
}

#[tokio::test]
async fn a_change_and_a_deletion_say_that_the_record_is_in_doubt() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _) = asked_in_place(&svc).await;
    let first = document(&svc, two.ehr).await;
    let body = composition("a correction");
    let changed = svc
        .update_composition(
            two.ehr,
            VoId(object(&first)),
            uv(&body, "251", Some(first.value())),
        )
        .await
        .expect("changed");
    assert!(changed.in_doubt_since.is_some(), "the change");
    let changed = changed.version_uid().parse().expect("a version id");
    let deleted =
        Box::pin(svc.delete_composition(two.ehr, &changed, WriteRequest::new(()), &Unscoped))
            .await
            .expect("deleted");
    assert!(deleted.in_doubt_since.is_some(), "the deletion");
}

#[tokio::test]
async fn a_restriction_that_cannot_end_holds_up_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, _, own) = nobodys(&svc).await;
    restricts(&svc, own).await;
    svc.settle_records_in_doubt().await.expect("settled");
    refuses(
        &db.pool(),
        "clinical.restriction",
        "NEW.follows IS NOT NULL",
    )
    .await;
    svc.lift_restriction(own, None).await.expect("lifted");
    svc.settle_records_in_doubt()
        .await
        .expect("the feed and the start go on");
    assert!(restricted(&db.pool(), two.ehr).await, "the safe side");
    takes_again(&db.pool()).await;
    svc.settle_records_in_doubt().await.expect("the next look");
    assert!(!restricted(&db.pool(), two.ehr).await);
}

#[tokio::test]
async fn a_restriction_of_the_same_patient_raises_no_alert() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let asked = two.asked_in_place();
    let [_, second] = asked;
    let first = states(&two.first, &["NAT-A"], &[&two.doubtful, &two.of_first]);
    let first = crate::pmir_doubt::in_question(first, &two.doubtful, ("open", ASKED));
    receive(&svc, "asked", &[first, second]).await;
    applied(&svc).await;
    let other = own_record(&svc, &two.of_first).await;
    restricts(&svc, other).await;
    svc.settle_records_in_doubt().await.expect("settled");
    let listed = svc.pmir_refused().await.expect("the list");
    let [record] = listed.records_in_doubt.as_slice() else {
        panic!("one record: {listed:?}")
    };
    assert!(!record.other_patient_restricted, "their own restriction");
}
