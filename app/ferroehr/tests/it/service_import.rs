// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end service tests for the EHR Extract **import** path (`import_ehr` /
//! `import_ehr_extract`) against a real `PostgreSQL` 18 (shared testkit
//! harness).
//!
//! Spec: RM EHR Extract IM master05 (`X_VERSIONED_*`) + RM common
//! `docs/specs/openehr/RM/docs/common/master06-change_control_package.adoc`
//! §Copying (`IMPORTED_VERSION` semantics, Cases 1/2/3) + §Committal and
//! Audits. The acceptance properties:
//!
//! 1. **Whole-EHR clone** (`import_ehr`) replays a whole-EHR export into an
//!    empty target, reusing the source EHR id when none is given (master06
//!    §Copying Case 1: "the newly created EHR should re-use the EHR identifier
//!    from the source system"), or a caller-provided fixed id (the same
//!    patient in another EHR system). Each imported version keeps
//!    the wrapped `ORIGINAL_VERSION`'s identity (`OBJECT_VERSION_ID`) and data
//!    verbatim — so reading the clone's `EHR_STATUS` returns byte-identical
//!    canonical JSON to the source's.
//! 2. **A duplicate target id** is `ehr_create_fail_duplicate_id` (`import_ehr`
//!    imports into an *empty* target).
//! 3. **Extract import into an existing EHR** (`import_ehr_extract`) lands a new
//!    versioned object (master06 §Copying Case 2: first receipt of an item
//!    clones its `VERSIONED_OBJECT` with the received `uid.object_id()`);
//!    re-importing the same trunk version is a conflict.
//! 4. **The clone is a complete, first-class local EHR**: `EHR.ehr_access` is
//!    1..1 (RM ehr `ehr.adoc` invariant `Ehr_access_valid`; master04 §EHR
//!    Creation — "a root EHR object, an EHR Status object, and an EHR Access
//!    object … created and committed in a Contribution"), so an extract that
//!    carries no `EHR_ACCESS` is completed with the local default; and the
//!    imported `EHR_STATUS.subject` is promoted, so the clone is found by the
//!    subject lookup (`operations/ehr_get_by_subject.yaml`) and bound by the
//!    one-EHR-per-subject rule (RM ehr master04 §EHR Status) like any other EHR.

use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use std::sync::Arc;

use serde_json::{Value, json};

use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use openehr_rm::v1_2::ehr_extract::common::extract_spec::ExtractSpec;

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::{Clash, Invalid, Malformed, Missing, Refusal};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::ehr_index::types::SubjectRef;

use crate::fixtures::commit_audit;
use crate::fixtures::db_now;
use crate::fixtures::status_for_subject;
use crate::fixtures::{composition, uv};
use crate::fixtures::{find_by_xtype, seed_extract_ehr};
use crate::typed_body::typed;
use ferroehr::versioning::signature::config::{Mode, SigningConfig, VerifyOnRead};
use ferroehr::versioning::signature::signer::Signer;

/// The `EXTRACT` of an `export_ehr`, as a typed [`Extract`]
/// (the wire shape the import calls receive).
async fn export_one(svc: &FerroEhrService, ehr: ferroehr::ids::EhrId) -> Extract {
    let exported = svc.export_ehr(ehr, &Unscoped).await.expect("export_ehrs");
    openehr_its::json::from_canonical_value::<Extract>(&exported)
        .expect("EXTRACT deserializes into the typed RM model")
}

/// How many content items of an extract wrap the given `X_VERSIONED_*` `_type`.
fn count_by_xtype(extract: &Value, xtype: &str) -> usize {
    extract["chapters"][0]["items"]
        .as_array()
        .expect("chapter items")
        .iter()
        .filter(|it| it["item"]["_type"] == json!(xtype))
        .count()
}

/// The same extract with every `X_VERSIONED_EHR_ACCESS` content item removed —
/// the export of a source that holds no `EHR_ACCESS`, or one filtered out en
/// route.
fn without_ehr_access(extract: &Value) -> Extract {
    let mut raw = extract.clone();
    let items: Vec<Value> = raw["chapters"][0]["items"]
        .as_array()
        .expect("chapter items")
        .iter()
        .filter(|it| it["item"]["_type"] != json!("X_VERSIONED_EHR_ACCESS"))
        .cloned()
        .collect();
    raw["chapters"][0]["items"] = Value::Array(items);
    openehr_its::json::from_canonical_value::<Extract>(&raw).expect("EXTRACT without EHR_ACCESS")
}

/// [`status_for_subject`] with an explicit namespace (the extract rewrite
/// normalizes carried refs to `"local"` — EHR Extract master09 §Creation
/// Semantics — so conflict fixtures must name it).
fn status_for_subject_in(subject_id: &str, namespace: &str) -> Value {
    let mut status = status_for_subject(subject_id);
    status["subject"]["external_ref"]["namespace"] = json!(namespace);
    status
}

#[tokio::test]
async fn import_ehr_clone_into_fresh_target_reuses_source_id() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let source_status = source
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("source status");

    // No fixed id → the clone reuses the source EHR id (master06 §Copying Case 1).
    let extract = export_one(&source, ehr).await;
    target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("import_ehr");

    // The clone exists under the *same* EHR id in the target, which holds no
    // other EHR.
    let target_status = target
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("cloned status readable under the reused ehr_id");

    // The wrapped ORIGINAL_VERSION was preserved verbatim: identical uid
    // (OBJECT_VERSION_ID) and data ("the ORIGINAL_VERSION instance is never
    // modified", master06 §Copying).
    assert_eq!(
        target_status, source_status,
        "cloned EHR_STATUS must be byte-identical to the source (uid + data preserved)"
    );
    assert_eq!(
        target_status["is_modifiable"],
        json!(false),
        "the latest (v2) EHR_STATUS was imported, is_modifiable = false"
    );

    // The clone also carries the source's EHR_ACCESS and directory FOLDER.
    let re_export = target
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("re-export clone");
    for xtype in [
        "X_VERSIONED_EHR_STATUS",
        "X_VERSIONED_EHR_ACCESS",
        "X_VERSIONED_FOLDER",
    ] {
        assert!(
            find_by_xtype(&re_export, xtype).is_some(),
            "clone must carry {xtype}"
        );
    }
    // Exactly one: an extract that already carries an EHR_ACCESS is never given
    // a second, locally bootstrapped one (EHR.ehr_access is 1..1 — RM ehr
    // `ehr.adoc` invariant `Ehr_access_valid`).
    assert_eq!(
        count_by_xtype(&re_export, "X_VERSIONED_EHR_ACCESS"),
        1,
        "the carried EHR_ACCESS is the only one"
    );
}

#[tokio::test]
async fn import_ehr_without_ehr_access_bootstraps_the_mandatory_default() {
    // RM ehr `ehr.adoc` invariant `Ehr_access_valid` makes `EHR.ehr_access`
    // 1..1, and master04 §EHR Creation requires that creating an EHR yields "a
    // root EHR object, an EHR Status object, and an EHR Access object …
    // created and committed in a Contribution". An extract that carries no
    // EHR_ACCESS must therefore be completed locally — otherwise the clone
    // violates the invariant permanently and its served EHR body omits the
    // mandatory reference.
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    assert_eq!(
        count_by_xtype(&exported, "X_VERSIONED_EHR_ACCESS"),
        1,
        "fixture: the source export carries an EHR_ACCESS to strip"
    );
    target
        .import_ehr(None, without_ehr_access(&exported), &Unscoped)
        .await
        .expect("import an extract with no EHR_ACCESS");

    // The served EHR body carries the mandatory ehr_access reference.
    let body =
        openehr_its::json::to_canonical_value(&target.ehr_read(ehr).await.expect("EHR body").body);
    assert_eq!(body["ehr_access"]["_type"], json!("OBJECT_REF"));
    assert_eq!(body["ehr_access"]["type"], json!("VERSIONED_EHR_ACCESS"));
    assert!(
        body["ehr_access"]["id"]["value"]
            .as_str()
            .is_some_and(|v| !v.is_empty()),
        "the ehr_access ref names the VERSIONED_EHR_ACCESS, got {body:#}"
    );

    // And the container really exists — one locally created first version.
    let re_export = target
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("re-export clone");
    assert_eq!(
        count_by_xtype(&re_export, "X_VERSIONED_EHR_ACCESS"),
        1,
        "exactly one bootstrapped EHR_ACCESS"
    );
    let access =
        find_by_xtype(&re_export, "X_VERSIONED_EHR_ACCESS").expect("bootstrapped EHR_ACCESS");
    let versions = access["item"]["versions"]
        .as_array()
        .expect("EHR_ACCESS versions");
    assert_eq!(versions.len(), 1, "the bootstrap commits one version");
    let version_uid = versions[0]["uid"]["value"]
        .as_str()
        .expect("version uid.value");
    assert!(
        version_uid.ends_with("::1"),
        "the bootstrapped EHR_ACCESS is a first version, got {version_uid}"
    );
    assert_eq!(versions[0]["data"]["_type"], json!("EHR_ACCESS"));
    // The default is an archetype root (RM ehr `ehr_access.adoc`
    // `Is_archetype_root`; RM common `locatable.adoc` `Archetyped_valid`).
    assert!(
        versions[0]["data"]["archetype_details"].is_object(),
        "the default EHR_ACCESS carries its ARCHETYPED block, got {:#}",
        versions[0]["data"]
    );
}

