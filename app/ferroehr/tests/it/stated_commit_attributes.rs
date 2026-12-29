// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every attribute a sender states beside the text of a change type or a
//! lifecycle state is served as it was committed (#8567, #8623).
//!
//! RM `data_types` gives a `DV_CODED_TEXT` the `mappings`, `formatting`,
//! `hyperlink`, `language` and `encoding` of `DV_TEXT`, and its code the
//! `preferred_term` of `CODE_PHRASE`.

use std::sync::Arc;

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::signature::config::{Mode, SigningConfig, VerifyOnRead};
use ferroehr::versioning::signature::signer::Signer;
use openehr_its::rest::generated::common::UpdateAudit;
use openehr_rm::prelude::{Composition, Extract};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::admin_fixture::{archive_dir, repository};
use crate::fixtures::{
    attestation_by, change_type, commit_audit, composition, create_ehr, first_version_uid, object,
    uv, vo_of,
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
    let mut creation = change_type("249", "creation");
    creation["language"] = english["language"].clone();
    let mut body = stated();
    body["versions"][0]["lifecycle_state"] = english.clone();
    body["versions"][0]["commit_audit"]["change_type"] = creation.clone();
    let (uid, _) = committed(&svc, ehr, body).await;
    let read = version(&svc, ehr, &uid).await;
    assert_eq!(read["lifecycle_state"], english);
    assert_eq!(read["commit_audit"]["change_type"], creation);
}

/// A write of one version outside a CONTRIBUTION request, with its change type
/// [`whole`].
fn direct() -> WriteRequest<Composition> {
    let mut write: WriteRequest<_> = uv(&composition("c"), "249", None);
    let stated = openehr_its::json::from_canonical_value(&whole("249", "aanmaak"));
    let mut audit = write.audit.take().expect("the fixture states an audit");
    if let UpdateAudit::UpdateAudit(audit) = &mut audit {
        audit.change_type = stated.expect("a DV_CODED_TEXT");
    }
    write.audit = Some(audit);
    write
}

/// How many rows `table` holds.
async fn rows(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
        .fetch_one(pool)
        .await
        .expect("the count")
}

/// What an audit states is erased with it (GDPR Art. 17), in either domain.
#[tokio::test]
async fn an_erasure_takes_them_along() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let kept = create_ehr(&svc).await;
    for ehr in [ehr, kept] {
        let written = svc
            .create_composition(ehr, direct())
            .await
            .expect("the composition");
        let read = version(&svc, ehr, &written.version_uid()).await;
        assert_eq!(
            read["commit_audit"]["change_type"],
            whole("249", "aanmaak"),
            "a direct write"
        );
    }
    let mut body = stated();
    body["versions"][0]["attestations"] = json!([]);
    committed(&svc, ehr, body).await;
    assert_eq!(rows(&pool, "clinical.commit_audit_stated").await, 4);
    svc.admin_ehr_delete(ehr).await.expect("the erasure");
    assert_eq!(rows(&pool, "clinical.commit_audit_stated").await, 1);

    let mut body = stated();
    body["versions"][0]["data"] = crate::service_demographic::person("Synthetic");
    let answered = svc
        .demographic_contribution_create(body)
        .await
        .expect("the CONTRIBUTION commits")
        .body;
    assert_eq!(rows(&pool, "party.commit_audit_stated").await, 2);
    svc.physical_party_delete(object(first_version_uid(&answered)))
        .await
        .expect("the erasure");
    assert_eq!(rows(&pool, "party.commit_audit_stated").await, 0);
}

/// A version and what its audit states are committed together or not at all.
#[tokio::test]
async fn a_version_is_not_stored_without_them() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let before = rows(&pool, "clinical.version").await;
    sqlx::query("ALTER TABLE clinical.commit_audit_stated ADD CHECK (false)")
        .execute(&pool)
        .await
        .expect("a table that takes no row");
    let alone = svc.create_composition(ehr, direct()).await;
    assert!(alone.is_err(), "a direct write");
    let set = Box::pin(svc.create_ehr_contribution(ehr, stated())).await;
    assert!(set.is_err(), "a CONTRIBUTION");
    assert_eq!(rows(&pool, "clinical.version").await, before);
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
    let extract =
        openehr_its::json::from_canonical_value::<Extract>(&exported).expect("a typed EXTRACT");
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

/// One attestation given to a version after its commit, and the CONTRIBUTION that
/// brought it.
#[tokio::test]
async fn an_attestation_added_later_keeps_them() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut plain = stated();
    plain["versions"][0]["attestations"] = json!([]);
    let (uid, _) = committed(&svc, ehr, plain).await;
    let mut attestation = attestation_by("reviewer", "authorised", false);
    attestation["change_type"] = whole("666", "bekrachtiging");
    let mut audit = commit_audit("666", "attestation", "reviewer");
    audit["change_type"] = whole("666", "ondertekening");
    let body = json!({
        "audit": audit,
        "versions": [{
            "preceding_version_uid": { "value": uid },
            "lifecycle_state": whole("532", "volledig"),
            "commit_audit": audit,
            "attestations": [attestation]
        }]
    });
    let answered = Box::pin(svc.create_ehr_contribution(ehr, body))
        .await
        .expect("the attestation commits")
        .body;
    assert_eq!(
        answered["audit"]["change_type"],
        whole("666", "ondertekening")
    );
    assert_whole(&version(&svc, ehr, &uid).await);
}

