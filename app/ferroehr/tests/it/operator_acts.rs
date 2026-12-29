// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An operator's act with a subcommand of the binary: it leaves one operation
//! record, naming the operator, what the act touched and how it ended, and the
//! access-log entry of each EHR it moved. No openEHR spec governs the
//! operation of a server: our own design.

use ferroehr::config::authz::RbacConfig;
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::demographic::identity_feed::undone::State;
use ferroehr::service::demographic::rekey::BindingKey;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::operator::Act;
use ferroehr::system_log::access_context::with_roles;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use ferroehr::system_log::sender::AuditHandle;
use ferroehr::system_log::store::delivery::ParkedAct;
use serde_json::json;
use sqlx::PgPool;

use crate::admin_fixture::{archive_dir, person, repository, seed_full_ehr};
use crate::party_binding_source::{LOGIN, create, mapping, professional};
use crate::pmir_no_holder::announced;
use crate::pmir_operator::operator;
use crate::pmir_refusals::consumer;
use crate::pmir_undone::{document, merge, review, undo, write};
use crate::whole_repository::WholeRepository as _;

/// The recorded service, the handle that drains its trail, and its database.
async fn recorded() -> (testkit::TestDb, PgPool, FerroEhrService, AuditHandle) {
    let (db, pool, svc) = repository().await;
    let (svc, handle) = recording(svc, &pool).await;
    (db, pool, svc, handle)
}

/// `svc` with its records written to `pool`, and the handle that drains them.
pub(crate) async fn recording(
    svc: FerroEhrService,
    pool: &PgPool,
) -> (FerroEhrService, AuditHandle) {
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
    (svc, handle)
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
pub(crate) async fn drained(svc: FerroEhrService, handle: AuditHandle) {
    drop(svc);
    handle.shutdown(std::time::Duration::from_secs(10)).await;
}

/// The action, the class and the principal of each access-log entry of
/// `resource`, once the trail is drained.
async fn entries(
    pool: &PgPool,
    resource: &str,
) -> Vec<(Option<String>, Option<String>, Option<String>)> {
    sqlx::query_as(
        "SELECT action, resource_class, principal FROM audit.access_trail \
          WHERE resource_id = $1 ORDER BY chain, chain_seq",
    )
    .bind(resource)
    .fetch_all(pool)
    .await
    .expect("the access trail reads")
}

/// Moving an EHR to archival storage and back writes one record of each act
/// and one access-log entry of the EHR for each.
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
    svc.operate(
        operator(),
        act("admin_restore_archived_ehrs", EventActionCode::Update, None),
        svc.restore_archived_ehrs(&ids),
    )
    .await
    .expect("restored");
    drained(svc, handle).await;

    for (operation, register) in [
        ("admin_archive_ehrs", "archive"),
        ("admin_restore_archived_ehrs", "archive-restore"),
    ] {
        let written = records(&pool, operation).await;
        assert_eq!(written, [(Some("steward".to_owned()), None, 0)]);
        let named: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT principal FROM audit.access_trail \
              WHERE resource_id = $1 AND ehr_id::text = $2 AND action = 'U'",
        )
        .bind(format!("{register}:ehr-wide"))
        .bind(ehr.to_string())
        .fetch_all(&pool)
        .await
        .expect("the access trail reads");
        assert_eq!(named, [Some("steward".to_owned())], "{register}");
    }
}

/// A dump writes an entry in the access log of each EHR it wrote, and a load
/// one of each EHR it stored.
#[tokio::test]
async fn a_dump_and_a_load_write_an_entry_per_ehr() {
    let (_source_db, source_pool, source, dumping) = recorded().await;
    let ehr = seed_full_ehr(&source).await;
    let dir = archive_dir();
    let read = act("admin_dump", EventActionCode::Read, Some(&dir));
    source
        .operate(
            operator(),
            read,
            source.export_ehrs(dir.clone(), ExportSpec::canonical_json(1)),
        )
        .await
        .expect("the dump");
    drained(source, dumping).await;

    let (_db, pool, svc, handle) = recorded().await;
    let create = act("admin_load", EventActionCode::Create, Some(&dir));
    svc.operate(
        operator(),
        create,
        svc.as_one_act(svc.load_ehrs(dir.clone())),
    )
    .await
    .expect("the load");
    drained(svc, handle).await;

    for (pool, action) in [(&source_pool, "export"), (&pool, "import")] {
        let entries: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.access_log_record \
              WHERE ehr_id::text = $1 AND action_code = $2",
        )
        .bind(ehr.to_string())
        .bind(action)
        .fetch_one(pool)
        .await
        .expect("the access log reads");
        assert_eq!(entries, 1, "{action}");
    }
    drop(std::fs::remove_dir_all(&dir));
}

