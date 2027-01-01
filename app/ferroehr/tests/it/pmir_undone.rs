// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was written while two patients were merged, once the merge is undone
//! (#8332): the documents a person has to look at, what cannot be told and why,
//! and the decision that leaves one where it stands. PMIR 1.6.0 §2:3.93.4.1.3
//! leaves it to the Consumer: our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::undone::moving::{Barrier, Order};
use ferroehr::service::demographic::identity_feed::undone::{Review, Side, State, Untold};
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::committer::with_committer;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use uuid::Uuid;

use crate::erasure_reach::{KEPT_OF_AN_EHR, listed, naming};
use crate::fixtures::{composition, object, record_notices, uv};
use crate::pmir_no_holder::{Known, announced, applied, known, receive_merge, receive_revert};
use crate::pmir_operator::operator;
use crate::pmir_refusals::{consumer, merged, national, receive};

/// Commits a document named `name` to `ehr`; its version.
pub(crate) async fn write(svc: &FerroEhrService, ehr: EhrId, name: &str) -> String {
    svc.create_composition(ehr, uv(&composition(name), "249", None))
        .await
        .expect("the composition commits")
        .version_uid()
}

/// Commits the next version of the document of `preceding` in `ehr`.
pub(crate) async fn revise(svc: &FerroEhrService, ehr: EhrId, preceding: &str) {
    svc.update_composition(
        ehr,
        object(preceding),
        uv(&composition("revised"), "251", Some(preceding)),
    )
    .await
    .expect("the revision commits");
}

/// The object of the version `uid`.
pub(crate) fn document(uid: &str) -> Uuid {
    object(uid).0
}

/// Merges `a` into `b`.
pub(crate) async fn merge(svc: &FerroEhrService, [a, b]: &[Known; 2]) {
    receive_merge(svc, a, b).await;
    applied(svc).await;
}

/// Undoes that merge.
pub(crate) async fn undo(svc: &FerroEhrService, [a, b]: &[Known; 2]) {
    receive_revert(svc, a, b).await;
    applied(svc).await;
}

/// The review of the one undone merge.
pub(crate) async fn review(svc: &FerroEhrService) -> Review {
    let listed = svc.undone_merges().await.expect("the list reads");
    let [one] = listed.undone_merges.as_slice() else {
        panic!("one merge is undone: {listed:?}");
    };
    svc.undone_merge(one.id).await.expect("the review reads")
}

/// Leaves `objects` where they stand, as the operator.
pub(crate) async fn leave(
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
    assert!(
        open.records
            .iter()
            .all(|r| r.access_log.contains("l/time_recorded/value >= "))
    );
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

    svc.admin_ehr_delete(record)
        .await
        .expect("the EHR is deleted");
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.undone_merge_decision")
        .fetch_one(&db.pool())
        .await
        .expect("the decisions count");
    assert_eq!(kept, 0, "a deleted EHR keeps no decision");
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

/// Moves `objects` into the other patient's record, as the operator.
pub(crate) async fn relocate(
    svc: &FerroEhrService,
    review: &Review,
    objects: &[Uuid],
    even_if_from_a_system: bool,
) -> Result<Review, ServiceError> {
    let order = Order {
        objects,
        to: None,
        reason: "theirs",
        even_if_from_a_system,
    };
    Box::pin(with_committer(
        Some(operator()),
        svc.undone_merge_move(review.merge.id, order),
    ))
    .await
}

/// The descriptions of the commit audits of every composition in `ehr`, in commit
/// order, each with its change type.
async fn audits(db: &testkit::TestDb, ehr: EhrId) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT a.change_type, COALESCE(a.description ->> 'value', '') \
         FROM clinical.version v JOIN clinical.commit_audit a ON a.id = v.commit_audit_id \
         WHERE v.ehr_id = $1 AND v.kind = 'COMPOSITION' ORDER BY v.committed_at, v.sys_version",
    )
    .bind(ehr.0)
    .fetch_all(&db.pool())
    .await
    .expect("the audits read")
}

