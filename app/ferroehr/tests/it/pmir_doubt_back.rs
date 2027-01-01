// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What goes along when a document leaves a record two patients can be of, what stays, and
//! the way back (#8847). No openEHR spec governs it: our own design.

use std::sync::Arc;

use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixtures::{
    at, attestation_by, change_type, commit_audit, composition, first_version_uid, folder, uv,
    vo_of,
};
use crate::item_tag_fixture::ehr_tag;
use crate::multimedia_s3::{composition_with_media, multimedia};
use crate::pmir_doubt::Two;
use crate::pmir_doubt_record::{restricted, restricts, writes};
use crate::pmir_doubt_sorted::{
    DECIDER, document, empties, moved, moves, moves_signed, nobody_can_tell, nobodys, object,
    own_record, restrictions_of, told, withheld,
};
use crate::pmir_operator::operator;
use crate::pmir_person::consumer;
use crate::policy_fixtures::{as_client, capability, granted, identified};
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferroehr::versioning::committer::with_committer;
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::BlobStore;

/// Takes `objects`, which were moved out of `ehr`, back into it.
pub(crate) async fn takes_back(
    svc: &FerroEhrService,
    ehr: EhrId,
    objects: &[Uuid],
) -> Result<SortedRecord, ServiceError> {
    let why = (DECIDER, "it was the first patient's");
    let work = svc.take_back_into_record_in_doubt(ehr, objects, why);
    Box::pin(with_committer(Some(operator()), work)).await
}

/// The descriptions of the audits of `object`, oldest first.
async fn audits_of(pool: &sqlx::PgPool, object: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT COALESCE(a.description ->> 'value', '') FROM clinical.version v \
           JOIN clinical.commit_audit a ON a.id = v.commit_audit_id \
          WHERE v.vo_id = $1 ORDER BY v.sys_version",
    )
    .bind(object)
    .fetch_all(pool)
    .await
    .expect("the audits")
}

/// The one document that stands in `record`.
fn standing(record: &SortedRecord) -> Uuid {
    let mut standing = record.documents.iter().filter(|one| !one.deleted);
    let one = standing.next().expect("a document stands in it");
    assert!(standing.next().is_none(), "one alone: {record:?}");
    one.object_id
}

#[tokio::test]
async fn a_move_names_who_decided_in_both_records() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let became = moved(&svc, &pool, &record, own).await;
    let said = format!("Decided by {DECIDER}. of the other patient");
    for (object, other) in [(document, became.0), (became.0, document)] {
        let audits = audits_of(&pool, object).await;
        let last = audits.last().expect("an audit");
        assert!(last.contains(&other.to_string()), "{last}");
        assert!(last.ends_with(&said), "{last}");
    }
}

#[tokio::test]
async fn a_decision_without_who_decided_is_refused() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, _) = nobodys(&svc).await;
    let documents = [document];
    let work = svc.take_back_into_record_in_doubt(two.ehr, &documents, (" ", "why"));
    let refused = Box::pin(with_committer(Some(operator()), work)).await;
    assert!(
        matches!(refused, Err(ServiceError::BadRequest(_))),
        "{refused:?}"
    );
    let work = svc.record_in_doubt_is_empty(two.ehr, ("", "why"));
    let refused = Box::pin(with_committer(Some(operator()), work)).await;
    assert!(
        matches!(refused, Err(ServiceError::BadRequest(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_retention_hold_goes_along() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    svc.set_retention_hold(VoId(document), true)
        .await
        .expect("held");
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let became = moved(&svc, &pool, &record, own).await;
    let held: Vec<Option<jiff_sqlx::Timestamp>> = sqlx::query_scalar(
        "SELECT retention_hold_at FROM clinical.vo_head WHERE vo_id IN ($1, $2)",
    )
    .bind(document)
    .bind(became)
    .fetch_all(&pool)
    .await
    .expect("the heads");
    let [Some(one), Some(other)] = held.as_slice() else {
        panic!("both are held: {held:?}")
    };
    assert_eq!(one.to_jiff(), other.to_jiff(), "since the same time");
}

#[tokio::test]
async fn a_document_at_the_wrong_patient_comes_back() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    restricts(&svc, own).await;
    svc.settle_records_in_doubt().await.expect("settled");
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let became = moved(&svc, &pool, &record, own).await;
    assert!(restrictions_of(&pool, document).await > 0, "it follows");

    let record = takes_back(&svc, two.ehr, &[document])
        .await
        .expect("the restriction is no bar");
    let again = standing(&record);
    assert_eq!(
        restrictions_of(&pool, document).await,
        0,
        "its earlier versions are not the restricted patient's"
    );
    assert!(restricted(&pool, own).await, "the patient's own stands");
    let audits = audits_of(&pool, again).await;
    let [first] = audits.as_slice() else {
        panic!("one version: {audits:?}")
    };
    assert!(first.contains(&became.0.to_string()), "{first}");
    let refused = takes_back(&svc, two.ehr, &[document]).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "once: {refused:?}"
    );
    svc.lift_restriction(own, None).await.expect("lifted");
    let deleted: String =
        sqlx::query_scalar("SELECT lifecycle_state FROM clinical.vo_head WHERE vo_id = $1")
            .bind(became)
            .fetch_one(&pool)
            .await
            .expect("the copy");
    assert_eq!(deleted, "523", "it is deleted at the wrong patient");
}

#[tokio::test]
async fn the_erasure_of_the_wrong_patient_leaves_what_came_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let record = takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    let again = standing(&record);

    svc.admin_ehr_delete(own).await.expect("erased");
    let read = svc
        .read_composition_raw(two.ehr, VoId(again), None)
        .await
        .expect("it stands");
    let body = read.into_value_response().expect("a body").body;
    assert_eq!(body["name"]["value"], "a finding");
    let refused = takes_back(&svc, two.ehr, &[document]).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "it is here already: {refused:?}"
    );
}

