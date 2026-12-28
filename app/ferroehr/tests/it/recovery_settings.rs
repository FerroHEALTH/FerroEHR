// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The replay after a restore finds a consent that was withdrawn after the
//! backup, however it was recorded: by the CONTRIBUTION that wrote the access
//! settings, and by the operation of our own the release candidates before
//! 6.0.0-rc19 had for it (#8361, #8418). No specification governs a restore:
//! our own design.

use ferroehr::party_binding::BindingMapping;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::record::{Kind, Withdrawn};
use ferroehr::service::admin::recovery::{Range, Standing};
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use ferroehr::system_log::store::{AuditSearchFilter, AuditStore};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::admin_existence::restricted;
use crate::admin_fixture::{archive_dir, repository};
use crate::fixtures::create_ehr;
use crate::operator_acts::{drained, recording};
use crate::recovery_replay::{SOURCE, bundle, delivered, range, read, standings};
use crate::service_ehr_access::{administrator, write};
use crate::whole_repository::WholeRepository as _;

/// `svc` with `ADMIN` as the role of the controller.
fn controlled(svc: FerroEhrService) -> FerroEhrService {
    svc.with_binding_mapping(BindingMapping::default().with_admin_role("ADMIN"))
}

/// The records the trail of `pool` holds, as they were delivered.
async fn trail(pool: &PgPool) -> Vec<Value> {
    let filter = AuditSearchFilter {
        count: 100,
        ..AuditSearchFilter::default()
    };
    let page = AuditStore::new(pool.clone())
        .search(&filter)
        .await
        .expect("the trail reads");
    assert!(!page.more, "every record is on the page");
    page.documents
        .iter()
        .map(|document| serde_json::to_value(document).expect("a document"))
        .collect()
}

/// A consent withdrawn by a CONTRIBUTION after the backup stands in the plan
/// of the store the backup is loaded into, until a person wrote the settings
/// again. On the store that was not restored nothing is left to do.
#[tokio::test]
async fn a_consent_withdrawn_by_a_contribution_is_found_after_an_older_state_is_restored() {
    let (_lost_db, lost_pool, lost) = repository().await;
    let ehr = create_ehr(&lost).await;
    let backup = archive_dir();
    let failed = lost
        .export_ehrs(backup.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("the backup");
    assert!(failed.is_empty(), "{failed:?}");

    let (lost, handle) = recording(controlled(lost), &lost_pool).await;
    write(&lost, ehr, &administrator(), 1, &restricted())
        .await
        .expect("the consent is withdrawn");
    drained(lost, handle).await;
    let text = bundle(&trail(&lost_pool).await);
    let source = AuditConfig::default().source_id().to_owned();
    let lost_at = Timestamp::now();
    let withdrawn = Withdrawn::read(&text, &source, lost_at).expect("the record reads");
    let range = Range { lost_at, ..range() };

    let running = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&lost_pool));
    let plan = running
        .recovery_plan(&withdrawn, range)
        .await
        .expect("plan");
    assert_eq!(standings(&plan), [Standing::AlreadyDone], "{plan:?}");
    assert_eq!(plan.acts[0].act, Kind::AccessSettings);

    let (_db, _pool, restored) = repository().await;
    let restored = controlled(restored);
    let failed = restored
        .load_ehrs(backup.clone())
        .await
        .expect("the older state is restored");
    assert!(failed.is_empty(), "{failed:?}");
    let plan = restored
        .recovery_plan(&withdrawn, range)
        .await
        .expect("plan");
    assert_eq!(standings(&plan), [Standing::ByHand], "{plan:?}");
    assert_eq!(plan.acts[0].ehr_id, Some(ehr.to_string()));
    let to_do = plan.acts[0].to_do.expect("what to do");
    assert!(to_do.contains("write the access settings"), "{to_do}");

    write(&restored, ehr, &administrator(), 1, &restricted())
        .await
        .expect("a person writes them again");
    let plan = restored
        .recovery_plan(&withdrawn, range)
        .await
        .expect("plan");
    let to_do = plan.acts[0].to_do.expect("what to do");
    assert!(to_do.contains("on the restored server"), "{to_do}");
    let _ = std::fs::remove_dir_all(&backup);
}

/// A release candidate recorded its replacement of the settings under an
/// operation of its own, with the CONTRIBUTION as the object and the patient
/// where the EHR has one. The act is left for a person, with the record of
/// that patient, and is never taken for one on an EHR the store lacks.
#[tokio::test]
async fn a_consent_withdrawn_on_an_earlier_candidate_is_still_found() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    sqlx::query("UPDATE clinical.ehr SET subject_id = $2, subject_namespace = $3 WHERE id = $1")
        .bind(ehr)
        .bind("p-1")
        .bind("urn:oid:2.999.7.1")
        .execute(&pool)
        .await
        .expect("the EHR names its patient");
    let replaced = |at: Timestamp| {
        let class = (EventActionCode::Update, ObjectClass::Ehr);
        let contribution = uuid::Uuid::now_v7().to_string();
        delivered(
            SOURCE,
            at,
            Some("ehr_access_update"),
            class,
            None,
            &contribution,
        )
    };
    let now = Timestamp::now();
    let mut of_patient = replaced(now);
    of_patient["entity"]
        .as_array_mut()
        .expect("entities")
        .push(json!({ "type": { "code": "1" }, "what": { "identifier": {
            "system": "urn:oid:2.999.7.1", "value": "p-1" } } }));
    let of_nobody = replaced(now + SignedDuration::from_millis(1));

    let withdrawn = read(&[of_patient, of_nobody]);
    let plan = svc.recovery_plan(&withdrawn, range()).await.expect("plan");
    assert_eq!(
        standings(&plan),
        [Standing::ByHand, Standing::ByHand],
        "{plan:?}"
    );
    let candidates: Vec<Option<String>> = plan
        .acts
        .iter()
        .map(|act| act.candidate_ehr_id.clone())
        .collect();
    assert_eq!(candidates, [Some(ehr.to_string()), None]);
}

/// A record that names the version it wrote is about the EHR of that version.
#[tokio::test]
async fn a_replacement_recorded_with_its_version_names_its_ehr() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let versions = svc.ehr_access_versions(ehr).await.expect("the versions");
    let (current, _) = versions.first().expect("a current version");
    let written = format!("{}::2", current.rsplit_once("::").expect("a version uid").0);
    let class = (EventActionCode::Update, ObjectClass::Ehr);
    let record = delivered(
        SOURCE,
        Timestamp::now(),
        Some("ehr_access_update"),
        class,
        None,
        &written,
    );
    let plan = svc
        .recovery_plan(&read(&[record]), range())
        .await
        .expect("plan");
    assert_eq!(standings(&plan), [Standing::ByHand], "{plan:?}");
    let to_do = plan.acts[0].to_do.expect("what to do");
    assert!(to_do.contains("write the access settings"), "{to_do}");
}