#[tokio::test]
async fn a_moved_document_stands_in_the_other_record_and_is_deleted_here() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let written = write(&svc, b.ehr, "of A").await;
    undo(&svc, &both).await;
    svc.undone_merges_open().await.expect("they are counted");
    for known in [a, b] {
        let told = record_notices(&svc, known.ehr).await;
        assert!(told.undone_merge_since.is_some(), "a reader is told");
    }

    let open = review(&svc).await;
    assert_eq!(open.documents[0].not_movable, None);
    let done = relocate(&svc, &open, &[document(&written)], false)
        .await
        .expect("it is moved");
    assert_eq!(done.state, State::Decided);
    let decided = done.documents[0].decided.as_ref().expect("a decision");
    assert_eq!(
        (decided.decision.as_str(), decided.unfinished),
        ("move", false)
    );
    assert_eq!(decided.to_ehr_id, Some(a.ehr.0));
    let moved = decided.moved_to.clone().expect("the new version");
    let body = svc
        .read_composition_raw(a.ehr, object(&moved), None)
        .await
        .expect("it reads there")
        .into_value_response()
        .expect("a body")
        .body;
    assert_eq!(body.pointer("/name/value"), Some(&json!("of A")));
    assert_eq!(body.pointer("/uid/value"), Some(&json!(moved)));
    assert_eq!(
        audits(&db, a.ehr).await,
        [(
            "249".to_owned(),
            format!("Moved after an undone merge from {written}. theirs")
        )]
    );
    let here = audits(&db, b.ehr).await;
    assert_eq!(
        here.last(),
        Some(&(
            "523".to_owned(),
            format!("Moved after an undone merge to {moved}. theirs")
        ))
    );
    for known in [a, b] {
        let told = record_notices(&svc, known.ehr).await;
        assert_eq!(told.undone_merge_since, None, "nothing waits any more");
    }
    let again = relocate(&svc, &open, &[document(&written)], false).await;
    assert!(matches!(again, Err(ServiceError::Conflict(_))), "{again:?}");
}

/// A finished move stays decided once the record it went to is erased, and one that
/// stopped half way is decided on again: its document still stands here.
#[tokio::test]
async fn a_move_into_an_erased_record_is_not_asked_about_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let written = write(&svc, b.ehr, "of A").await;
    undo(&svc, &both).await;
    let open = review(&svc).await;
    let done = relocate(&svc, &open, &[document(&written)], false)
        .await
        .expect("it is moved");
    assert_eq!(done.state, State::Decided);

    svc.admin_ehr_delete(a.ehr).await.expect("erased");
    let after = review(&svc).await;
    assert_eq!(after.state, State::Decided, "nobody is asked again");
    let decided = after.documents[0].decided.as_ref().expect("a decision");
    assert_eq!(decided.by, operator().subject, "who decided is kept");
    assert_eq!((decided.to_ehr_id, &decided.moved_to), (None, &None));
    assert!(!decided.unfinished);
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 0);
    let told = record_notices(&svc, b.ehr).await;
    assert_eq!(told.undone_merge_since, None, "nothing waits");
}

/// The erasure of the record a document was moved into takes its content out of the
/// record it was written in, whose history says so (#8693, GDPR Art. 17), in either storage tier.
#[tokio::test]
async fn an_erased_record_leaves_no_content_where_its_document_came_from() {
    Box::pin(erased_where_it_came_from(false)).await;
    Box::pin(erased_where_it_came_from(true)).await;
}