#[tokio::test]
async fn import_ehr_promotes_the_subject_for_lookup_and_uniqueness() {
    // An imported EHR is a full local EHR: its EHR_STATUS.subject is promoted,
    // so the clone is found by the subject lookup
    // (`operations/ehr_get_by_subject.yaml`) and holds the subject against a
    // later create (one EHR per subject — RM ehr master04 §EHR Status).
    let (_source_db, source) = crate::fixtures::service().await;
    let target_db = testkit::db().await.expect("testkit database");
    let target = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &target_db.pool(),
    ))
    .with_ehr_index(EhrIndexProvider::Local);

    let ehr = Box::pin(source.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject("patient-import-1"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("source EHR for the subject");
    let extract = export_one(&source, ehr).await;
    target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("import_ehr");

    // The extract normalizes every OBJECT_REF-family namespace to "local"
    // (EHR Extract master09 §Creation Semantics: "rewriting its
    // OBJECT_REFs so that namespace = \"local\""), so the imported
    // subject is patient-import-1@local — the promoted columns follow
    // the STORED status, exactly as the fix requires.
    let subject = SubjectRef::person("patient-import-1", "local");
    let found = crate::fixtures::subject_ehr_ids(&target, &subject.id, &subject.namespace).await;
    assert!(
        !found.is_empty(),
        "the imported clone must be visible to the subject lookup"
    );
    assert_eq!(found.len(), 1, "one EHR per subject");
    assert_eq!(found[0], ehr.to_string());

    // The subject is now taken in the target — under the "local" namespace
    // the extract normalized it to — so a later create naming that same
    // (id, namespace) pair is a 409.
    let dup = Box::pin(target.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject_in("patient-import-1", "local"),
    )))))
    .await
    .map(|(id, _)| id);
    assert!(
        matches!(
            dup,
            Err(ServiceError::Conflict(Refusal {
                kind: Clash::EhrForSubject,
                ..
            }))
        ),
        "an EHR for a subject an imported clone already holds must 409, got {dup:?}"
    );
}

#[tokio::test]
async fn import_ehr_conflicting_subject_is_rejected_and_rolled_back() {
    // Importing a clone of a subject this repository already holds under
    // another EHR is a conflict, not a silent duplicate (one EHR per subject —
    // RM ehr master04 §EHR Status); the whole import transaction rolls back.
    let (_source_db, source) = crate::fixtures::service().await;
    let target_db = testkit::db().await.expect("testkit database");
    let target = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &target_db.pool(),
    ))
    .with_ehr_index(EhrIndexProvider::Local);

    // The import will carry the subject under namespace "local" (the
    // extract's master09 §Creation Semantics OBJECT_REF rewrite), so the
    // pre-existing holder must own it under that namespace to collide.
    let owner = Box::pin(target.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject_in("patient-import-2", "local"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("the target already holds the subject");
    let ehr = Box::pin(source.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject("patient-import-2"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("source EHR for the same subject");
    let extract = export_one(&source, ehr).await;

    let err = target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect_err("importing a subject the target already holds must be rejected");
    assert!(matches!(&err, ServiceError::Conflict(r) if r.kind == Clash::EhrForSubject));
    assert!(
        err.message().contains("patient-import-2") && !err.message().contains(&owner.to_string()),
        "the error names the subject and never the EHR that holds it, got: {}",
        err.message()
    );

    // Rolled back: the clone left nothing behind, and the owner is untouched.
    assert!(
        !crate::fixtures::ehr_exists(&target, ehr).await,
        "a rejected import must not leave a partial EHR"
    );
    let found = crate::fixtures::subject_ehr_ids(&target, "patient-import-2", "local").await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0], owner.to_string());
}

#[tokio::test]
async fn import_ehr_into_fixed_fresh_id() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let source_status = source
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("source status");

    // A caller-provided fixed id (the same patient in another EHR system): the
    // clone lands under `fixed`, not the source id.
    let fixed = ferroehr::ids::EhrId(uuid::Uuid::now_v7());
    let extract = export_one(&source, ehr).await;
    target
        .import_ehr(Some(fixed), extract, &Unscoped)
        .await
        .expect("import_ehr with a fixed id");

    // The source id does not exist in the target; the fixed id does.
    assert!(matches!(
        target
            .export_ehr(ehr, &Unscoped)
            .await
            .expect_err("source id absent in target"),
        ServiceError::NotFound(r) if r.kind == Missing::Ehr
    ));
    let mut target_status = target
        .ehr_object(fixed, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("status under the fixed id");

    // The versioned-object identity (uid) is preserved regardless of the target
    // EHR id (the OBJECT_VERSION_ID's object_id is the EHR_STATUS container, not
    // the EHR): data + uid match the source exactly.
    assert_eq!(target_status, source_status);
    target_status.as_object_mut().unwrap().remove("uid");
    assert_eq!(target_status["is_modifiable"], json!(false));
}

/// An extract whose `EHR_ACCESS` carries `access_directives` settings that
/// break an invariant is refused with `400` naming it, and the same extract
/// with settings that hold imports: a stored copy would hold the EHR closed.
#[tokio::test]
async fn import_ehr_refuses_access_settings_that_do_not_parse() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, svc) = crate::fixtures::service().await;
    let ehr = seed_extract_ehr(&source).await.0;
    let exported = openehr_its::json::to_canonical_value(&export_one(&source, ehr).await);
    let with_settings = |default_access: &str| -> Extract {
        let mut raw = exported.clone();
        for item in raw["chapters"][0]["items"]
            .as_array_mut()
            .expect("chapter items")
        {
            if item["item"]["_type"] == json!("X_VERSIONED_EHR_ACCESS") {
                for version in item["item"]["versions"].as_array_mut().expect("versions") {
                    version["data"]["settings"] = json!({
                        "_type": "ACCESS_DIRECTIVE_SETTINGS",
                        "default_access": { "_type": "DV_CODED_TEXT", "value": default_access,
                            "defining_code": { "_type": "CODE_PHRASE",
                                "terminology_id": { "_type": "TERMINOLOGY_ID",
                                    "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                                "code_string": default_access } }
                    });
                }
            }
        }
        openehr_its::json::from_canonical_value::<Extract>(&raw).expect("EXTRACT with settings")
    };

    let refused = svc
        .import_ehr(
            Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
            with_settings("bogus"),
            &Unscoped,
        )
        .await
        .expect_err("settings that break an invariant are refused");
    assert!(
        matches!(&refused, ServiceError::Unprocessable { violation, .. }
            if violation.to_string().contains("ACCESS_DIRECTIVE_SETTINGS.Default_access_valid")),
        "a 422 naming the invariant: {refused:?}"
    );
    svc.import_ehr(
        Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
        with_settings("restricted"),
        &Unscoped,
    )
    .await
    .expect("settings that parse import");
}

/// An extract whose head `EHR_STATUS` or `EHR_ACCESS` version is a deletion
/// is refused `400`: both are 1..1 (RM ehr `ehr.adoc`), so an import deletes
/// neither.
#[tokio::test]
async fn import_ehr_refuses_a_deleted_mandatory_object() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, svc) = crate::fixtures::service().await;
    let ehr = seed_extract_ehr(&source).await.0;
    let exported = openehr_its::json::to_canonical_value(&export_one(&source, ehr).await);
    for wrapper in ["X_VERSIONED_EHR_ACCESS", "X_VERSIONED_EHR_STATUS"] {
        let mut raw = exported.clone();
        for item in raw["chapters"][0]["items"]
            .as_array_mut()
            .expect("chapter items")
        {
            if item["item"]["_type"] == json!(wrapper) {
                let versions = item["item"]["versions"].as_array_mut().expect("versions");
                let head = versions.last_mut().expect("a version");
                head["lifecycle_state"]["value"] = json!("deleted");
                head["lifecycle_state"]["defining_code"]["code_string"] = json!("523");
                head.as_object_mut().expect("a version").remove("data");
            }
        }
        let extract =
            openehr_its::json::from_canonical_value::<Extract>(&raw).expect("EXTRACT decodes");
        let refused = svc
            .import_ehr(
                Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
                extract,
                &Unscoped,
            )
            .await
            .expect_err("a deleted mandatory object is refused");
        assert!(
            matches!(&refused, ServiceError::BadRequest(_)) && refused.message().contains("1..1"),
            "{wrapper}: {refused:?}"
        );
    }
}