/// The physical deletion of a party leaves a `D` on the demographic resource
/// that names the party, and the operator who deleted it.
#[tokio::test]
async fn a_party_deletion_is_recorded_naming_the_party() {
    let (_db, pool, svc, handle) = recorded().await;
    let (party, _) = create(&svc, PartyKind::Person, &person("Jane Doe", &json!([]))).await;
    let named = party.to_string();
    let delete = Act {
        object: ObjectClass::Demographic,
        ..act("admin_party_delete", EventActionCode::Delete, Some(&named))
    };
    svc.operate(operator(), delete, svc.physical_party_delete(party))
        .await
        .expect("deleted");
    drained(svc, handle).await;
    let steward = Some("steward".to_owned());
    assert_eq!(
        records(&pool, "admin_party_delete").await,
        [(steward.clone(), Some(named.clone()), 0)]
    );
    assert!(
        entries(&pool, &named).await.contains(&(
            Some("D".to_owned()),
            Some("demographic".to_owned()),
            steward
        )),
        "the record names the party"
    );
}

/// The record of a re-key names the `PERSON`, the issuer and the operator, and
/// neither key: a key can be a person's number. The protection lets it through
/// in the configured administrator role alone, which `ferroehr party-binding
/// rekey` takes from the configuration the mapping has it from.
#[tokio::test]
async fn a_rekey_is_recorded_without_a_key() {
    let admin_role = RbacConfig::default().admin_role;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_binding_mapping(mapping().with_admin_role(&admin_role));
    let (svc, handle) = recording(svc, &pool).await;
    let old = "8d9e0f1a-2b3c-4d4e-9f5a-6b7c8d9e0f1a";
    let new = "9e0f1a2b-3c4d-4e5f-8a6b-7c8d9e0f1a2b";
    let taken = "0f1a2b3c-4d5e-4f6a-9b7c-8d9e0f1a2b3c";
    let (party, _) = professional(&svc, old).await;
    professional(&svc, taken).await;
    let rekey = async |roles: Vec<String>, value: &str| {
        let key = BindingKey {
            issuer: LOGIN.to_owned(),
            value: value.to_owned(),
        };
        assert!(!format!("{key:?}").contains(value), "{key:?}");
        svc.operate(
            operator(),
            act("admin_rekey_party", EventActionCode::Update, None),
            with_roles(roles, svc.rekey_party(party, key)),
        )
        .await
    };
    let refused = rekey(Vec::new(), new)
        .await
        .expect_err("outside the administrator role");
    assert!(matches!(refused, ServiceError::Forbidden(_)), "{refused:?}");
    let refused = rekey(vec![admin_role.clone()], taken)
        .await
        .expect_err("a key of another party");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
    assert!(
        !format!("{refused:?} {refused}").contains(taken),
        "{refused:?}"
    );
    rekey(vec![admin_role], new).await.expect("re-keyed");
    drained(svc, handle).await;

    assert_eq!(
        entries(&pool, &format!("party:{party}#binding-key:{LOGIN}"))
            .await
            .into_iter()
            .map(|(action, _, principal)| (action, principal))
            .collect::<Vec<_>>(),
        [(Some("U".to_owned()), Some("steward".to_owned()))]
    );
    let outcomes: Vec<i16> = records(&pool, "admin_rekey_party")
        .await
        .into_iter()
        .map(|(.., outcome)| outcome)
        .collect();
    assert_eq!(outcomes, [4, 4, 0], "the two refusals, then the re-key");
    assert_eq!(
        crate::party_commit_contention::held(&pool).await,
        Vec::<uuid::Uuid>::new(),
        "a refused act leaves no record held, which would stop the seal and the delivery"
    );
    let logged: Vec<String> = sqlx::query_scalar(
        "SELECT e::text FROM audit.audit_event e \
         UNION ALL SELECT a::text FROM audit.access_log_entry a \
         UNION ALL SELECT s::text FROM audit.access_log_shared s",
    )
    .fetch_all(&pool)
    .await
    .expect("both logs read");
    for value in [old, new, taken] {
        assert!(
            logged.iter().all(|row| !row.contains(value)),
            "no record holds a key"
        );
    }
}