/// Moves a document of two versions, erases the record it went to, in the cold tier
/// when `archived`, and looks for what is left of it in the other one.
async fn erased_where_it_came_from(archived: bool) {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let written = write(&svc, b.ehr, "Written For The Other").await;
    revise(&svc, b.ehr, &written).await;
    undo(&svc, &both).await;
    let own = write(&svc, b.ehr, "Of This Patient").await;
    let open = review(&svc).await;
    let done = relocate(&svc, &open, &[document(&written)], false)
        .await
        .expect("it is moved");
    let decided = done
        .documents
        .iter()
        .find(|d| d.object_id == document(&written));
    let decided = decided.and_then(|d| d.decided.as_ref()).expect("decided");
    let moved = decided.moved_to.clone().expect("the new version");
    if archived {
        svc.archive_ehrs(&[b.ehr]).await.expect("archived");
    }
    svc.admin_ehr_delete(a.ehr).await.expect("erased");

    let texts = ["Written For The Other", "\"revised\""].map(ToOwned::to_owned);
    let left = naming(&db.pool(), "clinical", &texts).await;
    assert!(left.is_empty(), "the content is left in {left:?}");
    let left = naming(&db.pool(), "clinical", &[document(&moved).to_string()]).await;
    let kept = listed(KEPT_OF_AN_EHR);
    let more: Vec<_> = left.difference(&kept).collect();
    assert!(more.is_empty(), "the copy is named in {more:?}");
    let here = audits(&db, b.ehr).await;
    let erased = here
        .iter()
        .filter(|(change, told)| {
            change == "523" && told.starts_with("The content of this document was erased on 20")
        })
        .count();
    assert_eq!(erased, 3, "both versions and the deletion say so: {here:?}");
    let body = svc.read_composition_raw(b.ehr, object(&own), None).await;
    let body = body
        .expect("it reads")
        .into_value_response()
        .expect("a body");
    assert_eq!(
        body.body.pointer("/name/value"),
        Some(&json!("Of This Patient")),
        "this patient's own document stands"
    );
    assert_eq!(review(&svc).await.state, State::Decided, "nobody is asked");
}

/// RM integration, SPECRM-18: `development` writes no COMPOSITION whose
/// `GENERIC_ENTRY` holds an `ITEM_TREE`, so the move of a stored one is refused
/// before it begins, and a person can still leave it. `stable` moves it as it is.
#[tokio::test]
async fn a_document_of_the_released_generation_is_moved_by_stable_alone() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let mut written = Vec::new();
    for _ in 0..2 {
        let committed = crate::service_spec_profile::commit_released(&db.pool(), b.ehr).await;
        written.push(committed.version_uid());
    }
    undo(&svc, &both).await;
    let open = review(&svc).await;
    for listed in &open.documents {
        let barred = serde_json::to_value(&listed.not_movable).expect("it is JSON");
        assert_eq!(barred["because"], "of-another-release", "{barred}");
        let words = listed.what_to_do.expect("what to do about it");
        assert!(words.contains("in the form this server writes"), "{words}");
    }
    let refused = relocate(&svc, &open, &[document(&written[0])], false).await;
    let Err(ServiceError::Conflict(refusal)) = refused else {
        panic!("it is refused: {refused:?}");
    };
    for named in ["of-another-release", "RM 1.1.0", "`development`"] {
        assert!(
            refusal.message.contains(named),
            "{named}: {}",
            refusal.message
        );
    }
    assert!(audits(&db, a.ehr).await.is_empty(), "nothing is copied");
    leave(
        &svc,
        &open,
        &[document(&written[0])],
        "written there by hand",
    )
    .await
    .expect("it is left");

    let stable = svc.with_spec_profile(ferroehr::config::profile::SpecProfile::Stable);
    let shown = review(&stable).await;
    let waiting = shown
        .documents
        .iter()
        .find(|d| d.object_id == document(&written[1]))
        .expect("it is listed");
    assert_eq!(waiting.not_movable, None, "stable writes it");
    let done = relocate(&stable, &open, &[document(&written[1])], false)
        .await
        .expect("it is moved");
    let moved = done
        .documents
        .iter()
        .find_map(|d| d.decided.as_ref()?.moved_to.clone());
    let body = stable
        .read_composition_raw(a.ehr, object(moved.expect("the new version")), None)
        .await
        .expect("it reads there")
        .into_value_response()
        .expect("a body")
        .body;
    let sent = crate::service_spec_profile::released_only_composition();
    assert_eq!(body["content"], sent["content"]);
}

