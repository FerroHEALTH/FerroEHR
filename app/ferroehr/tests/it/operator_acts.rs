// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An operator's act with a subcommand of the binary: it leaves one operation
//! record, naming the operator, what the act touched and how it ended, and the
//! access-log entry of each EHR it moved. No openEHR spec governs the
//! operation of a server: our own design.

use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use ferroehr::system_log::sender::AuditHandle;
use ferroehr::system_log::store::delivery::ParkedAct;
use sqlx::PgPool;

use crate::admin_fixture::{archive_dir, repository, seed_full_ehr};
use crate::pmir_operator::operator;

/// The recorded service, the handle that drains its trail, and its database.
async fn recorded() -> (testkit::TestDb, PgPool, FerroEhrService, AuditHandle) {
    let (db, pool, svc) = repository().await;
    let audit = ferroehr::system_log::config::AuditConfig {
        enabled: true,
        ..Default::default()
    };
    let (sender, handle) = ferroehr::system_log::sender::start(audit, None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = svc
        .with_audit_store(sender.store().clone())
        .with_audit(sender);
    (db, pool, svc, handle)
}

fn act(operation: &'static str, action: EventActionCode, object_id: Option<&str>) -> Act {
    Act {
        operation,
        action,
        object: ObjectClass::ApplicationActivity,
        object_id: object_id.map(str::to_owned),
    }
}

/// The principal, object and outcome of each record of `operation`, once the
/// trail is drained.
async fn records(pool: &PgPool, operation: &str) -> Vec<(Option<String>, Option<String>, i16)> {
    sqlx::query_as(
        "SELECT principal, resource_id, outcome FROM audit.audit_event \
          WHERE operation = $1 ORDER BY seq",
    )
    .bind(operation)
    .fetch_all(pool)
    .await
    .expect("the system log reads")
}

/// Drops `svc` and waits until every record it handed over is written.
async fn drained(svc: FerroEhrService, handle: AuditHandle) {
    drop(svc);
    handle.shutdown(std::time::Duration::from_secs(10)).await;
}

/// Moving an EHR to archival storage writes one record of the act and one
/// access-log entry of the EHR.
#[tokio::test]
async fn an_archival_is_recorded_once_and_in_the_access_log_of_the_ehr() {
    let (_db, pool, svc, handle) = recorded().await;
    let ehr = seed_full_ehr(&svc).await;
    let ids = [ehr];
    svc.operate(
        operator(),
        act("admin_archive_ehrs", EventActionCode::Update, None),
        svc.archive_ehrs(&ids),
    )
    .await
    .expect("archived");
    drained(svc, handle).await;

    let written = records(&pool, "admin_archive_ehrs").await;
    assert_eq!(written, [(Some("steward".to_owned()), None, 0)]);
    let entries: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT principal FROM audit.access_trail \
          WHERE resource_id = 'archive:ehr-wide' AND ehr_id::text = $1",
    )
    .bind(ehr.to_string())
    .fetch_all(&pool)
    .await
    .expect("the access trail reads");
    assert_eq!(entries, [Some("steward".to_owned())]);
}

/// An act that is refused is recorded too, with the object it named.
#[tokio::test]
async fn a_refused_act_is_recorded_with_its_object_and_outcome() {
    let (_db, pool, svc, handle) = recorded().await;
    let party = VoId(uuid::Uuid::now_v7());
    svc.operate(
        operator(),
        act(
            "admin_archive_parties",
            EventActionCode::Update,
            Some(&party.to_string()),
        ),
        svc.archive_parties(&[party]),
    )
    .await
    .expect_err("no such party");
    drained(svc, handle).await;
    assert_eq!(
        records(&pool, "admin_archive_parties").await,
        [(Some("steward".to_owned()), Some(party.to_string()), 4)]
    );
}

/// A load commits many times and is one event: the archive it read and how
/// the whole of it ended, a location without an archive included.
#[tokio::test]
async fn a_load_is_recorded_once_with_its_archive_and_its_outcome() {
    let (_source_db, _source_pool, source) = repository().await;
    seed_full_ehr(&source).await;
    seed_full_ehr(&source).await;
    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("the dump");

    let (_db, pool, svc, handle) = recorded().await;
    let absent = archive_dir();
    for location in [&dir, &absent] {
        let act = act("admin_load", EventActionCode::Create, Some(location));
        let loaded = svc
            .operate(
                operator(),
                act,
                svc.as_one_act(svc.load_ehrs(location.clone())),
            )
            .await;
        assert_eq!(loaded.is_ok(), location == &dir, "{loaded:?}");
    }
    drained(svc, handle).await;
    let steward = Some("steward".to_owned());
    assert_eq!(
        records(&pool, "admin_load").await,
        [
            (steward.clone(), Some(dir.clone()), 0),
            (steward, Some(absent), 8)
        ]
    );
    drop(std::fs::remove_dir_all(&dir));
}

/// The operator's acts on the delivery of the audit records, each recorded.
#[tokio::test]
async fn an_operator_reads_retries_dismisses_and_forgets() {
    let (_db, pool, svc, handle) = recorded().await;
    sqlx::query(
        "INSERT INTO audit.delivery_cursor (sink, chain, through_id) \
         VALUES ('syslog', 'system', 0), ('syslog', 'access_log', 0)",
    )
    .execute(&pool)
    .await
    .expect("a cursor of a sink the configuration does not name");
    sqlx::query(
        "INSERT INTO audit.delivery_parked (sink, chain, record_id, reason) \
         VALUES ('syslog', 'system', 7, 'refused'), ('syslog', 'system', 8, 'unrenderable')",
    )
    .execute(&pool)
    .await
    .expect("two parked records");

    let read = act("admin_audit_delivery", EventActionCode::Read, None);
    let view = svc
        .operate(operator(), read, svc.audit_delivery())
        .await
        .expect("the view");
    assert_eq!(view.parked.len(), 2);
    for (operation, does, id, found) in [
        ("admin_retry_parked_audit_record", ParkedAct::Retry, 7, true),
        (
            "admin_dismiss_parked_audit_record",
            ParkedAct::Dismiss,
            8,
            true,
        ),
        (
            "admin_dismiss_parked_audit_record",
            ParkedAct::Dismiss,
            8,
            false,
        ),
    ] {
        let done = svc
            .operate(
                operator(),
                act(operation, EventActionCode::Update, None),
                svc.act_on_parked_audit_record(does, "syslog", "system", id),
            )
            .await;
        assert_eq!(done.is_ok(), found, "{operation} {id}: {done:?}");
    }
    svc.act_on_parked_audit_record(ParkedAct::Retry, "pager", "system", 7)
        .await
        .expect_err("a name of no sink is refused");
    let forget = act("admin_forget_audit_sink", EventActionCode::Delete, None);
    let forgotten = svc
        .operate(operator(), forget, svc.forget_audit_sink("syslog"))
        .await
        .expect("forgotten");
    assert_eq!(forgotten, (2, 1));
    drained(svc, handle).await;

    for (operation, count) in [
        ("admin_audit_delivery", 1),
        ("admin_retry_parked_audit_record", 1),
        ("admin_dismiss_parked_audit_record", 2),
        ("admin_forget_audit_sink", 1),
    ] {
        assert_eq!(records(&pool, operation).await.len(), count, "{operation}");
    }
}