/// An extract whose head `EHR_ACCESS` version, the one the import puts in
/// force, has a directive naming a party neither this CDR nor the extract
/// holds is refused with the `422` a CONTRIBUTION writing it gets, naming the
/// directive and the party, and so is a head gate-keeper naming one; the same
/// directive and gate-keeper in an earlier version, the record of what was in
/// force then, import (#5517).
#[tokio::test]
async fn import_ehr_refuses_a_head_directive_naming_an_unknown_party() {
    const NOBODY: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f99";
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, svc) = crate::fixtures::service().await;
    let ehr = seed_extract_ehr(&source).await.0;
    let term = |code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID",
                    "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                "code_string": code } })
    };
    let provision = |code: &str| {
        let mut value = term(code);
        value["defining_code"]["terminology_id"]["value"] = serde_json::json!(
            openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE
        );
        value
    };
    let open = json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "default_access": term("open") });
    let versions = source
        .ehr_access_versions(ehr)
        .await
        .expect("the EHR_ACCESS versions");
    let (first, _) = versions.first().expect("the default EHR_ACCESS");
    source
        .commit_ehr_access_settings(ehr, first, open.clone())
        .await
        .expect("a second EHR_ACCESS version");
    let exported = openehr_its::json::to_canonical_value(&export_one(&source, ehr).await);
    let naming_nobody = json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS",
        "default_access": term("open"),
        "directives": [{ "_type": "ACCESS_DIRECTIVE",
            "name": { "_type": "DV_TEXT", "value": "consent" }, "archetype_node_id": "at0001",
            "kind": term("consent"), "effect": provision("permit"), "emergency_override": false,
            "applies_to": [{ "party": { "_type": "PARTY_REF", "namespace": "demographic",
                "type": "PERSON", "id": { "_type": "HIER_OBJECT_ID", "value": NOBODY } } }] }] });
    // The export carries the newest version only; the version it supersedes
    // goes beside it, as an extract carrying the whole history would hold it.
    let mut exported = exported;
    for item in exported["chapters"][0]["items"]
        .as_array_mut()
        .expect("chapter items")
    {
        if item["item"]["_type"] == json!("X_VERSIONED_EHR_ACCESS") {
            let head = item["item"]["versions"][0].clone();
            let head_uid = head["uid"]["value"].as_str().expect("a version uid");
            assert!(head_uid.ends_with("::2"), "{head_uid}");
            let mut older = head.clone();
            older["uid"]["value"] = json!(format!("{}1", head_uid.trim_end_matches('2')));
            if let Some(older) = older.as_object_mut() {
                older.remove("preceding_version_uid");
            }
            older["commit_audit"]["change_type"]["value"] = json!("creation");
            older["commit_audit"]["change_type"]["defining_code"]["code_string"] = json!("249");
            item["item"]["versions"] = json!([older, head]);
            item["item"]["extract_version_count"] = json!(2);
        }
    }
    let kept_by_nobody = json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS",
        "default_access": term("open"),
        "gate_keepers": [{ "_type": "PARTY_IDENTIFIED", "external_ref": {
            "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": NOBODY } } }] });
    // The extract with the EHR_ACCESS version of trunk `trunk` carrying `settings`.
    let carrying_in = |trunk: &str, settings: &Value| -> Extract {
        let mut raw = exported.clone();
        let mut found = false;
        for item in raw["chapters"][0]["items"]
            .as_array_mut()
            .expect("chapter items")
        {
            if item["item"]["_type"] == json!("X_VERSIONED_EHR_ACCESS") {
                for version in item["item"]["versions"].as_array_mut().expect("versions") {
                    let uid = version["uid"]["value"].as_str().expect("a version uid");
                    if uid.ends_with(&format!("::{trunk}")) {
                        version["data"]["settings"] = settings.clone();
                        found = true;
                    }
                }
            }
        }
        assert!(
            found,
            "the extract carries EHR_ACCESS version {trunk}: {}",
            raw["chapters"][0]["items"]
        );
        openehr_its::json::from_canonical_value::<Extract>(&raw).expect("EXTRACT with a directive")
    };

    let refused = svc
        .import_ehr(
            Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
            carrying_in("2", &naming_nobody),
            &Unscoped,
        )
        .await
        .expect_err("a head directive naming nobody is refused");
    let detail = format!("{refused:?}");
    assert!(
        matches!(&refused, ServiceError::Unprocessable { .. }),
        "a 422: {refused:?}"
    );
    assert!(
        detail.contains("directives[0]") && detail.contains("applies_to[0].party"),
        "the directive and the attribute are named: {detail}"
    );
    assert!(detail.contains(NOBODY), "the party is named: {detail}");
    let refused = svc
        .import_ehr(
            Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
            carrying_in("2", &kept_by_nobody),
            &Unscoped,
        )
        .await
        .expect_err("a head gate-keeper naming nobody is refused");
    let detail = format!("{refused:?}");
    assert!(
        matches!(&refused, ServiceError::Unprocessable { .. })
            && detail.contains("gate_keepers[0]")
            && detail.contains(NOBODY),
        "a 422 naming the gate-keeper: {detail}"
    );
    let mut both = naming_nobody.clone();
    both["gate_keepers"] = kept_by_nobody["gate_keepers"].clone();
    svc.import_ehr(
        Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
        carrying_in("1", &both),
        &Unscoped,
    )
    .await
    .expect("an earlier version naming nobody imports");
}

#[tokio::test]
async fn import_ehr_duplicate_target_is_rejected() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = seed_extract_ehr(&svc).await.0;

    // import_ehr imports into an *empty* target; a fixed id that already exists
    // is `ehr_create_fail_duplicate_id`.
    let extract = export_one(&svc, ehr).await;
    let err = svc
        .import_ehr(Some(ehr), extract, &Unscoped)
        .await
        .expect_err("duplicate target EHR id must be rejected");
    assert!(matches!(&err, ServiceError::Conflict(r) if r.kind == Clash::DuplicateEhrId));
}

