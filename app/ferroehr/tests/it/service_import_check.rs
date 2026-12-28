// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dry run of an EHR Extract import (`check_import`, #7791): it reports
//! what `import_ehr` would decide and how every composition version fares
//! against its operational template, and writes nothing.
//!
//! The import replays each `ORIGINAL_VERSION` unchanged (RM common
//! `master06-change_control_package.adoc` §Copying) without re-validating it
//! (#2988), so the check is the one place a template this CDR lacks shows
//! before the import. No openEHR specification governs it: our own extension.

use serde_json::{Value, json};

use openehr_base::prelude::ObjectVersionId;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Clash;
use ferroehr::service::FerroEhrService;
use ferroehr::service::content::Content;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::message::import_check::{CompositionOutcome, ImportCheck};
use ferroehr::service::message::received::Received;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::notice::ImportNotices;

use crate::fixtures::{composition, create_ehr, status_for_subject};
use crate::typed_body::typed;

/// A source EHR holding one composition, and its whole-EHR export.
async fn exported_with_a_composition(source: &FerroEhrService) -> (ferroehr::ids::EhrId, Value) {
    let ehr = create_ehr(source).await;
    Box::pin(source.create_composition(
        ehr,
        WriteRequest::new(typed(&composition("an invented note"))),
    ))
    .await
    .expect("the source commits");
    let exported = source.export_ehr(ehr).await.expect("the export");
    (ehr, exported)
}

/// `exported` as the typed `EXTRACT` the import reads.
fn extract_of(exported: &Value) -> Extract {
    openehr_its::json::from_canonical_value(exported).expect("an EXTRACT")
}

/// `exported` with every composition version's data changed by `change`.
fn with_compositions(exported: &Value, change: impl Fn(&mut Value)) -> Value {
    let mut changed = exported.clone();
    for chapter in changed["chapters"].as_array_mut().expect("chapters") {
        let Some(items) = chapter["items"].as_array_mut() else {
            continue;
        };
        for item in items
            .iter_mut()
            .filter(|it| it["item"]["_type"] == json!("X_VERSIONED_COMPOSITION"))
        {
            for version in item["item"]["versions"].as_array_mut().expect("versions") {
                change(&mut version["data"]);
            }
        }
    }
    changed
}

/// The one composition finding of `check`.
fn only_composition(check: &ImportCheck) -> &CompositionOutcome {
    assert_eq!(check.compositions.len(), 1, "{check:?}");
    &check.compositions[0].outcome
}

#[tokio::test]
async fn a_clean_extract_passes_and_nothing_is_written() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;
    let (ehr, exported) = exported_with_a_composition(&source).await;

    let check = target
        .check_import(None, extract_of(&exported))
        .await
        .expect("the check runs");

    assert!(check.refusal.is_none(), "{check:?}");
    assert_eq!(check.ehr_id, Some(ehr), "the source EHR id is reused");
    assert!(
        matches!(only_composition(&check), CompositionOutcome::Valid),
        "{check:?}"
    );
    assert!(
        !crate::fixtures::ehr_exists(&target, ehr).await,
        "a check writes nothing"
    );
}

#[tokio::test]
async fn a_composition_whose_template_is_not_held_is_reported() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;
    let (_, exported) = exported_with_a_composition(&source).await;
    let named = with_compositions(&exported, |data| {
        data["archetype_details"]["template_id"] =
            json!({ "_type": "TEMPLATE_ID", "value": "Invented.Absent.v1" });
    });

    let check = target
        .check_import(None, extract_of(&named))
        .await
        .expect("the check runs");

    assert!(check.refusal.is_none(), "{check:?}");
    assert_eq!(
        check.compositions[0].template_id.as_deref(),
        Some("Invented.Absent.v1")
    );
    assert!(
        matches!(
            only_composition(&check),
            CompositionOutcome::TemplateMissing
        ),
        "{check:?}"
    );
}

#[tokio::test]
async fn a_composition_that_fails_validation_is_reported_with_its_violations() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;
    let (_, exported) = exported_with_a_composition(&source).await;
    let emptied = with_compositions(&exported, |data| {
        data["name"]["value"] = json!("");
    });

    let check = target
        .check_import(None, extract_of(&emptied))
        .await
        .expect("the check runs");

    match only_composition(&check) {
        CompositionOutcome::Invalid(violations) => {
            assert!(!violations.is_empty(), "{check:?}");
        }
        other => panic!("an empty name fails validation, got {other:?}"),
    }
}

