// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR Extract import into an EHR that exists meets what a commit into it
//! meets: the restriction of processing (GDPR Art. 18(2),
//! `docs/law/eu/gdpr/text.html`) of the EHR and of each object, and the active
//! status of the EHR (RM ehr master04 §EHR Active Status). RM EHR Extract says
//! nothing of either: our own design.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::extract_parties::{anyone, extract_of, item, party, received, stored};
use crate::fixtures::uv;
use crate::policy_parties::{as_admin, as_clinician};
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;

/// A FOLDER root named `name`.
fn folder(name: &str) -> Value {
    let archetype = "openEHR-EHR-FOLDER.generic.v1";
    json!({
        "_type": "FOLDER", "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } },
        "name": { "_type": "DV_TEXT", "value": name }
    })
}

/// The item of the version `number` of the FOLDER `vo`.
pub(crate) fn folder_item(vo: Uuid, number: u8) -> Value {
    item(
        "X_VERSIONED_FOLDER",
        vo,
        &[received(vo, number, &folder("root"))],
    )
}

/// Imports `items` into `ehr`.
pub(crate) async fn import(
    svc: &FerroEhrService,
    ehr: EhrId,
    items: &[Value],
) -> Result<(), ServiceError> {
    Box::pin(svc.import_ehr_extract(ehr, extract_of(items), &Unscoped))
        .await
        .map(drop)
}

/// Whether `answer` is the refusal of a restriction of processing.
fn restricted(answer: &Result<(), ServiceError>) -> bool {
    matches!(answer, Err(ServiceError::Restricted(_)))
}

/// An import into an EHR under a restriction of processing, and one that brings a
/// version of a restricted object, is refused to everybody, an administrator too,
/// with nothing of the extract stored, its parties included. It lands once the mark
/// is lifted, and an object beside the restricted one lands meanwhile.
#[tokio::test]
async fn an_import_processes_nothing_that_is_restricted() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let vo = Uuid::now_v7();
    let first = [folder_item(vo, 1), party(Uuid::now_v7(), &anyone())];
    let parties_alone = [party(Uuid::now_v7(), &anyone())];

    svc.restrict_processing(ehr, None, "gdpr-18-1-b", None)
        .await
        .expect("restrict the whole EHR");
    let before = stored(&db).await;
    for answer in [
        import(&svc, ehr, &first).await,
        as_clinician(import(&svc, ehr, &first)).await,
        as_admin(import(&svc, ehr, &first)).await,
        import(&svc, ehr, &parties_alone).await,
        as_admin(import(&svc, ehr, &parties_alone)).await,
    ] {
        assert!(restricted(&answer), "into a restricted EHR: {answer:?}");
    }
    assert_eq!(stored(&db).await, before, "nothing is stored");
    svc.lift_restriction(ehr, None).await.expect("lift");
    import(&svc, ehr, &parties_alone)
        .await
        .expect("parties alone, once the mark is lifted");
    import(&svc, ehr, &first).await.expect("the mark is lifted");

    svc.restrict_processing(ehr, Some(VoId(vo)), "gdpr-18-1-a", None)
        .await
        .expect("restrict the FOLDER");
    let before = stored(&db).await;
    let beside = folder_item(Uuid::now_v7(), 1);
    let new_party = party(Uuid::now_v7(), &anyone());
    let second = [folder_item(vo, 2), beside.clone(), new_party];
    for answer in [
        import(&svc, ehr, &second[..1]).await,
        as_admin(import(&svc, ehr, &second)).await,
    ] {
        assert!(restricted(&answer), "onto a restricted object: {answer:?}");
    }
    assert_eq!(stored(&db).await, before, "nothing is stored");
    import(&svc, ehr, &[beside])
        .await
        .expect("an object that is not restricted");
    svc.lift_restriction(ehr, Some(VoId(vo)))
        .await
        .expect("lift");
    import(&svc, ehr, &second[..1])
        .await
        .expect("the mark is lifted");
}

/// An import writes no content into an EHR whose `is_modifiable` is false, as a
/// commit does not; its `EHR_STATUS` is written still, and content lands with the
/// status that makes the EHR modifiable again.
#[tokio::test]
async fn an_import_writes_no_content_into_a_deactivated_ehr() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the EHR_STATUS")
        .body;
    let uid = status["uid"]["value"].as_str().expect("a uid").to_owned();
    status.as_object_mut().expect("an object").remove("uid");
    status["is_modifiable"] = json!(false);
    Box::pin(svc.replace_ehr_status(ehr, uv(&status, "251", Some(&uid))))
        .await
        .expect("the EHR is deactivated");
    let status_vo: Uuid = uid
        .split("::")
        .next()
        .expect("an object id")
        .parse()
        .expect("a UUID");
    let of_status = |number: u8, modifiable: bool| {
        let mut data = status.clone();
        data["is_modifiable"] = json!(modifiable);
        item(
            "X_VERSIONED_EHR_STATUS",
            status_vo,
            &[received(status_vo, number, &data)],
        )
    };

    let committed = svc
        .create_directory(ehr, uv(&folder("root"), "249", None))
        .await
        .map(drop);
    assert!(
        matches!(committed, Err(ServiceError::Conflict(_))),
        "a commit: {committed:?}"
    );
    let content = folder_item(Uuid::now_v7(), 1);
    let new_party = party(Uuid::now_v7(), &anyone());
    let before = stored(&db).await;
    for items in [
        vec![content.clone(), new_party],
        vec![of_status(3, false), content.clone()],
    ] {
        let refused = import(&svc, ehr, &items).await;
        assert!(
            matches!(refused, Err(ServiceError::Conflict(_))),
            "an import: {refused:?}"
        );
    }
    assert_eq!(stored(&db).await, before, "nothing is stored");
    import(&svc, ehr, &[of_status(3, false)])
        .await
        .expect("the EHR_STATUS alone");
    import(&svc, ehr, &[content, of_status(4, true)])
        .await
        .expect("content with the status that reactivates the EHR");
}

/// An import onto an object of another EHR is refused for its owner alone, with one
/// answer whether the other EHR holds the version a branch starts from or not.
#[tokio::test]
async fn an_import_onto_an_object_of_another_ehr_tells_nothing_of_its_versions() {
    let (db, svc) = crate::fixtures::service().await;
    let owner = crate::fixtures::create_ehr(&svc).await;
    let other = crate::fixtures::create_ehr(&svc).await;
    let vo = Uuid::now_v7();
    import(&svc, owner, &[folder_item(vo, 1)])
        .await
        .expect("the first receipt");
    let before = stored(&db).await;
    let mut answers = Vec::new();
    for tree in ["1.1.1", "7.1.1", "1.1.2"] {
        let mut version = received(vo, 2, &folder("root"));
        version["uid"]["value"] = json!(format!("{vo}::source.example::{tree}"));
        let refused = import(&svc, other, &[item("X_VERSIONED_FOLDER", vo, &[version])])
            .await
            .expect_err("an object of another EHR");
        assert!(
            matches!(refused, ServiceError::Conflict(_)),
            "{tree}: {refused:?}"
        );
        answers.push(refused.message().clone());
    }
    answers.dedup();
    assert_eq!(answers.len(), 1, "one answer: {answers:?}");
    assert_eq!(stored(&db).await, before, "nothing is stored");
}