#[tokio::test]
async fn import_ehr_extract_adds_a_versioned_object_and_rejects_re_import() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let src_ehr = seed_extract_ehr(&source).await.0;

    // A FOLDER-only extract (item_list restricts to the directory container),
    // so importing it into an existing EHR that has no directory is a clean
    // Case-2 create (no EHR_STATUS/EHR_ACCESS singleton clash).
    let whole = source
        .export_ehr(src_ehr, &Unscoped)
        .await
        .expect("whole export");
    let folder_vo = find_by_xtype(&whole, "X_VERSIONED_FOLDER").expect("folder in export")["item"]
        ["uid"]["value"]
        .as_str()
        .expect("folder vo uid")
        .to_owned();
    let source_folder_data =
        find_by_xtype(&whole, "X_VERSIONED_FOLDER").unwrap()["item"]["versions"][0]["data"].clone();

    let spec: ExtractSpec = openehr_its::json::from_canonical_value(&json!({
        "_type": "EXTRACT_SPEC",
        "manifest": {
            "_type": "EXTRACT_MANIFEST",
            "entities": [ {
                "_type": "EXTRACT_ENTITY_MANIFEST",
                "extract_id_key": src_ehr.to_string(),
                "ehr_id": src_ehr.to_string(),
                "other_ids": [],
                "item_list": [ {
                    "_type": "OBJECT_REF",
                    "namespace": "local",
                    "type": "VERSIONED_FOLDER",
                    "id": { "_type": "HIER_OBJECT_ID", "value": folder_vo }
                } ]
            } ]
        },
        "extract_type": {
            "_type": "DV_CODED_TEXT",
            "value": "openehr-ehr",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "openehr-ehr"
            }
        },
        "include_multimedia": true,
        "priority": 0,
        "link_depth": 0,
        "criteria": []
    }))
    .expect("EXTRACT_SPEC");

    let folder_exported = source
        .export_ehr_extracts(spec, &Unscoped)
        .await
        .expect("folder-only export");
    let folder_extract: Extract =
        openehr_its::json::from_canonical_value(&folder_exported).expect("folder EXTRACT");

    // A fresh target EHR (its own EHR_STATUS/EHR_ACCESS, no directory yet).
    let tgt_ehr = crate::fixtures::create_ehr(&target).await;
    target
        .import_ehr_extract(tgt_ehr, folder_extract.clone(), &Unscoped)
        .await
        .expect("import the FOLDER into the existing EHR");

    // The target now carries the imported directory FOLDER with the source's data.
    let re_export = target
        .export_ehr(tgt_ehr, &Unscoped)
        .await
        .expect("re-export target");
    let imported_folder =
        find_by_xtype(&re_export, "X_VERSIONED_FOLDER").expect("folder now present in target");
    assert_eq!(
        imported_folder["item"]["versions"][0]["data"], source_folder_data,
        "imported FOLDER data must match the source"
    );

    // Re-importing the same trunk version of the same container is a conflict
    // (trunk-only; the container already has that version).
    let err = target
        .import_ehr_extract(tgt_ehr, folder_extract, &Unscoped)
        .await
        .expect_err("re-import of the same version must be rejected");
    assert!(matches!(&err, ServiceError::Conflict(r) if r.kind == Clash::State));
}

/// The `IMPORTED_VERSION` semantics of RM common master06 §Committal and Audits:
/// "Both the contribution and `commit_audit` of the latter object correspond to
/// the local act of committal, while the knowledge of the original Contribution
/// and committal are retained inside the wrapped `ORIGINAL_VERSION` instance."
#[tokio::test]
async fn an_imported_version_serves_the_wrapper_and_wrapped_split() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let source_version = find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS")
        .expect("exported EHR_STATUS")["item"]["versions"][0]
        .clone();
    assert_eq!(
        source_version["_type"],
        json!("ORIGINAL_VERSION"),
        "fixture: a locally created source version is an ORIGINAL_VERSION"
    );
    let source_uid = source_version["uid"]["value"]
        .as_str()
        .expect("source version uid")
        .to_owned();
    let (vo_id, version) = {
        let mut parts = source_uid.splitn(3, "::");
        let vo: &str = parts.next().expect("object_id");
        let _system = parts.next().expect("creating_system_id");
        (
            ferroehr::ids::VoId(vo.parse().expect("vo uuid")),
            parts.next().expect("version_tree_id").to_owned(),
        )
    };

    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr");

    let served = target
        .ehr_object_version_envelope(ehr, EhrObject::Status, vo_id, &version)
        .await
        .expect("the imported version reads back")
        .body;

    // The wrapper.
    assert_eq!(
        served["_type"],
        json!("IMPORTED_VERSION"),
        "a copied version is committed as an IMPORTED_VERSION (master06 §Copying), got {served:#}"
    );
    assert_eq!(
        served["commit_audit"]["change_type"]["defining_code"]["code_string"],
        json!("249"),
        "master06 §Contributions, import of item: the wrapper's change_type is 249|creation|"
    );
    assert_eq!(
        served["contribution"]["type"],
        json!("CONTRIBUTION"),
        "the wrapper names the LOCAL import CONTRIBUTION"
    );

    // The wrapped original — never modified (master06 §Copying).
    let item = &served["item"];
    assert_eq!(item["_type"], json!("ORIGINAL_VERSION"));
    assert_eq!(item["uid"]["value"], json!(source_uid.clone()));
    assert_eq!(
        item["contribution"], source_version["contribution"],
        "the wrapped original keeps the SOURCE contribution reference"
    );
    assert_eq!(
        item["commit_audit"], source_version["commit_audit"],
        "the wrapped original keeps the SOURCE commit audit verbatim"
    );
    assert_eq!(item["data"], source_version["data"]);

    // The two acts are genuinely distinct.
    assert_ne!(
        served["contribution"]["id"]["value"], item["contribution"]["id"]["value"],
        "the local import CONTRIBUTION is not the source's"
    );
    assert_ne!(
        served["commit_audit"]["time_committed"]["value"],
        item["commit_audit"]["time_committed"]["value"],
        "the local committal instant is not the source's"
    );
}

/// RM common master06 §Copying: "the commit times always reflect the local
/// (more recent) act of committal, not the original committal … rather than
/// giving the illusion that recently copied Versions were there earlier than
/// the time of local committal." So an imported container's
/// `VERSIONED_OBJECT.time_created` and its revision history's commit audit are
/// the LOCAL import act, never the source's clock. Regression for #1679.
#[tokio::test]
async fn an_imported_container_reports_the_local_chronology() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let source_version = find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS")
        .expect("exported EHR_STATUS")["item"]["versions"][0]
        .clone();
    let source_instant = source_version["commit_audit"]["time_committed"]["value"]
        .as_str()
        .expect("source commit instant")
        .parse::<jiff::Timestamp>()
        .expect("ISO 8601 instant");

    let before_import = db_now(&target_db.pool()).await;
    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr");

    let container = target
        .versioned_ehr_object(ehr, EhrObject::Status)
        .await
        .expect("VERSIONED_EHR_STATUS");
    let time_created =
        openehr_its::json::to_canonical_value(&container.body)["time_created"]["value"]
            .as_str()
            .expect("VERSIONED_OBJECT.time_created")
            .parse::<jiff::Timestamp>()
            .expect("ISO 8601 instant");
    assert!(
        time_created >= before_import,
        "time_created must be the local import instant ({before_import}), got {time_created}"
    );
    assert!(
        time_created > source_instant,
        "time_created must not report the source committal ({source_instant}), got {time_created}"
    );

    // REVISION_HISTORY_ITEM.audits: "there will always be at least one commit
    // audit" (RM common `revision_history_item.adoc` §Attributes) — the commit
    // audit of the version IN THIS CONTAINER, which for an imported version is
    // the IMPORTED_VERSION's own, i.e. the local import act.
    let history = target
        .ehr_object_revision_history(ehr, EhrObject::Status)
        .await
        .map(|r| r.body)
        .expect("REVISION_HISTORY");
    let audit = &history["items"][0]["audits"][0];
    let logged = audit["time_committed"]["value"]
        .as_str()
        .expect("commit instant")
        .parse::<jiff::Timestamp>()
        .expect("ISO 8601 instant");
    assert!(
        logged >= before_import,
        "the revision history logs the local act ({before_import}), got {logged}"
    );
    assert_eq!(
        audit["change_type"]["defining_code"]["code_string"],
        json!("249"),
        "master06 §Contributions, import of item: 249|creation|"
    );
}