/// What a store still holds of the versions of `objects`: bodies and nodes.
async fn content_of(pool: &sqlx::PgPool, objects: &[Uuid]) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM clinical.version \
                  WHERE vo_id = ANY ($1) AND body IS NOT NULL) \
              + (SELECT count(*) FROM clinical.node WHERE vo_id = ANY ($1))",
    )
    .bind(objects)
    .fetch_one(pool)
    .await
    .expect("the versions")
}

/// A document that went to a patient, came back and went to them again is theirs in every
/// record it passed, so their erasure leaves nothing of it.
#[tokio::test]
async fn the_erasure_after_a_second_move_leaves_nothing_anywhere() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let record = takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    let again = standing(&record);
    moves(&svc, two.ehr, &[again], Some(own))
        .await
        .expect("it was theirs");
    let here = [document, again];
    assert!(content_of(&pool, &here).await > 0, "the earlier versions");

    svc.admin_ehr_delete(own).await.expect("erased");
    assert_eq!(content_of(&pool, &here).await, 0, "nothing of theirs");
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM clinical.undone_merge_decision \
          WHERE ehr_id = $1 OR to_ehr_id = $1 OR reason <> ''",
    )
    .bind(own)
    .fetch_one(&pool)
    .await
    .expect("the moves");
    assert_eq!(left, 0, "no move names their record or says why");
}

/// A restriction the patient asks for after the move is one of their data, which stands in
/// each record the document passed.
#[tokio::test]
async fn a_restriction_asked_for_later_finds_every_earlier_version() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, wrong) = nobodys(&svc).await;
    let right = own_record(&svc, &two.of_first).await;
    let record = moves(&svc, two.ehr, &[document], Some(wrong))
        .await
        .expect("moved");
    let passed = moved(&svc, &pool, &record, wrong).await;
    let record = takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    let again = standing(&record);
    moves(&svc, two.ehr, &[again], Some(right))
        .await
        .expect("it is the other one's");
    restricts(&svc, wrong).await;
    for object in [document, passed.0, again] {
        assert_eq!(restrictions_of(&pool, object).await, 0, "not theirs");
    }

    restricts(&svc, right).await;
    for object in [document, passed.0, again] {
        assert_eq!(restrictions_of(&pool, object).await, 1, "{object}");
    }
    svc.settle_records_in_doubt().await.expect("the next look");
    assert_eq!(restrictions_of(&pool, document).await, 1, "once");
    svc.lift_restriction(right, None).await.expect("lifted");
    for object in [document, passed.0, again] {
        assert_eq!(
            restrictions_of(&pool, object).await,
            0,
            "it ends with theirs"
        );
    }
}

#[tokio::test]
async fn a_document_that_comes_back_opens_the_doubt_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    empties(&svc, two.ehr).await.expect("it is empty");
    assert!(!told(&svc, own).await, "the doubt ended");

    takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    assert!(told(&svc, own).await, "one of theirs can stand there");
    let refused = writes(&svc, two.ehr).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn only_a_moved_document_comes_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, _) = nobodys(&svc).await;
    let refused = takes_back(&svc, two.ehr, &[document]).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_document_changed_where_it_went_does_not_come_back() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let became = moved(&svc, &pool, &record, own).await;
    let [listed] = record.documents.as_slice() else {
        panic!("one document: {record:?}")
    };
    let decided = listed.decided.as_ref().expect("a move");
    let preceding = decided.moved_to.as_deref().expect("the copy");
    let body = composition("a finding of the patient there");
    svc.update_composition(own, became, uv(&body, "251", Some(preceding)))
        .await
        .expect("changed");
    let refused = takes_back(&svc, two.ehr, &[document]).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    assert!(!withheld(&svc, own, became).await, "it stays there");
}