#[tokio::test]
async fn a_target_id_already_held_is_the_duplicate_the_import_refuses() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, exported) = exported_with_a_composition(&svc).await;

    let check = svc
        .check_import(Some(ehr), extract_of(&exported))
        .await
        .expect("the check runs");

    assert!(
        matches!(&check.refusal, Some(ServiceError::Conflict(r)) if r.kind == Clash::DuplicateEhrId),
        "{check:?}"
    );
    assert!(
        matches!(only_composition(&check), CompositionOutcome::Valid),
        "the compositions are checked beside the refusal: {check:?}"
    );
}

#[tokio::test]
async fn a_subject_another_ehr_holds_is_the_clash_the_import_refuses() {
    let (_source_db, source) = crate::fixtures::service().await;
    let target_db = testkit::db().await.expect("testkit database");
    let target = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &target_db.pool(),
    ))
    .with_ehr_index(EhrIndexProvider::Local);
    // The extract carries the subject under namespace "local" (EHR Extract
    // master09 §Creation Semantics), so the holder owns it there.
    let mut held = status_for_subject("invented-subject-7791");
    held["subject"]["external_ref"]["namespace"] = json!("local");
    Box::pin(target.create_ehr_meta(WriteRequest::new(Some(typed(&held)))))
        .await
        .expect("the target holds the subject");
    let ehr = Box::pin(source.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject("invented-subject-7791"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("the source EHR");
    let exported = source.export_ehr(ehr).await.expect("the export");

    let check = target
        .check_import(None, extract_of(&exported))
        .await
        .expect("the check runs");

    assert!(
        matches!(&check.refusal, Some(ServiceError::Conflict(r)) if r.kind == Clash::EhrForSubject),
        "{check:?}"
    );
    assert!(
        !check
            .refusal
            .as_ref()
            .is_some_and(|r| r.message().contains("invented-subject-7791")),
        "the finding names no subject id"
    );
}

#[tokio::test]
async fn an_extract_without_an_ehr_status_is_the_refusal_the_import_answers() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;
    let (_, exported) = exported_with_a_composition(&source).await;
    let mut stripped = exported.clone();
    for chapter in stripped["chapters"].as_array_mut().expect("chapters") {
        if let Some(items) = chapter["items"].as_array_mut() {
            items.retain(|it| it["item"]["_type"] != json!("X_VERSIONED_EHR_STATUS"));
        }
    }

    let check = target
        .check_import(None, extract_of(&stripped))
        .await
        .expect("the check runs");

    assert!(
        matches!(&check.refusal, Some(ServiceError::BadRequest(_))),
        "{check:?}"
    );
}

/// The notices of the one composition of `ehr` on `svc`.
async fn notices_of(svc: &FerroEhrService, ehr: ferroehr::ids::EhrId, exported: &Value) -> Value {
    let uid = exported["chapters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|chapter| chapter["items"].as_array())
        .flatten()
        .find(|item| item["item"]["_type"] == json!("X_VERSIONED_COMPOSITION"))
        .and_then(|item| item.pointer("/item/versions/0/uid/value"))
        .and_then(Value::as_str)
        .expect("the export names the composition's version");
    let uid = ObjectVersionId::new(uid).expect("an OBJECT_VERSION_ID");
    let (notices, _) = svc
        .composition_notices(ehr, uid)
        .await
        .expect("the imported version is readable");
    serde_json::to_value(notices).expect("the notices serialize")
}

/// An import stores a composition no template checked, counts it, and the
/// version says so to whoever reads it (#8335).
#[tokio::test]
async fn an_import_says_what_no_template_checked() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (ehr, exported) = exported_with_a_composition(&source).await;

    let (_clean_db, clean) = crate::fixtures::service().await;
    let imported = clean
        .import_ehr(None, extract_of(&exported))
        .await
        .expect("the import");
    assert_eq!(imported.ehr_id, ehr);
    assert_eq!(imported.notices, ImportNotices::default());
    assert_eq!(notices_of(&clean, ehr, &exported).await, json!([]));

    let absent = with_compositions(&exported, |data| {
        data["archetype_details"]["template_id"] =
            json!({ "_type": "TEMPLATE_ID", "value": "Invented.Absent.v1" });
    });
    let (_missing_db, missing) = crate::fixtures::service().await;
    let imported = missing
        .import_ehr(None, extract_of(&absent))
        .await
        .expect("a template this CDR lacks does not refuse the import");
    assert_eq!(imported.notices.template_missing, 1);
    assert_eq!(imported.notices.template_refused, 0);
    assert_eq!(
        notices_of(&missing, ehr, &exported).await,
        json!([{
            "kind": "template-missing",
            "counted": true,
            "template_id": "Invented.Absent.v1"
        }])
    );

    let emptied = with_compositions(&exported, |data| {
        data["name"]["value"] = json!("");
    });
    let (_refused_db, refused) = crate::fixtures::service().await;
    let imported = refused
        .import_ehr(None, extract_of(&emptied))
        .await
        .expect("a composition a commit refuses does not refuse the import");
    assert_eq!(imported.notices.template_refused, 1);
    let listed = notices_of(&refused, ehr, &exported).await;
    assert_eq!(listed[0]["kind"], "template-refused", "{listed}");
    assert!(
        listed[0]["violations"]
            .as_array()
            .is_some_and(|violations| !violations.is_empty()),
        "the version names what a commit would refuse: {listed}"
    );
}