/// RM `ehr_extract` `x_versioned_object.adoc` §Attributes types
/// `X_VERSIONED_OBJECT.versions` as `List<ORIGINAL_VERSION<T>>`, and master06
/// §Copying keeps the received original "a faithful copy of its original, no
/// matter how many systems it may be copied through" — so re-exporting an
/// imported EHR reproduces the source's `ORIGINAL_VERSION` exactly, wrapper and
/// all local bookkeeping stripped. Regression for #1679, where the re-export
/// carried the LOCAL contribution reference under the source's identity.
#[tokio::test]
async fn a_re_export_reproduces_the_wrapped_original_verbatim() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr");
    let re_exported = target.export_ehr(ehr, &Unscoped).await.expect("re-export");

    for xtype in ["X_VERSIONED_EHR_STATUS", "X_VERSIONED_FOLDER"] {
        let before =
            find_by_xtype(&exported, xtype).expect("source item")["item"]["versions"].clone();
        let after =
            find_by_xtype(&re_exported, xtype).expect("re-exported item")["item"]["versions"]
                .clone();
        assert_eq!(
            after, before,
            "{xtype}: the re-exported ORIGINAL_VERSION must equal the received one"
        );
    }
}

/// RM common master06 §Digital Signature: "If the object to be serialised is an
/// `IMPORTED_VERSION`, the process is the same — all attributes of the object
/// are serialised and then used to generate a signature. The result will be
/// that the `IMPORTED_VERSION` instance will carry its own signature which
/// signifies the act of importing and making available locally an
/// `ORIGINAL_VERSION` from another system."
#[tokio::test]
async fn a_signed_import_signs_the_wrapper_and_the_read_verifies_it() {
    let (_source_db, source) = crate::fixtures::service().await;
    let target_db = testkit::db().await.expect("testkit database");
    let config = SigningConfig {
        enabled: true,
        mode: Mode::Digest,
        key_file: None,
        key_passphrase: None,
        key_passphrase_file: None,
        retired_key_files: Vec::new(),
        verify_on_read: Some(VerifyOnRead::Strict),
    };
    let signer = Signer::from_config(&config).expect("digest signer");
    let target = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &target_db.pool(),
    ))
    .with_signer(Arc::new(signer));

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let source_version = find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS")
        .expect("exported EHR_STATUS")["item"]["versions"][0]
        .clone();
    let source_uid = source_version["uid"]["value"]
        .as_str()
        .expect("source version uid")
        .to_owned();
    let (vo_id, version) = {
        let mut parts = source_uid.splitn(3, "::");
        let vo: &str = parts.next().expect("object_id");
        let _system = parts.next().expect("creating_system_id");
        (
            ferroehr::ids::VoId(vo.parse().expect("vo uuid")),
            parts.next().expect("version_tree_id").to_owned(),
        )
    };

    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr under a signing deployment");

    // The read is the assertion: under `strict`, a wrapper signature that did
    // not recompute over the served bytes would be an Exception, not a body.
    let served = target
        .ehr_object_version_envelope(ehr, EhrObject::Status, vo_id, &version)
        .await
        .expect("the signed IMPORTED_VERSION verifies on read")
        .body;
    assert_eq!(served["_type"], json!("IMPORTED_VERSION"));
    assert!(
        served["signature"].as_str().is_some_and(|s| !s.is_empty()),
        "the import act signs the wrapper it creates, got {served:#}"
    );
    // The wrapped original keeps whatever signature it arrived with — here the
    // source deployment signed nothing, so it carries none, and it is certainly
    // not this server's wrapper signature.
    assert_ne!(
        served["item"].get("signature"),
        served.get("signature"),
        "the wrapper signature must not be copied onto the wrapped original"
    );
}

/// A cloned EHR keeps the SOURCE `ehr_id` but takes the RECEIVING system's
/// `system_id` — on both routes that can produce a clone.
///
/// RM ehr `master04-ehr_package.adoc` §EHR Identifier Allocation states both
/// halves in one paragraph: "the EHR id should be a copy of the EHR id from the
/// other institution. In all cases, the `EHR._system_id_` value should be set
/// to the value that would normally be used for locally created EHRs. In the
/// case of creating a cloned EHR, the `_system_id_` is from the receiving
/// (cloning) system." RM common `master06-change_control_package.adoc` §Copying
/// says the same of the id half — "the newly created EHR should re-use the EHR
/// identifier from the source system. This establishes the new EHR as an
/// intentional clone."
#[tokio::test]
async fn a_cloned_ehr_keeps_the_source_ehr_id_but_takes_the_local_system_id() {
    const SOURCE_SYSTEM: &str = "sysA.example.org";
    const TARGET_SYSTEM: &str = "sysB.example.org";

    let source_db = testkit::db().await.expect("testkit database");
    let source = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &source_db.pool(),
    ))
    .with_system_id(SOURCE_SYSTEM);
    let target_db = testkit::db().await.expect("testkit database");
    let target = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &target_db.pool(),
    ))
    .with_system_id(TARGET_SYSTEM);

    let ehr = seed_extract_ehr(&source).await.0;
    let source_summary = openehr_its::json::to_canonical_value(
        &source.ehr_read(ehr).await.expect("source summary").body,
    );
    assert_eq!(
        source_summary["system_id"]["value"], SOURCE_SYSTEM,
        "fixture: the source EHR really was created by the other system"
    );

    // Route 1 — the EHR-Extract import (master06 §Copying's first situation).
    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr");
    let clone = openehr_its::json::to_canonical_value(
        &target.ehr_read(ehr).await.expect("clone summary").body,
    );
    assert_eq!(
        clone["ehr_id"], source_summary["ehr_id"],
        "the clone re-uses the source EHR identifier"
    );
    assert_eq!(
        clone["system_id"]["value"], TARGET_SYSTEM,
        "EHR.system_id is the receiving (cloning) system's, never the source's"
    );

    // Route 2 — the released client-supplied-id creation, into another
    // repository: the same id, and again the local system id.
    let third_db = testkit::db().await.expect("testkit database");
    let third = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &third_db.pool(),
    ))
    .with_system_id(TARGET_SYSTEM);
    third
        .create_ehr_with_id_meta(ehr, WriteRequest::new(None))
        .await
        .expect("create with a client-supplied id");
    let by_id =
        openehr_its::json::to_canonical_value(&third.ehr_read(ehr).await.expect("summary").body);
    assert_eq!(by_id["ehr_id"], source_summary["ehr_id"]);
    assert_eq!(
        by_id["system_id"]["value"], TARGET_SYSTEM,
        "a client-supplied EHR id never carries a foreign system_id with it"
    );
}

/// The as-of illusion RM common `master06-change_control_package.adoc` §Copying
/// argues against at length: "a query for the state of a Version container at
/// earlier commit times correctly returns what information existed at that time
/// in that container, rather than giving the illusion that recently copied
/// Versions were there earlier than the time of local committal (as would occur
/// if the original commit time of the `ORIGINAL_VERSION` object was used for
/// comparison purposes in such queries)."
#[tokio::test]
async fn an_as_of_read_before_the_import_does_not_see_the_imported_version() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (target_db, target) = crate::fixtures::service().await;

    // A plain modifiable source EHR (the seeded fixture ends non-modifiable).
    let ehr = crate::fixtures::create_ehr(&source).await;
    let composition_uid = source
        .create_composition(ehr, uv(&composition("as-of"), "249", None))
        .await
        .expect("source composition")
        .version_uid();
    let vo_id: ferroehr::ids::VoId = composition_uid
        .split("::")
        .next()
        .expect("object_id")
        .parse()
        .expect("vo uuid");
    let source_instant = source
        .composition_version_envelope(ehr, composition_uid.parse().expect("ovid"))
        .await
        .expect("source version")
        .body["commit_audit"]["time_committed"]["value"]
        .as_str()
        .expect("source commit instant")
        .to_owned();

    // Everything the source did is now in the past; the import has not run.
    let before_import = db_now(&target_db.pool()).await.to_string();

    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr");

    // At the pre-import instant the container held nothing locally.
    let illusion = target
        .composition_at_time(ehr, vo_id, Some(before_import.clone()))
        .await
        .map(|r| r.body.into_value().expect("the stored COMPOSITION decodes"));
    assert!(
        illusion.is_err(),
        "an as-of read before the local committal must not see the copied version, got {illusion:?}"
    );
    // …while an as-of read now does see it.
    target
        .composition_at_time(ehr, vo_id, None)
        .await
        .map(|r| r.body.into_value().expect("the stored COMPOSITION decodes"))
        .expect("the imported version is current now");
    // The control: the source's own committal instant IS retained, inside the
    // wrapped original (master06 §Committal and Audits), and it precedes the
    // instant the as-of read just refused — so the refusal is chronology, not
    // discarded provenance.
    let served = target
        .composition_version_envelope(ehr, composition_uid.parse().expect("ovid"))
        .await
        .expect("imported version")
        .body;
    assert_eq!(
        served["item"]["commit_audit"]["time_committed"]["value"],
        json!(source_instant),
        "the wrapped original keeps its own (earlier) committal instant"
    );
    assert!(
        source_instant.as_str() < before_import.as_str(),
        "fixture: the source committed before the instant the as-of read refused"
    );
}

