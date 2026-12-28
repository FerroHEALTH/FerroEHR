// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The replay after a restore (#8361): the store holds what it held at the
//! backup, the records are those the lost server delivered afterwards, and
//! each act is done again once, or left for a person by name. A gap in the
//! record is refused before anything is done. No specification governs a
//! restore: our own design.

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::recovery::record::{RecordError, Withdrawn};
use ferroehr::service::admin::recovery::{Replayed, Standing};
use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::message::AuditContext;
use serde_json::{Value, json};

use crate::admin_fixture::repository;
use crate::fixtures::create_ehr;
use crate::pmir_operator::operator;
use crate::policy_fixtures::{ADMIN, capability, granted, granting, scope};

const SOURCE: &str = "ferroehr.example.org";

/// The document the lost server delivered of a successful act.
fn delivered(
    source: &str,
    operation: Option<&'static str>,
    (action, class): (EventActionCode, ObjectClass),
    ehr: Option<EhrId>,
    object: &str,
) -> Value {
    let mut event = AuditEvent::new(action, class, EventOutcome::Success);
    event.event_type = operation.map(EventType::rest);
    event.ehr_id = ehr.map(|id| id.to_string());
    event.object_id = Some(object.to_owned());
    event.request_id = Some("req-7".to_owned());
    let context = AuditContext {
        source_id: source.to_owned(),
        value_if_missing: "UNKNOWN".to_owned(),
        ..AuditContext::default()
    };
    ferroehr::system_log::fhir::to_fhir(&event, &context, None).expect("the record renders")
}

/// The record of the act `register` on the whole of `ehr`.
fn marked(action: EventActionCode, ehr: EhrId, register: &str) -> Value {
    let object = format!("{register}:ehr-wide");
    delivered(SOURCE, None, (action, ObjectClass::Ehr), Some(ehr), &object)
}

/// `records` as acts a millisecond apart, the first of them now.
fn in_order<const N: usize>(mut records: [Value; N]) -> [Value; N] {
    let mut at = jiff::Timestamp::now();
    for record in &mut records {
        record["recorded"] = json!(at.to_string());
        at += jiff::SignedDuration::from_millis(1);
    }
    records
}

/// The answer of a repository that holds `records`.
fn bundle(records: &[Value]) -> String {
    let entry: Vec<Value> = records
        .iter()
        .map(|record| json!({ "resource": record }))
        .collect();
    json!({ "resourceType": "Bundle", "type": "searchset", "entry": entry }).to_string()
}

async fn replay(svc: &FerroEhrService, records: &[Value]) -> Vec<Replayed> {
    let withdrawn = Withdrawn::read(&bundle(records), SOURCE).expect("the record reads");
    ferroehr::system_log::access_context::with_roles(
        vec![ADMIN.to_owned()],
        svc.replay_withdrawals(&operator(), &withdrawn),
    )
    .await
    .expect("the replay runs")
}

fn standings(replayed: &[Replayed]) -> Vec<Standing> {
    replayed.iter().map(|act| act.standing).collect()
}

/// A restore to a moment before an erasure: the record goes again, alone or
/// with many, a second run finds nothing to do, and a record the backup never
/// held is said to be absent.
#[tokio::test]
async fn an_erased_record_is_erased_again_once() {
    let (_db, _pool, svc) = repository().await;
    let (alone, among_many) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let kept = create_ehr(&svc).await;
    let never_saved = EhrId(uuid::Uuid::now_v7());
    let erased = |ehr: EhrId| {
        delivered(
            SOURCE,
            Some("admin_ehr_delete"),
            (EventActionCode::Delete, ObjectClass::Ehr),
            Some(ehr),
            &ehr.to_string(),
        )
    };
    let records = in_order([
        erased(alone),
        marked(EventActionCode::Delete, among_many, "ehr-delete"),
        erased(never_saved),
    ]);
    let first = replay(&svc, &records).await;
    assert_eq!(
        standings(&first),
        [Standing::Done, Standing::Done, Standing::NotInStore],
        "{first:?}"
    );
    let existence = svc
        .admin_ehr_existence(&[alone, among_many, kept])
        .await
        .expect("the existence reads");
    let held: Vec<bool> = existence
        .iter()
        .map(|(_, held)| matches!(held, ferroehr::service::admin::existence::Existence::Exists))
        .collect();
    assert_eq!(held, [false, false, true]);

    let second = replay(&svc, &records).await;
    assert_eq!(
        standings(&second),
        [
            Standing::AlreadyDone,
            Standing::AlreadyDone,
            Standing::NotInStore
        ],
        "{second:?}"
    );
}

/// A restore to a moment before an opt-out: the record does not say what the
/// patient asked for, so the settings are a person's to write, and once they
/// are written the replay finds them.
#[tokio::test]
async fn an_opt_out_is_left_for_a_person_until_it_is_written_again() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let records = [marked(EventActionCode::Update, ehr, "ehr-access")];
    let first = replay(&svc, &records).await;
    assert_eq!(standings(&first), [Standing::ByHand]);
    assert_eq!(first[0].ehr_id, Some(ehr.to_string()));
    assert!(first[0].to_do.is_some_and(|what| what.contains("opt-out")));

    let versions = svc.ehr_access_versions(ehr).await.expect("the versions");
    let (current, _) = versions.first().expect("a current version");
    svc.commit_ehr_access_settings(ehr, current, crate::admin_existence::restricted())
        .await
        .expect("the settings are written again");
    assert_eq!(
        standings(&replay(&svc, &records).await),
        [Standing::AlreadyDone]
    );
}

