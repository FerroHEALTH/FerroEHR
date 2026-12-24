// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was written while two patients were merged, once the merge is undone
//! (#8332): the documents a person has to look at, what cannot be told and why,
//! and the decision that leaves one where it stands. PMIR 1.6.0 §2:3.93.4.1.3
//! leaves it to the Consumer: our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::undone::{Review, Side, State, Untold};
use ferroehr::versioning::committer::with_committer;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use uuid::Uuid;

use crate::fixtures::{composition, object, uv};
use crate::pmir_no_holder::{Known, announced, applied, known, receive_merge, receive_revert};
use crate::pmir_operator::operator;
use crate::pmir_refusals::{consumer, merged, national, receive};

/// Commits a document named `name` to `ehr`; its version.
async fn write(svc: &FerroEhrService, ehr: EhrId, name: &str) -> String {
    svc.create_composition(ehr, uv(&composition(name), "249", None))
        .await
        .expect("the composition commits")
        .version_uid()
}

/// Commits the next version of the document of `preceding` in `ehr`.
async fn revise(svc: &FerroEhrService, ehr: EhrId, preceding: &str) {
    svc.update_composition(
        ehr,
        object(preceding),
        uv(&composition("revised"), "251", Some(preceding)),
    )
    .await
    .expect("the revision commits");
}

/// The object of the version `uid`.
fn document(uid: &str) -> Uuid {
    object(uid).0
}

/// Merges `a` into `b`.
async fn merge(svc: &FerroEhrService, [a, b]: &[Known; 2]) {
    receive_merge(svc, a, b).await;
    applied(svc).await;
}

/// Undoes that merge.
async fn undo(svc: &FerroEhrService, [a, b]: &[Known; 2]) {
    receive_revert(svc, a, b).await;
    applied(svc).await;
}

/// The review of the one undone merge.
async fn review(svc: &FerroEhrService) -> Review {
    let listed = svc.undone_merges().await.expect("the list reads");
    let [one] = listed.undone_merges.as_slice() else {
        panic!("one merge is undone: {listed:?}");
    };
    svc.undone_merge(one.id).await.expect("the review reads")
}

/// Leaves `objects` where they stand, as the operator.
async fn leave(
    svc: &FerroEhrService,
    review: &Review,
    objects: &[Uuid],
    reason: &str,
) -> Result<Review, ServiceError> {
    Box::pin(with_committer(
        Some(operator()),
        svc.undone_merge_leave(review.merge.id, objects, reason),
    ))
    .await
}

#[tokio::test]
async fn every_document_written_meanwhile_is_named_and_decided_on() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let record = both[1].ehr;
    let before = write(&svc, record, "before").await;
    let untouched = write(&svc, record, "untouched").await;
    merge(&svc, &both).await;
    assert!(
        svc.undone_merges()
            .await
            .expect("the list reads")
            .undone_merges
            .is_empty(),
        "the merge stands"
    );
    let meanwhile = write(&svc, record, "meanwhile").await;
    revise(&svc, record, &before).await;
    undo(&svc, &both).await;
    write(&svc, record, "after").await;
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 1);

    let open = review(&svc).await;
    assert_eq!(open.state, State::Open);
    assert_eq!(open.cannot_tell, Vec::<Untold>::new());
    assert_eq!(open.records.len(), 2);
    assert!(open.records.iter().all(|r| r.access_log.contains("&from=")));
    let named: Vec<(Uuid, Side, bool)> = open
        .documents
        .iter()
        .map(|d| (d.object_id, d.record_of, d.mixed))
        .collect();
    assert_eq!(
        named,
        [
            (document(&meanwhile), Side::Survivor, false),
            (document(&before), Side::Survivor, true),
        ],
        "neither {untouched} nor the one after it"
    );
    assert_eq!(open.documents[0].versions[0].version_uid, meanwhile);
    assert!(open.documents[0].versions[0].committer.is_some());

    let first = leave(&svc, &open, &[document(&meanwhile)], "theirs")
        .await
        .expect("it is left");
    assert_eq!(first.state, State::Open, "one is undecided");
    let again = leave(&svc, &open, &[document(&meanwhile)], "theirs").await;
    assert!(matches!(again, Err(ServiceError::Conflict(_))), "{again:?}");
    let foreign = leave(&svc, &open, &[document(&untouched)], "theirs").await;
    assert!(matches!(foreign, Err(ServiceError::NotFound(_))));
    let early = leave(&svc, &open, &[], "nothing left").await;
    assert!(matches!(early, Err(ServiceError::Conflict(_))));
    let empty = leave(&svc, &open, &[document(&before)], " ").await;
    assert!(matches!(empty, Err(ServiceError::BadRequest(_))));
    svc.undone_merge_leave(open.merge.id, &[document(&before)], "theirs")
        .await
        .expect_err("a decision names its operator");

    let last = leave(&svc, &open, &[document(&before)], "the change is theirs")
        .await
        .expect("it is left");
    assert_eq!(last.state, State::Decided);
    assert_eq!(last.merge.review.as_deref(), Some("closed"));
    let decided = last.documents[1].decided.as_ref().expect("a decision");
    assert_eq!(decided.reason, "the change is theirs");
    assert_eq!(decided.by, operator().subject);
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 0);
}