/// `stable` writes no document of RM 1.2.0, so the list bars it there too, and an
/// order of two that holds one moves neither.
#[tokio::test]
async fn an_order_with_a_later_document_moves_nothing_under_stable() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let of_both = write(&svc, b.ehr, "of A").await;
    let later = crate::service_spec_profile::development_only_composition();
    let later = svc
        .create_composition(b.ehr, uv(&later, "249", None))
        .await
        .expect("development writes it")
        .version_uid();
    undo(&svc, &both).await;

    let stable = svc.with_spec_profile(ferroehr::config::profile::SpecProfile::Stable);
    let open = review(&stable).await;
    let barred = |uid: &str| {
        let listed = open.documents.iter().find(|d| d.object_id == document(uid));
        serde_json::to_value(&listed.expect("it is listed").not_movable).expect("it is JSON")
    };
    assert_eq!(barred(&later)["because"], "of-another-release");
    assert_eq!(barred(&of_both), serde_json::Value::Null);
    let order = [document(&of_both), document(&later)];
    let refused = relocate(&stable, &open, &order, false).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    assert!(audits(&db, a.ehr).await.is_empty(), "nothing is copied");
}

/// GDPR Art. 18: the processing of one document is restricted by itself. The review
/// is shown all the same, the others can be moved and left, and that one is not moved.
#[tokio::test]
async fn a_restricted_document_closes_no_review() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let mut written = Vec::new();
    for name in ["restricted", "moved", "left"] {
        written.push(write(&svc, b.ehr, name).await);
    }
    undo(&svc, &both).await;
    svc.restrict_processing(b.ehr, Some(object(&written[0])), "gdpr-18-1-d", None)
        .await
        .expect("it is restricted");

    let stable = svc
        .clone()
        .with_spec_profile(ferroehr::config::profile::SpecProfile::Stable);
    for server in [&svc, &stable] {
        let open = review(server).await;
        assert_eq!(open.documents.len(), written.len());
        assert!(open.documents.iter().all(|d| d.not_movable.is_none()));
    }
    let open = review(&svc).await;
    let order = [document(&written[1]), document(&written[0])];
    let refused = relocate(&svc, &open, &order, false).await;
    assert!(
        matches!(refused, Err(ServiceError::Restricted(_))),
        "{refused:?}"
    );
    assert!(audits(&db, a.ehr).await.is_empty(), "nothing is copied");
    let after = review(&svc).await;
    assert!(after.documents.iter().all(|d| d.decided.is_none()));
    relocate(&svc, &open, &[document(&written[1])], false)
        .await
        .expect("another one is moved");
    leave(&svc, &open, &[document(&written[2])], "it is theirs")
        .await
        .expect("and another one is left");
    assert_eq!(audits(&db, a.ehr).await.len(), 1, "one copy");
}

/// A move that stopped after its copy is finished by the same decision, and makes
/// no second copy.
#[tokio::test]
async fn a_move_that_stopped_is_finished_without_a_second_copy() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let written = write(&svc, b.ehr, "of A").await;
    undo(&svc, &both).await;
    let open = review(&svc).await;
    relocate(&svc, &open, &[document(&written)], false)
        .await
        .expect("it is moved");
    sqlx::query(
        "UPDATE clinical.undone_merge_decision SET done_at = NULL, moved_to = NULL, \
         leased_until = NULL",
    )
    .execute(&db.pool())
    .await
    .expect("the server stopped before it kept what it did");
    let stopped = review(&svc).await;
    assert_eq!(stopped.state, State::Open);
    let decided = stopped.documents[0].decided.as_ref().expect("a decision");
    assert!(decided.unfinished);
    let finished = relocate(&svc, &stopped, &[document(&written)], false)
        .await
        .expect("it is finished");
    assert_eq!(finished.state, State::Decided);
    assert_eq!(audits(&db, a.ehr).await.len(), 1, "one copy");
    assert_eq!(audits(&db, b.ehr).await.len(), 2, "one deletion");
}