/// A restore to a moment before the end of a grant: the `ROLE` that holds it
/// is deleted again, once.
#[tokio::test]
async fn an_ended_grant_is_ended_again_once() {
    let (_db, _pool, svc) = repository().await;
    let svc = granting(svc).await;
    let (_, role) = granted(
        &svc,
        "a-client",
        &[capability(
            "data_origin",
            &[scope("origin", "pacs.example")],
        )],
    )
    .await;
    let ended = role.replace("::1", "::2");
    assert_ne!(ended, role, "the deletion wrote the version after it");
    let records = [delivered(
        SOURCE,
        Some("role_delete"),
        (EventActionCode::Delete, ObjectClass::Demographic),
        None,
        &ended,
    )];
    let first = replay(&svc, &records).await;
    assert_eq!(standings(&first), [Standing::Done], "{first:?}");
    let second = replay(&svc, &records).await;
    assert_eq!(standings(&second), [Standing::AlreadyDone], "{second:?}");
}

/// An objection comes back as it was made or withdrawn last. A restriction
/// needs its ground (GDPR Art. 18(1)), so a person places it, and a lift
/// needs none.
#[tokio::test]
async fn a_mark_comes_back_as_it_was_left() {
    let (_db, _pool, svc) = repository().await;
    let (objects, withdrew) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let (restricted, lifted) = (create_ehr(&svc).await, create_ehr(&svc).await);
    svc.set_research_objection(withdrew, true, None)
        .await
        .expect("the backup holds the objection");
    svc.restrict_processing(lifted, None, "gdpr-18-1-a", None)
        .await
        .expect("the backup holds the restriction");
    let records = in_order([
        marked(EventActionCode::Create, objects, "research-objection"),
        marked(EventActionCode::Delete, withdrew, "research-objection"),
        marked(EventActionCode::Create, restricted, "restriction"),
        marked(EventActionCode::Delete, lifted, "restriction"),
    ]);
    let first = replay(&svc, &records).await;
    assert_eq!(
        standings(&first),
        [
            Standing::Done,
            Standing::Done,
            Standing::ByHand,
            Standing::Done
        ],
        "{first:?}"
    );
    let row = svc.research_objection(objects).await.expect("reads");
    assert!(row.objected_at.is_some(), "the objection stands again");
    let row = svc.research_objection(withdrew).await.expect("reads");
    assert!(row.objected_at.is_none(), "its withdrawal too");

    svc.restrict_processing(restricted, None, "gdpr-18-1-b", None)
        .await
        .expect("a person places it with its ground");
    assert_eq!(
        standings(&replay(&svc, &records).await),
        [Standing::AlreadyDone; 4]
    );
}

/// An act whose record names nothing this server can find is told, never
/// passed over.
#[tokio::test]
async fn an_act_without_a_name_is_left_for_a_person() {
    let (_db, _pool, svc) = repository().await;
    let mut nameless = marked(
        EventActionCode::Delete,
        EhrId(uuid::Uuid::now_v7()),
        "ehr-delete",
    );
    nameless["entity"]
        .as_array_mut()
        .expect("entities")
        .retain(|entity| entity["name"] != "ehr");
    let replayed = replay(&svc, &[nameless.clone(), nameless]).await;
    assert_eq!(standings(&replayed), [Standing::ByHand, Standing::ByHand]);
}

/// Each gap the record shows is refused by name before anything is done: a
/// page that was not fetched (FHIR R4 `Bundle.link` `next`), a refused search,
/// a text cut off, and a record that says nothing of this server.
#[test]
fn a_gap_in_the_record_is_refused() {
    let act = marked(
        EventActionCode::Delete,
        EhrId(uuid::Uuid::now_v7()),
        "ehr-delete",
    );
    let whole = bundle(std::slice::from_ref(&act));
    let mut paged: Value = serde_json::from_str(&whole).expect("a Bundle");
    paged["link"] = json!([{ "relation": "next", "url": "https://arr.example.org/?page=2" }]);
    let refused = json!({ "resourceType": "OperationOutcome", "issue": [] });
    let read = |text: &str| Withdrawn::read(text, SOURCE);

    assert!(matches!(
        read(&format!("{whole}\n{paged}")),
        Err(RecordError::PageMissing { document: 2 })
    ));
    assert!(matches!(
        read(&format!("{refused}\n{whole}")),
        Err(RecordError::Refused { document: 1 })
    ));
    assert!(matches!(
        read(&whole[..whole.len() - 1]),
        Err(RecordError::Unreadable { .. })
    ));
    for nothing in ["", &bundle(&[])] {
        assert!(matches!(
            read(nothing),
            Err(RecordError::NotThisServer { .. })
        ));
    }
    assert!(matches!(
        Withdrawn::read(&whole, "another.example.org"),
        Err(RecordError::NotThisServer { .. })
    ));
}

/// The record of another server beside this one's is counted and left out, and
/// a failed act withdrew nothing, yet both kinds say how far the repository
/// heard whom.
#[test]
fn only_what_this_server_did_is_replayed() {
    let ehr = EhrId(uuid::Uuid::now_v7());
    let theirs = delivered(
        "another.example.org",
        Some("admin_ehr_delete"),
        (EventActionCode::Delete, ObjectClass::Ehr),
        Some(ehr),
        &ehr.to_string(),
    );
    let mut failed = marked(EventActionCode::Delete, ehr, "ehr-delete");
    failed["outcome"] = json!("4");
    failed["recorded"] = json!("2026-12-24T09:00:00Z");
    let read = Withdrawn::read(&bundle(&[theirs, failed]), SOURCE).expect("the record reads");
    assert_eq!(read.of_others, 1);
    assert!(read.acts.is_empty(), "{:?}", read.acts);
    assert_eq!(read.heard_until.to_string(), "2026-12-24T09:00:00Z");
}