#[tokio::test]
async fn a_document_attested_where_it_went_does_not_come_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let [listed] = record.documents.as_slice() else {
        panic!("one document: {record:?}")
    };
    let decided = listed.decided.as_ref().expect("a move");
    let attestation = json!({
        "versions": [{
            "preceding_version_uid": { "value": decided.moved_to },
            "lifecycle_state": change_type("532", "complete"),
            "commit_audit": commit_audit("666", "attestation", "a clinician"),
            "attestations": [attestation_by("a clinician", "read", false)]
        }],
        "audit": commit_audit("666", "attestation", "a clinician")
    });
    svc.create_ehr_contribution(own, attestation)
        .await
        .expect("attested");
    let refused = takes_back(&svc, two.ehr, &[document]).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
}
/// Writes a document into `ehr` that somebody attested; its version.
async fn attested(svc: &FerroEhrService, ehr: EhrId) -> String {
    let contribution = json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": commit_audit("249", "creation", "author"),
            "lifecycle_state": change_type("532", "complete"),
            "data": composition("a finding"),
            "attestations": [attestation_by("a clinician", "witnessed", false)]
        }],
        "audit": commit_audit("249", "creation", "author")
    });
    let created = svc
        .create_ehr_contribution(ehr, contribution)
        .await
        .expect("written");
    first_version_uid(&created.body)
}

#[tokio::test]
async fn an_attested_document_asks_for_one_more_word_and_says_what_stays() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let version = attested(&svc, two.ehr).await;
    let document: Uuid = vo_of(&version).parse().expect("a UUID");
    let tag = vec![ehr_tag("follow-up", None, None)];
    svc.target_tags_replace(two.ehr, at(vo_of(&version)), "COMPOSITION", tag, None)
        .await
        .expect("tagged");
    let mut root = folder("root");
    root["items"] = json!([{
        "_type": "OBJECT_REF",
        "namespace": "local",
        "type": "VERSIONED_COMPOSITION",
        "id": { "_type": "HIER_OBJECT_ID", "value": vo_of(&version) }
    }]);
    svc.create_directory(two.ehr, uv(&root, "249", None))
        .await
        .expect("filed");
    let own = nobody_can_tell(&svc, &two).await;

    let work = svc.record_in_doubt(two.ehr);
    let shown = Box::pin(with_committer(Some(operator()), work))
        .await
        .expect("read");
    let [listed] = shown.documents.as_slice() else {
        panic!("one document: {shown:?}")
    };
    assert_eq!(
        serde_json::to_value(&listed.left_behind).expect("it renders"),
        json!({
            "attestations": 1, "signed": false, "tags": 1, "named_by": 1, "earlier_versions": 0
        })
    );
    let refused = moves(&svc, two.ehr, &[document], Some(own)).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    let record = moves_signed(&svc, two.ehr, &[document], Some(own), true)
        .await
        .expect("with the word");
    moved(&svc, &pool, &record, own).await;
}

/// The versions the change feed announces for `ehr` after the row `seq`.
async fn announced(pool: &sqlx::PgPool, ehr: EhrId, seq: i64) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT v ->> 'vo_id', v ->> 'change_type' FROM clinical.event_outbox o, \
                jsonb_array_elements(o.envelope -> 'versions') v \
          WHERE o.ehr_id = $1 AND o.seq > $2 ORDER BY o.seq",
    )
    .bind(ehr)
    .bind(seq)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

#[tokio::test]
async fn the_change_feed_says_one_creation_and_one_deletion() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let before: i64 = sqlx::query_scalar("SELECT COALESCE(max(seq), 0) FROM clinical.event_outbox")
        .fetch_one(&pool)
        .await
        .expect("the outbox");
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let became = moved(&svc, &pool, &record, own).await;
    assert_eq!(
        announced(&pool, own, before).await,
        [(became.0.to_string(), "249".to_owned())]
    );
    assert_eq!(
        announced(&pool, two.ehr, before).await,
        [(document.to_string(), "523".to_owned())]
    );
}

/// The versions of `object` that hold the image `uri`.
async fn holds_image(pool: &sqlx::PgPool, object: Uuid, uri: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM clinical.blob_ref WHERE vo_id = $1 AND uri = $2")
        .bind(object)
        .bind(uri)
        .fetch_one(pool)
        .await
        .expect("the references")
}