/// RM common `master06-change_control_package.adoc` §Committal and Audits:
/// "the `ORIGINAL_VERSION` instance is never modified - it remains a faithful
/// copy of its original, no matter how many systems it may be copied through",
/// and each receiving system commits its own `IMPORTED_VERSION` wrapper whose
/// `commit_audit`/`contribution` "record the local act of committal".
#[tokio::test]
async fn a_two_hop_copy_wraps_at_each_system_over_one_unchanged_original() {
    let db_a = testkit::db().await.expect("testkit database");
    let system_a = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &db_a.pool(),
    ))
    .with_system_id("sysA.example.org");
    let db_b = testkit::db().await.expect("testkit database");
    let system_b = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &db_b.pool(),
    ))
    .with_system_id("sysB.example.org");
    let db_c = testkit::db().await.expect("testkit database");
    let system_c = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &db_c.pool(),
    ))
    .with_system_id("sysC.example.org");

    let ehr = seed_extract_ehr(&system_a).await.0;
    let original = find_by_xtype(
        &system_a.export_ehr(ehr, &Unscoped).await.expect("export A"),
        "X_VERSIONED_EHR_STATUS",
    )
    .expect("exported EHR_STATUS")["item"]["versions"][0]
        .clone();
    let uid = original["uid"]["value"].as_str().expect("uid").to_owned();
    let (vo_id, version) = {
        let mut parts = uid.splitn(3, "::");
        let vo: &str = parts.next().expect("object_id");
        let _system = parts.next().expect("creating_system_id");
        (
            ferroehr::ids::VoId(vo.parse().expect("vo uuid")),
            parts.next().expect("version_tree_id").to_owned(),
        )
    };

    // Hop 1: A → B.
    system_b
        .import_ehr(None, export_one(&system_a, ehr).await, &Unscoped)
        .await
        .expect("import into B");
    let at_b = system_b
        .ehr_object_version_envelope(ehr, EhrObject::Status, vo_id, &version)
        .await
        .expect("the version at B")
        .body;

    // Hop 2: B → C, from B's own re-export.
    system_c
        .import_ehr(None, export_one(&system_b, ehr).await, &Unscoped)
        .await
        .expect("import into C");
    let at_c = system_c
        .ehr_object_version_envelope(ehr, EhrObject::Status, vo_id, &version)
        .await
        .expect("the version at C")
        .body;

    for (system, served) in [("B", &at_b), ("C", &at_c)] {
        assert_eq!(
            served["_type"],
            json!("IMPORTED_VERSION"),
            "system {system} wraps the received version in its own IMPORTED_VERSION"
        );
        assert_eq!(
            served["item"]["_type"],
            json!("ORIGINAL_VERSION"),
            "system {system} wraps the ORIGINAL, never another wrapper"
        );
        assert_eq!(
            served["item"], original,
            "system {system} must carry the original unchanged, however many hops it took"
        );
    }
    // Each hop's wrapper records its OWN act of committal.
    assert_ne!(
        at_b["contribution"]["id"]["value"], at_c["contribution"]["id"]["value"],
        "the two wrappers name two different local CONTRIBUTIONs"
    );
    assert_ne!(
        at_b["commit_audit"]["time_committed"]["value"],
        at_c["commit_audit"]["time_committed"]["value"],
        "the two wrappers record two different local committal instants"
    );
}

/// The `is_original_version(a_ver_id)` half of the
/// `VERSIONED_OBJECT.commit_attestation` precondition
/// (`docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.common.versioned_object.adoc`
/// §Functions: "Attestations can only be added to Original versions"): a
/// `666|attestation|` CONTRIBUTION member naming an `IMPORTED_VERSION` target is
/// refused, with the violation carried as data. The accepting twin — a 666
/// member naming an `ORIGINAL_VERSION` — is
/// `service_contribution::accompanying_attestation_then_standalone_666_attestation`.
#[tokio::test]
async fn attesting_an_imported_version_is_refused() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let imported_uid = find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS")
        .expect("exported EHR_STATUS")["item"]["versions"][0]["uid"]["value"]
        .as_str()
        .expect("source version uid")
        .to_owned();

    target
        .import_ehr(None, export_one(&source, ehr).await, &Unscoped)
        .await
        .expect("import_ehr");

    let attest_contribution = json!({
        "audit": commit_audit("251", "modification", "conformance tester"), "versions": [{
            "preceding_version_uid": { "value": imported_uid },
            "lifecycle_state": {
                "_type": "DV_CODED_TEXT",
                "value": "complete",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "532"
                }
            },
            "commit_audit": {
                "change_type": {
                    "_type": "DV_CODED_TEXT",
                    "value": "attestation",
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                        "code_string": "666"
                    }
                },
                "committer": {
                    "_type": "PARTY_IDENTIFIED",
                    "name": "senior reviewer"
                }
            },
            "attestations": [{
                "_type": "UPDATE_ATTESTATION",
                "change_type": {
                    "_type": "DV_CODED_TEXT",
                    "value": "attestation",
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                        "code_string": "666"
                    }
                },
                "committer": {
                    "_type": "PARTY_IDENTIFIED",
                    "name": "senior reviewer"
                },
                "reason": { "_type": "DV_TEXT", "value": "authorised" },
                "is_pending": false
            }]
        }]
    });
    let err = target
        .create_ehr_contribution(ehr, attest_contribution)
        .await
        .expect_err("attesting an IMPORTED_VERSION must be refused");
    // The status seam carries status + message (the documented lossy seam,
    // #1729); the status class and both violation facts must survive.
    assert!(
        matches!(
            &err,
            ServiceError::Unprocessable {
                kind: Invalid::Content,
                ..
            }
        ),
        "the refusal is the semantic 422 class, got {err:?}"
    );
    assert!(
        err.message().contains("preceding_version_uid"),
        "the refusal names the target-bearing member, got: {}",
        err.message()
    );
    assert!(
        err.message()
            .contains("VERSIONED_OBJECT.commit_attestation"),
        "the refusal names the precondition, got: {}",
        err.message()
    );
}

/// Rewrite the `version_tree_id` of the `X_VERSIONED_EHR_STATUS` version whose
/// tree is `from` to `to`, returning the re-decoded extract. The uid keeps its
/// `object_id`/`creating_system_id`; only the tree segment moves — the fixture
/// tool for the copy-closure twins below.
fn retree_status_version(extract: &Value, from: &str, to: &str) -> Extract {
    let mut raw = extract.clone();
    let items = raw["chapters"][0]["items"]
        .as_array_mut()
        .expect("chapter items");
    items.retain(|it| it["item"]["_type"] == json!("X_VERSIONED_EHR_STATUS"));
    let mut hit = false;
    for it in items {
        for v in it["item"]["versions"].as_array_mut().expect("versions") {
            let uid = v["uid"]["value"].as_str().expect("uid").to_owned();
            if let Some(prefix) = uid.strip_suffix(&format!("::{from}")) {
                v["uid"]["value"] = json!(format!("{prefix}::{to}"));
                hit = true;
            }
        }
    }
    assert!(hit, "fixture: no status version with tree '{from}' found");
    openehr_its::json::from_canonical_value::<Extract>(&raw).expect("re-treed EXTRACT decodes")
}