/// RM common master06 §Incomplete Content and §Copying: an extract whose last
/// `EHR_STATUS` is a draft that states no subject is imported as it stands, and
/// the EHR holds the subject the version before it states (#8559). The check
/// finds the clash with an EHR that holds that subject already.
#[tokio::test]
async fn a_last_status_without_a_subject_leaves_the_subject_before_it() {
    const SUBJECT: &str = "invented-subject-8559";
    let (_source_db, source) = crate::fixtures::service().await;
    let status = status_for_subject(SUBJECT);
    let first = WriteRequest::new(Some(typed(&status)));
    let (ehr, _) = Box::pin(source.create_ehr_meta(first))
        .await
        .expect("the source EHR");
    let mut draft = status;
    draft.as_object_mut().expect("an object").remove("subject");
    let mut request = WriteRequest::new(Content::Lacking(draft));
    request.lifecycle_state = Some("553".to_owned());
    Box::pin(source.replace_ehr_status_content(ehr, request))
        .await
        .expect("the draft is stored");
    let exported = source.export_ehr(ehr).await.expect("the export");
    let received = Received::with_drafts(exported).expect("an extract that holds a draft");

    let (_target_db, target) = crate::fixtures::service().await;
    let imported = target
        .import_ehr(None, received.clone())
        .await
        .expect("the import");
    assert_eq!(imported.ehr_id, ehr);
    // The extract carries the subject under "local" (EHR Extract master09).
    let found = target.ehr_id_for_subject(SUBJECT, "local").await;
    assert_eq!(found.expect("the lookup"), Some(ehr));
    let stored = target
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the status")
        .body;
    assert!(stored.get("subject").is_none(), "nothing is made up");

    let other = Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7()));
    let check = target
        .check_import(other, received)
        .await
        .expect("the check runs");
    assert!(
        matches!(&check.refusal, Some(ServiceError::Conflict(r)) if r.kind == Clash::EhrForSubject),
        "{check:?}"
    );
}

/// What a draft states wrong is refused, and so is what a complete version
/// lacks: only a draft may lack a value.
#[tokio::test]
async fn an_extract_lacks_values_in_its_drafts_alone() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_, exported) = exported_with_a_composition(&source).await;
    let lacking = with_compositions(&exported, |data| {
        data.as_object_mut().expect("an object").remove("composer");
    });
    let draft = |extract: &Value| {
        let mut extract = extract.clone();
        let chapters = extract["chapters"].as_array_mut().expect("chapters");
        for item in chapters
            .iter_mut()
            .flat_map(|chapter| chapter["items"].as_array_mut().expect("items"))
            .filter(|it| it["item"]["_type"] == json!("X_VERSIONED_COMPOSITION"))
        {
            item["item"]["versions"][0]["lifecycle_state"] = crate::fixtures::lifecycle("553");
        }
        extract
    };
    let wrong = with_compositions(&lacking, |data| data["not_of_the_rm"] = json!(true));
    Received::with_drafts(draft(&lacking)).expect("a draft lacks its composer");
    for refused in [lacking, draft(&wrong)] {
        assert!(Received::with_drafts(refused).is_err());
    }
}