#[tokio::test]
async fn a_merge_nobody_wrote_under_is_closed_by_itself() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    merge(&svc, &both).await;
    undo(&svc, &both).await;
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 0);
    let review = review(&svc).await;
    assert_eq!(review.state, State::NothingWritten);
    assert_eq!(review.merge.review.as_deref(), Some("closed"));
}

/// A patient without a `PERSON` has no record FerroEHR knows of: the review says
/// so, and stays open until a person closes it.
#[tokio::test]
async fn a_review_that_cannot_tell_says_why_and_a_person_closes_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let b = known(&svc, "B", "NAT-B").await;
    let a = Uuid::now_v7().to_string();
    let bind = [Notice::Updated(Box::new(national(&b.pix, &["NAT-B"])))];
    receive(&svc, "bind", &bind).await;
    applied(&svc).await;
    let merging = [
        Notice::Merged(Box::new(merged(&a, &b.pix))),
        Notice::Updated(Box::new(national(&b.pix, &["NAT-B"]))),
    ];
    receive(&svc, "merge", &merging).await;
    applied(&svc).await;
    let undoing = [
        Notice::Updated(Box::new(national(&b.pix, &["NAT-B"]))),
        Notice::Updated(Box::new(national(&a, &["NAT-A"]))),
    ];
    receive(&svc, "undo", &undoing).await;
    applied(&svc).await;
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 1);
    let open = review(&svc).await;
    assert_eq!(open.state, State::CannotTell);
    assert_eq!(open.cannot_tell, [Untold::MergedPatientUnknown]);
    let closed = leave(&svc, &open, &[], "looked up at the ward")
        .await
        .expect("it is closed");
    assert_eq!(closed.state, State::Decided);
    assert_eq!(closed.merge.review.as_deref(), Some("closed"));
    assert_eq!(
        closed.closed.map(|closed| closed.reason).as_deref(),
        Some("looked up at the ward")
    );
}

/// GDPR Art. 18: a record under a restriction of processing is not shown, and the
/// review says that it is not.
#[tokio::test]
async fn a_restricted_record_is_not_shown_and_said_so() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    merge(&svc, &both).await;
    write(&svc, both[1].ehr, "meanwhile").await;
    undo(&svc, &both).await;
    svc.restrict_processing(both[1].ehr, None, "gdpr-18-1-d", None)
        .await
        .expect("the restriction is recorded");
    let review = review(&svc).await;
    assert_eq!(review.state, State::CannotTell);
    assert_eq!(review.cannot_tell, [Untold::RecordNotShown]);
    assert!(review.documents.is_empty(), "{:?}", review.documents);
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 1);
    let closed = leave(&svc, &review, &[], "asked the privacy officer")
        .await
        .expect("it is closed");
    assert_eq!(closed.merge.review.as_deref(), Some("closed"));
}

/// What a connected system states of its data is shown, its subject masked.
#[tokio::test]
async fn a_document_from_another_system_names_it_and_its_subject() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    merge(&svc, &both).await;
    let mut body = composition("result");
    body["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "lab-1",
            "subject": { "_type": "PARTY_IDENTIFIED",
                "identifiers": [{ "_type": "DV_IDENTIFIER", "id": "ORDER-000123",
                                  "issuer": "lab-1" }] } } });
    svc.create_composition(both[1].ehr, uv(&body, "249", None))
        .await
        .expect("the result commits");
    undo(&svc, &both).await;
    let review = review(&svc).await;
    let version = &review.documents[0].versions[0];
    assert_eq!(version.originating_system_id.as_deref(), Some("lab-1"));
    let named = version.received_for.as_ref().expect("a subject");
    assert_eq!(named.id, "****0123");
    assert_eq!(named.namespace.as_deref(), Some("lab-1"));
}