#[tokio::test]
async fn an_image_goes_along_and_outlives_the_record_it_left() {
    const SCAN: &str = "s3://media/5ca1ab1e";
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let media: Value = json!({
        "_type": "DV_MULTIMEDIA",
        "media_type": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_media-types" },
            "code_string": "image/png"
        },
        "uri": { "_type": "DV_URI", "value": SCAN },
        "size": 4096
    });
    let body = composition_with_media(&media);
    let written = svc
        .create_composition(two.ehr, uv(&body, "249", None))
        .await
        .expect("written");
    let scan = object(&written.version_uid().parse().expect("a version id"));
    let own = nobody_can_tell(&svc, &two).await;

    let record = moves(&svc, two.ehr, &[scan], Some(own))
        .await
        .expect("moved");
    let became = copy_in(&record);
    assert_eq!(holds_image(&pool, became, SCAN).await, 1, "the copy has it");

    svc.admin_ehr_delete(two.ehr).await.expect("erased");
    assert_eq!(holds_image(&pool, scan, SCAN).await, 0);
    assert_eq!(holds_image(&pool, became, SCAN).await, 1, "it stays");
}

#[tokio::test]
async fn a_document_says_how_many_versions_stay() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let first = document(&svc, two.ehr).await;
    let body = composition("a finding, corrected");
    svc.update_composition(
        two.ehr,
        VoId(object(&first)),
        uv(&body, "251", Some(first.value())),
    )
    .await
    .expect("changed");
    nobody_can_tell(&svc, &two).await;
    let work = svc.record_in_doubt(two.ehr);
    let shown = Box::pin(with_committer(Some(operator()), work))
        .await
        .expect("read");
    let left: Vec<i64> = shown
        .documents
        .iter()
        .filter_map(|one| Some(one.left_behind.as_ref()?.earlier_versions))
        .collect();
    assert_eq!(left, [1]);
    let names: Vec<Option<&str>> = shown
        .documents
        .iter()
        .flat_map(|one| &one.versions)
        .map(|version| version.name.as_deref())
        .collect();
    assert_eq!(names, [Some("a finding"), Some("a finding, corrected")]);
}

/// The copy of the one document `record` lists as moved.
pub(crate) fn copy_in(record: &SortedRecord) -> Uuid {
    let [listed] = record.documents.as_slice() else {
        panic!("one document: {record:?}")
    };
    let decided = listed.decided.as_ref().expect("a move");
    let became = decided.moved_to.as_deref().expect("the copy");
    object(&became.parse().expect("a version id"))
}

/// The operator moves the document, and the data still comes from the system whose
/// client wrote it (EHDS Annex II 3.2(e)).
#[tokio::test]
async fn a_moved_document_keeps_the_origin_it_was_written_with() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let from_the_lab = capability("data_origin", &[identified("origin", "lab.example")]);
    granted(&svc, "lab-gateway", &[from_the_lab]).await;
    let written = as_client(&svc, "lab-gateway", Box::pin(document(&svc, two.ehr))).await;
    let own = nobody_can_tell(&svc, &two).await;

    let record = moves(&svc, two.ehr, &[object(&written)], Some(own))
        .await
        .expect("moved");
    let origins: Value =
        sqlx::query_scalar("SELECT origins FROM clinical.version WHERE vo_id = $1")
            .bind(copy_in(&record))
            .fetch_one(&db.pool())
            .await
            .expect("the copy");
    assert_eq!(origins, json!(["lab.example"]));
}

/// A document written before the object store was switched on holds its image inline, and
/// the move puts the image into the store as a write of today does.
#[tokio::test]
async fn a_document_with_an_image_kept_inline_moves_once_there_is_an_object_store() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let body = composition_with_media(&multimedia(1000));
    let written = svc
        .create_composition(two.ehr, uv(&body, "249", None))
        .await
        .expect("written");
    let scan = object(&written.version_uid().parse().expect("a version id"));
    let own = nobody_can_tell(&svc, &two).await;
    let store = BlobStore::in_memory("media");
    let svc = svc.with_multimedia(Arc::new(MultimediaEngine::from_parts(store, 256)));

    let record = moves(&svc, two.ehr, &[scan], Some(own))
        .await
        .expect("moved");
    let named: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.blob_ref WHERE vo_id = $1")
        .bind(copy_in(&record))
        .fetch_one(&db.pool())
        .await
        .expect("the references");
    assert_eq!(named, 1, "the copy names the image in the object store");
}
