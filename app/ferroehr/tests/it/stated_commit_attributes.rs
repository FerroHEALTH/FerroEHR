// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every attribute a sender states beside the text of a change type or a
//! lifecycle state is served as it was committed (#8567, #8623).
//!
//! RM `data_types` gives a `DV_CODED_TEXT` the `mappings`, `formatting`,
//! `hyperlink`, `language` and `encoding` of `DV_TEXT`, and its code the
//! `preferred_term` of `CODE_PHRASE`.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::scope::Unscoped;
use serde_json::{Value, json};

use crate::admin_fixture::{archive_dir, repository};
use crate::fixtures::{
    attestation_by, change_type, commit_audit, composition, create_ehr, first_version_uid, object,
    vo_of,
};
use crate::whole_repository::WholeRepository as _;

/// `code` with `text`, and every other attribute the RM admits.
fn whole(code: &str, text: &str) -> Value {
    let phrase = |terminology: &str, code: &str| {
        json!({
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code
        })
    };
    let mut stated = change_type(code, text);
    stated["language"] = phrase("ISO_639-1", "nl");
    stated["encoding"] = phrase("IANA_character-sets", "UTF-8");
    stated["formatting"] = json!("plain_no_newlines");
    stated["hyperlink"] = json!({ "_type": "DV_URI", "value": "https://example.org/code" });
    stated["mappings"] = json!([{
        "_type": "TERM_MAPPING", "match": "=", "target": phrase("local_codes", "A1")
    }]);
    stated["defining_code"]["preferred_term"] = json!("the preferred term");
    stated
}

/// A CONTRIBUTION of one first version of a composition, each code of it [`whole`].
fn stated() -> Value {
    let audit = |text: &str| {
        let mut audit = commit_audit("249", text, "author");
        audit["change_type"] = whole("249", text);
        audit
    };
    let mut attestation = attestation_by("reviewer", "authorised", false);
    attestation["change_type"] = whole("666", "bekrachtiging");
    json!({
        "audit": audit("nieuwe inbreng"),
        "versions": [{
            "lifecycle_state": whole("532", "volledig"),
            "commit_audit": audit("aanmaak"),
            "attestations": [attestation],
            "data": composition("c")
        }]
    })
}

/// Commits `body` into `ehr`; the version uid and the answered CONTRIBUTION.
async fn committed(svc: &FerroEhrService, ehr: EhrId, body: Value) -> (String, Value) {
    let created = Box::pin(svc.create_ehr_contribution(ehr, body))
        .await
        .expect("the CONTRIBUTION commits")
        .body;
    (first_version_uid(&created), created)
}

/// The version `uid` of a composition of `ehr`, as it is served.
async fn version(svc: &FerroEhrService, ehr: EhrId, uid: &str) -> Value {
    svc.composition_version_envelope(ehr, uid.parse().expect("a version uid"))
        .await
        .expect("the version reads")
        .body
}

/// The three codes of an `ORIGINAL_VERSION` are the ones [`stated`] states.
fn assert_whole(original: &Value) {
    assert_eq!(
        original["lifecycle_state"],
        whole("532", "volledig"),
        "the lifecycle state"
    );
    let audit = &original["commit_audit"];
    assert_eq!(audit["change_type"], whole("249", "aanmaak"), "the audit");
    let attestation = &original["attestations"][0];
    assert_eq!(
        attestation["change_type"],
        whole("666", "bekrachtiging"),
        "the attestation"
    );
}

#[tokio::test]
async fn a_version_its_history_and_its_contribution_serve_them() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let (uid, answered) = committed(&svc, ehr, stated()).await;
    assert_whole(&version(&svc, ehr, &uid).await);

    let history = svc
        .composition_revision_history(ehr, object(vo_of(&uid)))
        .await
        .expect("the revision history")
        .body;
    let audit = &history["items"][0]["audits"][0];
    assert_eq!(audit["change_type"], whole("249", "aanmaak"));

    let contribution = answered["uid"]["value"]
        .as_str()
        .expect("a CONTRIBUTION uid")
        .parse()
        .expect("a uuid");
    let read = svc
        .ehr_contribution(ehr, contribution, false)
        .await
        .expect("the CONTRIBUTION reads")
        .body;
    let own = &read["audit"]["change_type"];
    assert_eq!(*own, whole("249", "nieuwe inbreng"));
}

/// openEHR's own rubric with a language beside it is no plain rubric.
#[tokio::test]
async fn the_language_beside_a_published_rubric_is_kept() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut english = change_type("532", "complete");
    english["language"] = whole("532", "complete")["language"].clone();
    let mut body = stated();
    body["versions"][0]["lifecycle_state"] = english.clone();
    let (uid, _) = committed(&svc, ehr, body).await;
    let read = version(&svc, ehr, &uid).await;
    assert_eq!(read["lifecycle_state"], english);
}

/// A language outside the openEHR code set is refused (RM `data_types`
/// `DV_TEXT.Language_valid`).
#[tokio::test]
async fn a_language_that_is_none_is_refused() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut body = stated();
    body["versions"][0]["lifecycle_state"]["language"]["code_string"] = json!("no-language");
    let refused = Box::pin(svc.create_ehr_contribution(ehr, body)).await;
    assert!(matches!(refused, Err(ServiceError::Unprocessable { .. })));
}

/// The store that imports an `EXTRACT` serves the original as it came (RM common
/// master06 §Copying).
#[tokio::test]
async fn an_extract_carries_them_into_another_store() {
    let (_source_db, _, source) = repository().await;
    let (_target_db, _, target) = repository().await;
    let ehr = create_ehr(&source).await;
    let (uid, _) = committed(&source, ehr, stated()).await;
    let exported = source
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("the extract");
    let extract = openehr_its::json::from_canonical_value(&exported).expect("a typed EXTRACT");
    target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("the import");
    let imported = version(&target, ehr, &uid).await;
    assert_eq!(imported["_type"], "IMPORTED_VERSION");
    assert_whole(&imported["item"]);
}

/// Each archive form, from the cold tier.
#[tokio::test]
async fn an_archive_keeps_them() {
    let (_source_db, _, source) = repository().await;
    let ehr = create_ehr(&source).await;
    let (uid, _) = committed(&source, ehr, stated()).await;
    source.archive_ehrs(&[ehr]).await.expect("the cold tier");
    for spec in [ExportSpec::canonical_json(1), ExportSpec::canonical_xml(1)] {
        let (_target_db, _, target) = repository().await;
        let dir = archive_dir();
        source
            .export_ehrs(dir.clone(), spec)
            .await
            .expect("the export");
        let reports = target.load_ehrs(dir).await.expect("the load");
        assert!(reports.is_empty(), "{reports:?}");
        assert_whole(&version(&target, ehr, &uid).await);
    }
}