/// `stable` copied a document of its own release and stopped: `development`, which
/// writes no such copy, has only the deletion left to make and finishes the move.
#[tokio::test]
async fn a_move_stable_began_is_finished_under_development() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let written = crate::service_spec_profile::commit_released(&db.pool(), b.ehr)
        .await
        .version_uid();
    undo(&svc, &both).await;
    let stable = svc
        .clone()
        .with_spec_profile(ferroehr::config::profile::SpecProfile::Stable);
    let open = review(&stable).await;
    refuse_deletions(&db).await;
    relocate(&stable, &open, &[document(&written)], false)
        .await
        .expect_err("the move stops after its copy");
    allow_deletions(&db).await;

    let stopped = review(&svc).await;
    assert_eq!(stopped.documents[0].not_movable, None);
    let words = stopped.documents[0].what_to_do.expect("what to do");
    assert!(words.contains("the same decision again"), "{words}");
    let finished = relocate(&svc, &stopped, &[document(&written)], false)
        .await
        .expect("it is finished");
    assert_eq!(finished.state, State::Decided);
    assert_eq!(audits(&db, a.ehr).await.len(), 1, "one copy");
    assert_eq!(audits(&db, b.ehr).await.len(), 2, "one deletion");
}

/// Makes every deletion of a version fail.
pub(crate) async fn refuse_deletions(db: &testkit::TestDb) {
    for statement in [
        "CREATE FUNCTION clinical.test_no_deletion() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN RAISE EXCEPTION 'the server stops here'; END $$",
        "CREATE TRIGGER test_no_deletion BEFORE INSERT ON clinical.version FOR EACH ROW \
         WHEN (NEW.lifecycle_state = '523') EXECUTE FUNCTION clinical.test_no_deletion()",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("the deletion is made to fail");
    }
}

/// Undoes [`refuse_deletions`].
pub(crate) async fn allow_deletions(db: &testkit::TestDb) {
    sqlx::query("DROP TRIGGER test_no_deletion ON clinical.version")
        .execute(&db.pool())
        .await
        .expect("the deletion works again");
}

/// The copy stands and the deletion failed: the list says so and what to do, and the
/// same decision finishes it.
#[tokio::test]
async fn a_move_that_stopped_half_way_is_listed_as_unfinished() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let written = write(&svc, b.ehr, "of A").await;
    undo(&svc, &both).await;
    let open = review(&svc).await;
    refuse_deletions(&db).await;
    relocate(&svc, &open, &[document(&written)], false)
        .await
        .expect_err("the move stops after its copy");
    let stopped = review(&svc).await;
    assert_eq!(stopped.state, State::Open);
    let listed = &stopped.documents[0];
    assert!(listed.decided.as_ref().is_some_and(|d| d.unfinished));
    let words = listed.what_to_do.expect("what to do about it");
    assert!(words.contains("the same decision again"), "{words}");
    assert_eq!(audits(&db, a.ehr).await.len(), 1, "the copy stands");
    assert_eq!(
        audits(&db, b.ehr).await.len(),
        1,
        "and so does the one here"
    );

    allow_deletions(&db).await;
    let finished = relocate(&svc, &stopped, &[document(&written)], false)
        .await
        .expect("it is finished");
    assert_eq!(finished.state, State::Decided);
    assert_eq!(finished.documents[0].what_to_do, None);
    assert_eq!(audits(&db, a.ehr).await.len(), 1, "one copy");
    assert_eq!(audits(&db, b.ehr).await.len(), 2, "one deletion");
}