/// The copy closure, refusal twin (a): RM common master06 §Copying — branch
/// versions "cannot be copied without their corresponding preceding versions
/// on the same branch (if any) and trunk versions also being copied". An
/// extract carrying branch version `2.1.1` without trunk version `2` (neither
/// in the extract nor stored) is refused as a precondition violation.
#[tokio::test]
async fn import_refuses_a_branch_version_without_its_fork_point_trunk() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    // Status versions 1 and 2 exist; re-tree 2 → 2.1.1: its fork-point trunk
    // (version 2 itself) is now absent from the set and nothing is stored.
    let mutated = retree_status_version(&exported, "2", "2.1.1");

    let err = target
        .import_ehr(None, mutated, &Unscoped)
        .await
        .expect_err("a branch version without its fork-point trunk must be refused");
    assert!(matches!(&err, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    assert!(
        err.message().contains("fork-point trunk"),
        "the refusal names the missing trunk, got: {}",
        err.message()
    );
}

/// The copy closure, refusal twin (b): branch version `2.1.2` without its
/// same-branch predecessor `2.1.1` (master06 §Copying) is refused even though
/// its fork-point trunk (version 2) is already stored from the first receipt
/// (Case-3 append).
#[tokio::test]
async fn import_refuses_a_branch_version_without_its_branch_predecessor() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let ehr_id = target
        .import_ehr(
            None,
            openehr_its::json::from_canonical_value::<Extract>(&exported).expect("EXTRACT decodes"),
            &Unscoped,
        )
        .await
        .expect("first receipt lands the trunk")
        .ehr_id;

    let err = target
        .import_ehr_extract(
            ehr_id,
            retree_status_version(&exported, "2", "2.1.2"),
            &Unscoped,
        )
        .await
        .expect_err("a branch version without its same-branch predecessor must be refused");
    assert!(matches!(&err, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    assert!(
        err.message().contains("same-branch"),
        "the refusal names the missing predecessor, got: {}",
        err.message()
    );
}

/// The copy closure, accepting twin: branch version `2.1.1` whose fork-point
/// trunk (version 2) is already stored from the first receipt satisfies
/// master06 §Copying — the Case-3 append lands and the branch version reads
/// back as an `IMPORTED_VERSION`.
#[tokio::test]
async fn import_accepts_a_branch_version_whose_closure_is_already_stored() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let vo_id = crate::fixtures::object(
        find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS").expect("exported EHR_STATUS")["item"]
            ["versions"][0]["uid"]["value"]
            .as_str()
            .expect("uid"),
    );
    let ehr_id = target
        .import_ehr(
            None,
            openehr_its::json::from_canonical_value::<Extract>(&exported).expect("EXTRACT decodes"),
            &Unscoped,
        )
        .await
        .expect("first receipt lands the trunk")
        .ehr_id;

    target
        .import_ehr_extract(
            ehr_id,
            retree_status_version(&exported, "2", "2.1.1"),
            &Unscoped,
        )
        .await
        .expect("a closure-satisfied branch append lands");
    let served = target
        .ehr_object_version_envelope(ehr_id, EhrObject::Status, vo_id, "2.1.1")
        .await
        .expect("the imported branch version reads back")
        .body;
    assert_eq!(served["_type"], json!("IMPORTED_VERSION"));
}

/// A later receipt may also ADVANCE an already-held branch lineage: with
/// `2.1.1` stored and open, importing `2.1.2` closes the stored tip and lands
/// as the lineage's one open row (RM common master06 §Copying, Case-3 append;
/// §Semantics in Distributed Systems keeps lineages coexisting). A stale
/// re-receipt of `2.1.1` is then a conflict, mirroring the trunk
/// strictly-newer rule. Regression: the branch append never closed the open
/// stored tip, so the insert died on the one-open-row-per-lineage index and
/// surfaced as a bare storage conflict.
#[tokio::test]
async fn import_advances_an_open_branch_lineage_and_rejects_a_stale_branch_version() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, target) = crate::fixtures::service().await;

    let ehr = seed_extract_ehr(&source).await.0;
    let exported = source.export_ehr(ehr, &Unscoped).await.expect("export");
    let vo_id = crate::fixtures::object(
        find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS").expect("exported EHR_STATUS")["item"]
            ["versions"][0]["uid"]["value"]
            .as_str()
            .expect("uid"),
    );
    let ehr_id = target
        .import_ehr(
            None,
            openehr_its::json::from_canonical_value::<Extract>(&exported).expect("EXTRACT decodes"),
            &Unscoped,
        )
        .await
        .expect("first receipt lands the trunk")
        .ehr_id;
    target
        .import_ehr_extract(
            ehr_id,
            retree_status_version(&exported, "2", "2.1.1"),
            &Unscoped,
        )
        .await
        .expect("the branch opens");

    // The branch advance: `2.1.2` supersedes the open stored `2.1.1`.
    target
        .import_ehr_extract(
            ehr_id,
            retree_status_version(&exported, "2", "2.1.2"),
            &Unscoped,
        )
        .await
        .expect("a branch advance over an open stored tip lands");
    let served = target
        .ehr_object_version_envelope(ehr_id, EhrObject::Status, vo_id, "2.1.2")
        .await
        .expect("the advanced branch version reads back")
        .body;
    assert_eq!(served["_type"], json!("IMPORTED_VERSION"));

    // The stale tip is refused by name, exactly like a stale trunk re-import.
    let err = target
        .import_ehr_extract(
            ehr_id,
            retree_status_version(&exported, "2", "2.1.1"),
            &Unscoped,
        )
        .await
        .expect_err("a stale branch version must be refused");
    assert!(matches!(&err, ServiceError::Conflict(r) if r.kind == Clash::State));
    assert!(
        err.message().contains("already has branch version"),
        "the refusal names the stored tip, got: {}",
        err.message()
    );
}

/// A locally-held PARTY referenced from exported content rides the extract's
/// demographics chapter and lands in the receiver's demographic domain.
///
/// RM EHR Extract `master09-semantics.adoc` §Creation Semantics: "Create a
/// demographics `EXTRACT_CHAPTER` and write the `PARTYs` in", and on receipt
/// the parties are committed like any other received container. The two
/// pseudonymisation domains are separate schemas reached by separate pools, so
/// this is also what proves the extract path did not lose the parties when they
/// left `ehr`: the party has to be READ out of the source's demographic domain
/// and WRITTEN into the target's, and a routing miss fails loudly at the
/// boundary CHECK rather than quietly.
#[tokio::test]
async fn an_extract_carries_its_parties_into_the_receivers_demographic_domain() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (target_db, target) = crate::fixtures::service().await;

    let created = source
        .party_create(
            PartyKind::Person,
            WriteRequest::new(typed(&extract_person())),
        )
        .await
        .expect("create the referenced person");
    let party: uuid::Uuid = created.body["uid"]["value"]
        .as_str()
        .expect("uid.value")
        .split("::")
        .next()
        .expect("the versioned-object uuid")
        .parse()
        .expect("a uuid");

    // An EHR whose EHR_STATUS names that party as its subject, in the
    // `demographic` namespace the extract builder follows.
    let ehr = crate::fixtures::create_ehr(&source).await;
    let mut status = source
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("status get");
    let status_ovid = status["uid"]["value"].as_str().expect("uid").to_owned();
    status.as_object_mut().expect("status obj").remove("uid");
    status["subject"] = json!({
        "_type": "PARTY_SELF",
        "external_ref": {
            "_type": "PARTY_REF",
            "namespace": "demographic",
            "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": party.to_string() }
        }
    });
    Box::pin(source.replace_ehr_status(ehr, uv(&status, "251", Some(&status_ovid))))
        .await
        .map(|m| m.uid)
        .expect("status update");

    let exported = source
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("export_ehrs");
    let carried = exported["chapters"]
        .as_array()
        .expect("chapters")
        .iter()
        .filter_map(|c| c["items"].as_array())
        .flatten()
        .filter(|it| it["item"]["_type"] == json!("X_VERSIONED_PARTY"))
        .count();
    assert_eq!(
        carried, 1,
        "the demographics chapter carries the referenced party: {exported}"
    );

    let extract: Extract = openehr_its::json::from_canonical_value(&exported)
        .expect("EXTRACT deserializes into the typed RM model");
    target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("import_ehr");

    let in_demographic: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM party.version WHERE vo_id = $1 AND kind = 'PERSON'",
    )
    .bind(party)
    .fetch_one(&target_db.pool())
    .await
    .expect("count the received party");
    assert_eq!(
        in_demographic, 1,
        "the received party is in the target's demographic domain"
    );
    assert_eq!(
        target
            .party_get(
                PartyKind::Person,
                crate::fixtures::at(party.to_string()),
                None
            )
            .await
            .map(|(read, _)| read)
            .expect("the received party reads back")
            .into_value_response()
            .expect("the stored body parses")
            .body["_type"],
        json!("PERSON"),
        "and it serves through the demographic surface"
    );
}