/// A decision on a document of an undone merge is one record that names the
/// merge and the operator, a refused one included, beside the access-log entry
/// of the record it was made on.
#[tokio::test]
async fn a_decision_on_an_undone_merge_is_recorded_once_with_its_outcome() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, handle) = recording(consumer(&db, true).await, &pool).await;
    let both = announced(&svc).await;
    merge(&svc, &both).await;
    let theirs = document(&write(&svc, both[1].ehr, "of A").await);
    undo(&svc, &both).await;
    let id = review(&svc).await.merge.id;
    let named = id.to_string();
    let decide = Act {
        object: ObjectClass::Demographic,
        ..act(
            "admin_undone_merge_decide",
            EventActionCode::Update,
            Some(&named),
        )
    };
    let left = svc
        .operate(
            operator(),
            decide.clone(),
            svc.undone_merge_leave(id, &[theirs], "theirs"),
        )
        .await
        .expect("left where it stands");
    assert_eq!(left.state, State::Decided);
    let refused = svc
        .operate(
            operator(),
            decide,
            svc.undone_merge_leave(id, &[theirs], "again"),
        )
        .await
        .expect_err("decided on before");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
    drained(svc, handle).await;

    let steward = Some("steward".to_owned());
    assert_eq!(
        records(&pool, "admin_undone_merge_decide").await,
        [
            (steward.clone(), Some(named.clone()), 0),
            (steward.clone(), Some(named), 4)
        ]
    );
    assert_eq!(
        entries(&pool, &format!("undone-merge:{theirs}"))
            .await
            .into_iter()
            .map(|(action, _, principal)| (action, principal))
            .collect::<Vec<_>>(),
        [(Some("U".to_owned()), steward)]
    );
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
/// the whole of it ended, a location without an archive and a damaged archive
/// included.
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
    let segment = std::path::Path::new(&dir).join("segment-0000.json");
    std::fs::write(segment, "[").expect("cut the segment off");
    svc.operate(
        operator(),
        act("admin_load", EventActionCode::Create, Some(&dir)),
        svc.as_one_act(svc.load_ehrs(dir.clone())),
    )
    .await
    .expect_err("a damaged archive");
    drained(svc, handle).await;
    let steward = Some("steward".to_owned());
    assert_eq!(
        records(&pool, "admin_load").await,
        [
            (steward.clone(), Some(dir.clone()), 0),
            (steward.clone(), Some(absent), 8),
            (steward, Some(dir.clone()), 4)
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
    assert!(
        view.cursors
            .iter()
            .any(|cursor| cursor.sink == "syslog" && !cursor.configured),
        "the cursor of a sink the configuration does not name is shown: {view:?}"
    );
    let sink = serde_json::to_value(&view.sinks[0]).expect("the sink as JSON");
    let mut facts: Vec<&str> = sink
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    facts.sort_unstable();
    assert_eq!(
        facts,
        [
            "behind",
            "configured",
            "delivered_today",
            "destination",
            "format",
            "last_delivered_at",
            "last_error",
            "oldest_waiting_at",
            "parked",
            "sink",
        ],
        "no fact names a record, a patient or a credential"
    );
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
    let asked: bool = sqlx::query_scalar(
        "SELECT retry FROM audit.delivery_parked WHERE sink = 'syslog' AND record_id = 7",
    )
    .fetch_one(&pool)
    .await
    .expect("the parked record");
    assert!(asked, "the retry is asked");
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

/// A database that holds records and never kept a journal is a server that begins
/// to keep one or a restored backup of before (#8361). Nobody can tell, so it is a
/// person's word, on the record before the journal begins.
#[tokio::test]
async fn a_journal_that_begins_beside_records_is_accepted_by_name() {
    use ferroehr::withdrawals::store::{Standing, Store};

    let (_db, pool, svc, handle) = recorded().await;
    let place = crate::withdrawals::Place::new();
    let journal = std::sync::Arc::new(crate::journal_replay::journal(&place, "clinical"));
    let store = Store::new(pool.clone(), journal, std::sync::Arc::default());
    crate::fixtures::create_ehr(&svc).await;
    store.begin().await.expect("a start");
    let standing = store.standing().await.expect("compares");
    assert_eq!(standing, Standing::NotBegun, "a start does not decide it");
    assert!(standing.to_string().contains("accept-gap"), "{standing}");
    let lines = svc
        .begin_journal_anew(&operator(), &store)
        .await
        .expect("accepted");
    assert_eq!(lines, 1);
    let standing = store.standing().await.expect("compares");
    assert_eq!(standing, Standing::Even);
    drained(svc, handle).await;
    let accepted = records(&pool, "admin_journal_accept_gap").await;
    let [(_, Some(gap), 0)] = accepted.as_slice() else {
        panic!("one record of who accepted it, not {accepted:?}");
    };
    assert!(gap.starts_with("clinical:unknown/"), "{gap}");
}