/// Deletes the version `uid` in `ehr` with an audit described by `description`.
pub(crate) async fn delete(svc: &FerroEhrService, ehr: EhrId, uid: &str, description: &str) {
    let mut request = WriteRequest::new(());
    request.audit = Some(
        openehr_its::json::from_canonical_value(&json!({
            "change_type": { "_type": "DV_CODED_TEXT", "value": "deleted",
                "defining_code": { "_type": "CODE_PHRASE", "code_string": "523",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } },
            "description": { "_type": "DV_TEXT", "value": description },
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "The laboratory" }
        }))
        .expect("an UPDATE_AUDIT"),
    );
    svc.delete_composition(ehr, &uid.parse().expect("a version id"), request, &Unscoped)
        .await
        .expect("it is deleted");
}

/// The system that wrote a document has moved it itself: nobody is asked about it
/// again, and the review closes by itself. An audit that names no version of the other
/// record is a deletion like any other.
#[tokio::test]
async fn a_document_its_own_system_moved_is_shown_as_moved() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let theirs = write(&svc, b.ehr, "of A").await;
    let claimed = write(&svc, b.ehr, "claimed").await;
    undo(&svc, &both).await;
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 1);

    let copy = write(&svc, a.ehr, "of A").await;
    let audit = format!("Moved after an undone merge to {copy}. It is theirs.");
    delete(&svc, b.ehr, &theirs, &audit).await;
    let nowhere = format!("Moved after an undone merge to {claimed}.");
    delete(&svc, b.ehr, &claimed, &nowhere).await;
    let open = review(&svc).await;
    let of = |uid: &str| {
        open.documents
            .iter()
            .find(|d| d.object_id == document(uid))
            .expect("it is listed")
    };
    assert_eq!(open.documents.len(), 2, "the copy asks for no decision");
    let moved = of(&theirs).decided.as_ref().expect("it is moved");
    assert_eq!(
        (
            moved.decision.as_str(),
            moved.reason.as_str(),
            moved.unfinished
        ),
        ("move", "It is theirs.", false)
    );
    assert_eq!(moved.moved_to.as_deref(), Some(copy.as_str()));
    assert_eq!(moved.to_ehr_id, Some(a.ehr.0));
    assert_eq!(of(&claimed).decided, None);
    assert_eq!(of(&claimed).not_movable, Some(Barrier::Deleted));
    assert_eq!(open.state, State::Open);

    leave(&svc, &open, &[document(&claimed)], "deleted in error")
        .await
        .expect("a person decides on it");
    assert_eq!(review(&svc).await.state, State::Decided);
}