/// The PERSON the extract test references, authored as canonical JSON exactly
/// as a client would post it (`.claude/rules/testing.md` §Test-fixture
/// construction, class 2).
fn extract_person() -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0"
        },
        "name": { "_type": "DV_TEXT", "value": "Grace Hopper" },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "legal name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0002",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0003",
                    "name": { "_type": "DV_TEXT", "value": "family" },
                    "value": { "_type": "DV_TEXT", "value": "Hopper" }
                }]
            }
        }]
    })
}

/// Settings whose one deny names the care role `RESP` of `terminology`.
fn denying_a_role_of(terminology: &str) -> Value {
    let coded = |terminology: &str, code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code } })
    };
    let term = |code: &str| coded(ferroehr::party_binding::policy_mark::TERMINOLOGY, code);
    json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "default_access": term("open"),
        "directives": [{ "_type": "ACCESS_DIRECTIVE",
            "name": { "_type": "DV_TEXT", "value": "consent" }, "archetype_node_id": "at0001",
            "kind": term("consent"),
            "effect": coded(
                openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
                "deny"),
            "emergency_override": false,
            "applies_to": [{ "relationship": term("care"),
                "care_roles": [coded(terminology, "RESP")] }] }] })
}

/// [`denying_a_role_of`] the default code system, for an organisation type too,
/// which no policy binds a value set for (draft access control Terminology, Value
/// Sets: "none: the controller binds one before a rule names a type").
fn denying_an_organisation_type() -> Value {
    let mut settings = denying_a_role_of("HL7_ParticipationType");
    settings["directives"][0]["applies_to"][0]["organisation_type"] = json!({
        "_type": "DV_CODED_TEXT", "value": "GP",
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "urn:example:types" },
            "code_string": "GP" } });
    settings
}

/// An extract whose head `EHR_ACCESS` names a care role outside the value set is
/// refused as a commit of it is, naming the role by its path, as is one that names
/// an organisation type no value set is bound for, and the same
/// extract naming a role of the default code system imports: a deny naming a role
/// nobody can hold would hold for nobody (draft access control Terminology, Value
/// Sets).
#[tokio::test]
async fn import_ehr_refuses_a_head_directive_naming_a_role_outside_its_value_set() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (_target_db, svc) = crate::fixtures::service().await;
    let ehr = seed_extract_ehr(&source).await.0;
    let exported = openehr_its::json::to_canonical_value(&export_one(&source, ehr).await);
    let naming = |settings: Value| -> Extract {
        let mut raw = exported.clone();
        for item in raw["chapters"][0]["items"]
            .as_array_mut()
            .expect("chapter items")
        {
            if item["item"]["_type"] == json!("X_VERSIONED_EHR_ACCESS") {
                for version in item["item"]["versions"].as_array_mut().expect("versions") {
                    version["data"]["settings"] = settings.clone();
                }
            }
        }
        openehr_its::json::from_canonical_value::<Extract>(&raw).expect("EXTRACT with settings")
    };
    let fresh = || Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7()));
    for (settings, attribute) in [
        (denying_a_role_of("urn:example:roles"), "care_roles/0"),
        (denying_an_organisation_type(), "organisation_type"),
    ] {
        let refused = svc
            .import_ehr(fresh(), naming(settings), &Unscoped)
            .await
            .expect_err("a code outside its value set is refused");
        let at = format!("/settings/directives/0/applies_to/0/{attribute}");
        assert!(
            matches!(&refused, ServiceError::ValidationFailed(wrong)
                if wrong.iter().any(|v| v.path == at)),
            "a 422 naming {at}: {refused:?}"
        );
    }
    svc.import_ehr(
        fresh(),
        naming(denying_a_role_of("HL7_ParticipationType")),
        &Unscoped,
    )
    .await
    .expect("a role of the value set imports");
}

/// The version of an `EHR_ACCESS` an import puts in force is the one made last, on
/// the trunk or on a branch, and it is the one whose codes are checked: an earlier
/// one is the record of what was in force then (RM common
/// `VERSIONED_OBJECT.latest_version`; draft access control Terminology, Value Sets).
#[tokio::test]
async fn an_import_checks_the_settings_it_puts_in_force() {
    let (_source_db, source) = crate::fixtures::service().await;
    let ehr = seed_extract_ehr(&source).await.0;
    let exported = openehr_its::json::to_canonical_value(&export_one(&source, ehr).await);
    let wrong = || denying_a_role_of("urn:example:roles");
    let right = || denying_a_role_of("HL7_ParticipationType");
    // The times the branch and the second trunk version were made, and the settings of each.
    let extract = |branch: (&str, Value), trunk: (&str, Value)| -> Extract {
        let mut raw = exported.clone();
        for item in raw["chapters"][0]["items"]
            .as_array_mut()
            .expect("chapter items")
        {
            if item["item"]["_type"] != json!("X_VERSIONED_EHR_ACCESS") {
                continue;
            }
            let versions = item["item"]["versions"].as_array_mut().expect("versions");
            let mut first = versions.first().cloned().expect("a version");
            first["commit_audit"]["time_committed"]["value"] = json!("2026-01-01T10:00:00Z");
            let uid = first["uid"]["value"].as_str().expect("a uid").to_owned();
            let object = uid.split("::").next().expect("an object id").to_owned();
            let line = uid
                .strip_suffix("::1")
                .expect("the first version")
                .to_owned();
            let after = |uid_of: String, (made, settings): (&str, Value)| {
                let mut version = first.clone();
                version["uid"]["value"] = json!(uid_of);
                version["preceding_version_uid"] =
                    json!({ "_type": "OBJECT_VERSION_ID", "value": uid });
                version["commit_audit"]["time_committed"]["value"] = json!(made);
                version["data"]["settings"] = settings;
                version
            };
            let branched = after(format!("{object}::sysB.example.org::1.1.1"), branch.clone());
            let second = after(format!("{line}::2"), trunk.clone());
            *versions = vec![first.clone(), branched, second];
        }
        openehr_its::json::from_canonical_value::<Extract>(&raw)
            .expect("EXTRACT with three versions")
    };
    let (earlier, later) = ("2026-02-01T10:00:00Z", "2026-03-01T10:00:00Z");
    for (refused, imported) in [
        (
            extract((earlier, right()), (later, wrong())),
            extract((earlier, wrong()), (later, right())),
        ),
        (
            extract((later, wrong()), (earlier, right())),
            extract((later, right()), (earlier, wrong())),
        ),
    ] {
        let (_target_db, svc) = crate::fixtures::service().await;
        let fresh = || Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7()));
        let answer = svc
            .import_ehr(fresh(), refused, &Unscoped)
            .await
            .expect_err("the settings that come in force are refused");
        let at = "/settings/directives/0/applies_to/0/care_roles/0";
        assert!(
            matches!(&answer, ServiceError::ValidationFailed(wrong)
                if wrong.iter().any(|v| v.path == at)),
            "a 422 naming {at}: {answer:?}"
        );
        svc.import_ehr(fresh(), imported, &Unscoped)
            .await
            .expect("only an earlier version names the wrong code");
    }
}
