// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR Extract import says of the compositions no template checked.
//!
//! The import replays each `ORIGINAL_VERSION` unchanged (RM common
//! `master06-change_control_package.adoc` §Copying) without re-validating it
//! (#2988), so its answer counts what it stored unchecked and the version
//! keeps the finding. No openEHR specification governs it: our own extension.

use serde_json::{Value, json};

use openehr_base::prelude::ObjectVersionId;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::notice::ImportNotices;

use crate::fixtures::{composition, create_ehr};
use crate::typed_body::typed;

/// A source EHR holding one composition, and its whole-EHR export.
pub(crate) async fn exported_with_a_composition(
    source: &FerroEhrService,
) -> (ferroehr::ids::EhrId, Value) {
    let ehr = create_ehr(source).await;
    Box::pin(source.create_composition(
        ehr,
        WriteRequest::new(typed(&composition("an invented note"))),
    ))
    .await
    .expect("the source commits");
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("the export");
    (ehr, exported)
}

/// `exported` as the typed `EXTRACT` the import reads.
pub(crate) fn extract_of(exported: &Value) -> Extract {
    openehr_its::json::from_canonical_value(exported).expect("an EXTRACT")
}

/// `exported` with every composition version's data changed by `change`.
pub(crate) fn with_compositions(exported: &Value, change: impl Fn(&mut Value)) -> Value {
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

/// `EHR.ehr_status` is `1..1` (RM ehr `ehr.adoc`), so an extract with none
/// makes no EHR.
#[tokio::test]
async fn an_extract_without_an_ehr_status_is_refused_and_nothing_is_written() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;
    let (ehr, mut stripped) = exported_with_a_composition(&source).await;
    for chapter in stripped["chapters"].as_array_mut().expect("chapters") {
        if let Some(items) = chapter["items"].as_array_mut() {
            items.retain(|it| it["item"]["_type"] != json!("X_VERSIONED_EHR_STATUS"));
        }
    }

    let refused = target
        .import_ehr(None, extract_of(&stripped), &Unscoped)
        .await;

    assert!(
        matches!(&refused, Err(ServiceError::BadRequest(_))),
        "{refused:?}"
    );
    assert!(
        !crate::fixtures::ehr_exists(&target, ehr).await,
        "a refused import writes nothing"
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
        .import_ehr(None, extract_of(&exported), &Unscoped)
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
        .import_ehr(None, extract_of(&absent), &Unscoped)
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
        .import_ehr(None, extract_of(&emptied), &Unscoped)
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

/// The service over `db` with an empty object store in memory.
fn with_store(db: &testkit::TestDb) -> FerroEhrService {
    let store = ferroehr_ext::multimedia::blob::BlobStore::in_memory("media");
    let engine = ferroehr_ext::multimedia::MultimediaEngine::from_parts(store, 256);
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_multimedia(std::sync::Arc::new(engine))
}

/// The export of an EHR with one composition, whose image it names by its URI.
async fn exported_with_an_image() -> (ferroehr::ids::EhrId, Value) {
    let source_db = testkit::db().await.expect("testkit database");
    let source = with_store(&source_db);
    let ehr = create_ehr(&source).await;
    let body =
        crate::multimedia_s3::composition_with_media(&crate::multimedia_s3::multimedia(1000));
    Box::pin(source.create_composition(ehr, WriteRequest::new(typed(&body))))
        .await
        .expect("the source commits");
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("the export");
    (ehr, exported)
}

/// An image an erasure took hours ago refuses no import of a document that names
/// it, and it does not come back (#8712).
#[tokio::test]
async fn an_import_names_an_image_an_erasure_took() {
    let (ehr, exported) = exported_with_an_image().await;
    let text = exported.to_string();
    let (_, rest) = text.split_once("s3://media/").expect("a URI");
    let (digest, _) = rest.split_once('"').expect("its end");
    let target_db = testkit::db().await.expect("testkit database");
    let target = with_store(&target_db);
    sqlx::query(
        "INSERT INTO clinical.blob_collected (uri, state, at) \
         VALUES ($1, 'gone', clock_timestamp() - interval '3 hours')",
    )
    .bind(format!("s3://media/{digest}"))
    .execute(&target_db.pool())
    .await
    .expect("the note of the erasure");
    let imported = target
        .import_ehr(None, extract_of(&exported), &Unscoped)
        .await
        .expect("the import");
    assert_eq!(imported.ehr_id, ehr);
    assert_eq!(imported.notices.image_missing, 1, "{:?}", imported.notices);
}

/// An import stores a composition whose image its object store does not hold, and
/// the answer and the version say so (#8712).
#[tokio::test]
async fn an_import_says_which_images_did_not_come_with_it() {
    let (ehr, exported) = exported_with_an_image().await;
    let target_db = testkit::db().await.expect("testkit database");
    let target = with_store(&target_db);
    let imported = target
        .import_ehr(None, extract_of(&exported), &Unscoped)
        .await
        .expect("the import");
    assert_eq!(imported.notices.image_missing, 1, "{:?}", imported.notices);
    let told = notices_of(&target, ehr, &exported).await;
    let images: Vec<&Value> = told
        .as_array()
        .expect("a list")
        .iter()
        .filter(|notice| notice["kind"] == json!("image-missing"))
        .collect();
    assert_eq!(images.len(), 1, "{told}");
    assert!(
        images[0]["uri"]
            .as_str()
            .is_some_and(|uri| uri.starts_with("s3://media/")),
        "{told}"
    );
}