/// A review shows who wrote what in two records, so each is recorded as read.
#[tokio::test]
async fn reading_a_review_is_recorded_for_both_records() {
    let db = testkit::db().await.expect("testkit database");
    let audit = ferroehr::system_log::config::AuditConfig {
        enabled: true,
        ..Default::default()
    };
    let (sender, handle) = ferroehr::system_log::sender::start(audit, None, db.pool())
        .await
        .expect("the audit sender");
    let svc = consumer(&db, true).await.with_audit(sender);
    let both = announced(&svc).await;
    merge(&svc, &both).await;
    write(&svc, both[1].ehr, "of A").await;
    undo(&svc, &both).await;
    review(&svc).await;
    drop(svc);
    handle.shutdown(std::time::Duration::from_secs(5)).await;
    let mut read: Vec<String> = sqlx::query_scalar(
        "SELECT ehr_id::text FROM audit.access_trail \
         WHERE action = 'R' AND resource_id = 'undone-merge:ehr-wide'",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the trail reads");
    read.sort();
    let mut records = both.map(|known| known.ehr.to_string());
    records.sort();
    assert_eq!(read, records);
}

/// The records are marked with the undoing itself, a start marks those of a store
/// of an earlier release, and a mark a decision left behind goes with the next
/// look, while that of another merge stays (#8421).
#[tokio::test]
async fn the_mark_of_a_record_follows_the_review() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    let told = async |ehr: EhrId| record_notices(&svc, ehr).await.undone_merge_since;
    merge(&svc, &both).await;
    write(&svc, b.ehr, "of A").await;
    assert_eq!(told(b.ehr).await, None, "the merge stands");
    undo(&svc, &both).await;
    let since = told(a.ehr).await;
    assert!(since.is_some(), "told before anybody looked into it");
    assert_eq!(told(b.ehr).await, since);

    let marks = "UPDATE clinical.ehr SET undone_merges = $1::jsonb WHERE id = $2";
    for ehr in [a.ehr, b.ehr] {
        sqlx::query(marks)
            .bind(None::<String>)
            .bind(ehr)
            .execute(&pool)
            .await
            .expect("a store of an earlier release");
    }
    assert_eq!(told(a.ehr).await, None);
    svc.mark_undone_merges()
        .await
        .expect("the start marks them");
    assert_eq!((told(a.ehr).await, told(b.ehr).await), (since, since));

    let open = review(&svc).await;
    let left: String =
        sqlx::query_scalar("SELECT undone_merges::text FROM clinical.ehr WHERE id = $1")
            .bind(a.ehr)
            .fetch_one(&pool)
            .await
            .expect("the mark reads");
    assert!(left.contains(&open.merge.id.to_string()), "{left}");
    let objects: Vec<Uuid> = open.documents.iter().map(|one| one.object_id).collect();
    leave(&svc, &open, &objects, "theirs")
        .await
        .expect("they stay");
    assert_eq!((told(a.ehr).await, told(b.ehr).await), (None, None));

    // The decided one, and one of a merge this party store does not hold.
    let unknown = format!("{{\"{}\": \"2026-01-01T00:00:00Z\", ", Uuid::now_v7());
    let both_left = left.replacen('{', &unknown, 1);
    sqlx::query(marks)
        .bind(Some(both_left))
        .bind(a.ehr)
        .execute(&pool)
        .await
        .expect("two marks are left behind");
    svc.undone_merges_open().await.expect("they are counted");
    assert_eq!(
        told(a.ehr).await,
        None,
        "nobody can decide on either, so neither is told"
    );
}

/// A system that moves the last document closes the review with no call here.
#[tokio::test]
async fn an_open_review_is_looked_into_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    merge(&svc, &both).await;
    let theirs = write(&svc, b.ehr, "of A").await;
    undo(&svc, &both).await;
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 1);
    let copy = write(&svc, a.ehr, "of A").await;
    let audit = format!("Moved after an undone merge to {copy}. It is theirs.");
    delete(&svc, b.ehr, &theirs, &audit).await;
    assert_eq!(svc.undone_merges_open().await.expect("not yet"), 1);
    sqlx::query("UPDATE party.pmir_merge SET review_seen_at = now() - interval '11 minutes'")
        .execute(&db.pool())
        .await
        .expect("the time passes");
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 0);
    let told = record_notices(&svc, b.ehr).await;
    assert_eq!(told.undone_merge_since, None);
}