/// A party is kept in the demographic domain, by its own tables.
#[tokio::test]
async fn a_party_version_and_its_contribution_serve_them() {
    let (_db, _pool, svc) = repository().await;
    let mut body = stated();
    body["versions"][0]["data"] = crate::service_demographic::person("Synthetic");
    let answered = svc
        .demographic_contribution_create(body)
        .await
        .expect("the CONTRIBUTION commits")
        .body;
    let uid = first_version_uid(&answered);
    let read = svc
        .versioned_party_version_get_by_id(object(vo_of(&uid)), crate::fixtures::tree(&uid))
        .await
        .expect("the version reads")
        .body;
    assert_whole(&read);
    let contribution = answered["uid"]["value"]
        .as_str()
        .expect("a CONTRIBUTION uid")
        .parse()
        .expect("a uuid");
    let kept = svc
        .demographic_contribution_get(contribution)
        .await
        .expect("the CONTRIBUTION reads")
        .body;
    assert_eq!(kept["audit"]["change_type"], whole("249", "nieuwe inbreng"));
}

/// The signature covers what is served (RM common master06 §Digital Signature), so a
/// strict read verifies.
#[tokio::test]
async fn a_signed_version_verifies_with_them() {
    let (_db, pool, _) = repository().await;
    let signer = Signer::from_config(&SigningConfig {
        enabled: true,
        mode: Mode::Digest,
        key_file: None,
        key_passphrase: None,
        key_passphrase_file: None,
        retired_key_files: Vec::new(),
        verify_on_read: Some(VerifyOnRead::Strict),
    })
    .expect("a strict signer");
    let svc =
        FerroEhrService::new(&crate::fixtures::shared_pools(&pool)).with_signer(Arc::new(signer));
    let ehr = create_ehr(&svc).await;
    let (uid, _) = committed(&svc, ehr, stated()).await;
    let read = version(&svc, ehr, &uid).await;
    assert!(read["signature"].is_string());
    assert_whole(&read);
}

/// A character that no XML 1.0 document carries is refused in every attribute, and
/// PostgreSQL stores no NUL.
#[tokio::test]
async fn a_control_character_in_an_attribute_is_refused() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    for bad in ["a\0b", "a\u{1}b"] {
        for at in [
            "/versions/0/lifecycle_state/defining_code/preferred_term",
            "/versions/0/commit_audit/change_type/mappings/0/target/code_string",
            "/versions/0/attestations/0/change_type/formatting",
            "/audit/change_type/hyperlink/value",
        ] {
            let mut body = stated();
            *body.pointer_mut(at).expect("the attribute") = json!(bad);
            let refused = Box::pin(svc.create_ehr_contribution(ehr, body)).await;
            assert!(
                matches!(refused, Err(ServiceError::Unprocessable { .. })),
                "{at} {bad:?}: {refused:?}"
            );
        }
    }
}

/// A query answers the terminology id the version is served with (BASE
/// `TERMINOLOGY_ID`: a name and the version of it).
#[tokio::test]
async fn a_query_answers_the_terminology_that_was_stated() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut body = stated();
    for at in ["lifecycle_state", "commit_audit/change_type"] {
        let at = format!("/versions/0/{at}/defining_code/terminology_id/value");
        *body.pointer_mut(&at).expect("the id") = json!("openehr(3.1.0)");
    }
    let (released, _) = committed(&svc, ehr, body).await;
    let mut plain = stated();
    plain["versions"][0]["lifecycle_state"] = change_type("532", "complete");
    plain["versions"][0]["commit_audit"] = commit_audit("249", "creation", "author");
    let (unreleased, _) = committed(&svc, ehr, plain).await;
    for path in ["lifecycle_state", "commit_audit/change_type"] {
        let id = format!("v/{path}/defining_code/terminology_id/value");
        for (uid, stated) in [(&released, "openehr(3.1.0)"), (&unreleased, "openehr")] {
            let at = format!("/{path}/defining_code/terminology_id/value");
            let served = version(&svc, ehr, uid).await;
            assert_eq!(served.pointer(&at), Some(&json!(stated)), "{path}");
            let query = format!(
                "SELECT v/uid/value, {id} FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
                 WHERE {id} = '{stated}'"
            );
            let rows = crate::service_aql_version_containment::rows(&svc, &query).await;
            assert_eq!(rows, [json!([uid, stated])], "{query}");
        }
    }
}

/// An import takes over what its source committed, a language openEHR does not list
/// too (RM common master06 §Copying: "the `ORIGINAL_VERSION` instance is never
/// modified").
#[tokio::test]
async fn an_import_judges_no_attribute_and_refuses_what_it_cannot_store() {
    let (_source_db, _, source) = repository().await;
    let ehr = create_ehr(&source).await;
    let (uid, _) = committed(&source, ehr, stated()).await;
    let exported = source
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("the extract");
    let changed = |from: &str, to: &str| {
        let text = exported.to_string();
        assert!(text.contains(from), "{from}");
        let changed: Value = serde_json::from_str(&text.replace(from, to)).expect("an EXTRACT");
        openehr_its::json::from_canonical_value::<Extract>(&changed).expect("a typed EXTRACT")
    };
    let (_target_db, _, target) = repository().await;
    for bad in ["\\u0000", "\\u0001"] {
        let extract = changed("the preferred term", bad);
        let refused = target.import_ehr(None, extract, &Unscoped).await;
        assert!(
            matches!(refused, Err(ServiceError::BadRequest(_))),
            "{bad}: {refused:?}"
        );
    }
    let extract = changed("\"code_string\":\"nl\"", "\"code_string\":\"no-language\"");
    target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("the import");
    let imported = version(&target, ehr, &uid).await;
    for at in ["lifecycle_state", "commit_audit/change_type"] {
        assert_eq!(
            imported.pointer(&format!("/item/{at}/language/code_string")),
            Some(&json!("no-language")),
            "{at}"
        );
    }
}