#[tokio::test]
async fn what_cannot_be_moved_is_refused_with_why() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let record = both[1].ehr;
    let before = write(&svc, record, "before").await;
    merge(&svc, &both).await;
    let plain = write(&svc, record, "plain").await;
    revise(&svc, record, &before).await;
    let mut body = composition("result");
    body["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "lab-1" } });
    let result = svc
        .create_composition(record, uv(&body, "249", None))
        .await
        .expect("the result commits")
        .version_uid();
    undo(&svc, &both).await;
    let open = review(&svc).await;
    let told = |uid: &str| {
        open.documents
            .iter()
            .find(|d| d.object_id == document(uid))
            .and_then(|d| d.not_movable.clone())
    };
    assert_eq!(told(&plain), None);
    assert_eq!(told(&before), Some(Barrier::Mixed));
    let words = open
        .documents
        .iter()
        .find(|d| d.object_id == document(&before))
        .and_then(|d| d.what_to_do)
        .expect("what to do by hand");
    assert!(words.contains("into their record"), "{words}");
    let system = "lab-1".to_owned();
    assert_eq!(
        told(&result),
        Some(Barrier::WrittenByAConnectedSystem { system })
    );
    // One that cannot be moved stops the order before the first is.
    for (stopped, named) in [(&before, "mixed"), (&result, "lab-1")] {
        let refused = relocate(&svc, &open, &[document(&plain), document(stopped)], false).await;
        let Err(ServiceError::Conflict(refusal)) = refused else {
            panic!("a refusal: {refused:?}");
        };
        assert!(refusal.message.contains(named), "{}", refusal.message);
    }
    assert!(audits(&db, both[0].ehr).await.is_empty(), "nothing moved");
    let forced = relocate(&svc, &open, &[document(&result)], true)
        .await
        .expect("a person orders it all the same");
    let warning = forced
        .documents
        .iter()
        .find(|d| d.object_id == document(&result))
        .and_then(|d| d.decided.as_ref()?.warning.clone())
        .expect("what to know of it");
    assert!(warning.contains("lab-1") && warning.contains("deleted document"));

    merge_again(&svc, &both).await;
    let refused = relocate(&svc, &open, &[document(&plain)], false).await;
    let Err(ServiceError::Conflict(refusal)) = refused else {
        panic!("a refusal: {refused:?}");
    };
    assert!(refusal.message.contains("merged-again"));
}

/// Two subscriptions of one client send every change twice, each under an id of its
/// own: the second of each has no effect, on the records, the review or a decision.
#[tokio::test]
async fn a_change_that_arrives_under_two_ids_is_reviewed_and_moved_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let [a, b] = &both;
    let persons = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM party.version WHERE kind = 'PERSON'")
            .fetch_one(&db.pool())
            .await
            .expect("the versions count")
    };
    merge(&svc, &both).await;
    let merged_once = persons().await;
    merge_again(&svc, &both).await;
    assert_eq!(persons().await, merged_once, "one merge");
    let written = write(&svc, b.ehr, "of A").await;
    undo(&svc, &both).await;
    let undone_once = persons().await;
    let open = review(&svc).await;
    relocate(&svc, &open, &[document(&written)], false)
        .await
        .expect("it is moved");

    let undoing = [
        Notice::Updated(Box::new(national(&a.pix, &["NAT-A"]))),
        Notice::Updated(Box::new(national(&b.pix, &["NAT-B"]))),
    ];
    receive(&svc, "revert-again", &undoing).await;
    applied(&svc).await;
    assert_eq!(persons().await, undone_once, "one undoing");
    assert_eq!(svc.undone_merges_open().await.expect("they are counted"), 0);
    let after = review(&svc).await;
    assert_eq!(
        after.state,
        State::Decided,
        "one review, and it stays decided"
    );
    assert_eq!(after.merge.until, open.merge.until);
    assert_eq!(audits(&db, a.ehr).await.len(), 1, "one copy");
    assert_eq!(audits(&db, b.ehr).await.len(), 2, "one deletion");
}

/// Merges the two once more, under a message id of its own.
async fn merge_again(svc: &FerroEhrService, [a, b]: &[Known; 2]) {
    let merging = [
        Notice::Merged(Box::new(merged(&a.pix, &b.pix))),
        Notice::Updated(Box::new(national(&b.pix, &["NAT-A", "NAT-B"]))),
    ];
    receive(svc, "merge-again", &merging).await;
    applied(svc).await;
}
