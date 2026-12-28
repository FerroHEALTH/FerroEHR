// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The replay after a restore (#8361): the store holds what it held at the
//! backup, the records are those the lost server delivered afterwards. A plan
//! changes nothing, applying it does each act the record describes in full
//! once, and the rest is left for a person by name. No specification governs a
//! restore: our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::admin::recovery::record::{RecordError, Withdrawn};
use ferroehr::service::admin::recovery::{Plan, Reason, Standing};
use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::message::AuditContext;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::admin_fixture::repository;
use crate::fixtures::create_ehr;
use crate::operator_acts::{drained, recording};
use crate::pmir_operator::operator;
use crate::policy_fixtures::{ADMIN, capability, granted, granting, scope};

const SOURCE: &str = "ferroehr.example.org";
const DELETE: (EventActionCode, ObjectClass) = (EventActionCode::Delete, ObjectClass::Ehr);

/// The document a server delivered of a successful act, recorded `at`.
fn delivered(
    source: &str,
    at: Timestamp,
    operation: Option<&'static str>,
    (action, class): (EventActionCode, ObjectClass),
    ehr: Option<EhrId>,
    object: &str,
) -> Value {
    let mut event = AuditEvent::new(action, class, EventOutcome::Success);
    event.timestamp = at;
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

/// The record of the act `register` on the whole of `ehr`, recorded `at`.
fn marked(at: Timestamp, action: EventActionCode, ehr: EhrId, register: &str) -> Value {
    let object = format!("{register}:ehr-wide");
    let class = (action, ObjectClass::Ehr);
    delivered(SOURCE, at, None, class, Some(ehr), &object)
}

/// The record of the deletion of `ehr` alone, recorded `at`.
fn erased(at: Timestamp, ehr: EhrId) -> Value {
    let (operation, object) = (Some("admin_ehr_delete"), ehr.to_string());
    delivered(SOURCE, at, operation, DELETE, Some(ehr), &object)
}

/// The answer of a repository that holds `records`.
fn bundle(records: &[Value]) -> String {
    let entry: Vec<Value> = records
        .iter()
        .map(|record| json!({ "resource": record }))
        .collect();
    json!({ "resourceType": "Bundle", "type": "searchset", "entry": entry }).to_string()
}

/// An instant an hour after now, when the lost server is lost in these tests.
fn loss() -> Timestamp {
    Timestamp::now() + SignedDuration::from_hours(1)
}

fn read(records: &[Value]) -> Withdrawn {
    Withdrawn::read(&bundle(records), SOURCE, loss()).expect("the record reads")
}

/// The plan of `records` on `svc`, and what applying it made of each act.
async fn replayed(svc: &FerroEhrService, records: &[Value]) -> (Plan, Plan) {
    let (withdrawn, lost_at) = (read(records), loss());
    let since = Timestamp::UNIX_EPOCH;
    let plan = svc
        .recovery_plan(&withdrawn, since, lost_at)
        .await
        .expect("the plan");
    let digest = plan.digest().expect("a digest");
    let by = operator();
    let applied = ferroehr::system_log::access_context::with_roles(
        vec![ADMIN.to_owned()],
        svc.apply_recovery(&by, (&withdrawn, since, lost_at), &digest),
    )
    .await
    .expect("the plan is applied");
    (plan, applied)
}

fn standings(plan: &Plan) -> Vec<Standing> {
    plan.acts.iter().map(|act| act.standing).collect()
}

async fn holds(svc: &FerroEhrService, ehr: EhrId) -> bool {
    let known = svc.admin_ehr_existence(&[ehr]).await.expect("reads");
    matches!(known.as_slice(), [(_, Existence::Exists)])
}

/// A restore to a moment before an erasure: the plan names the record and
/// leaves it, applying it erases it, alone or with many, and a second run
/// finds nothing to do. A record the backup never held is said to be absent.
#[tokio::test]
async fn an_erased_record_is_planned_and_then_erased_once() {
    let (_db, _pool, svc) = repository().await;
    let (alone, among_many) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let kept = create_ehr(&svc).await;
    let at = Timestamp::now();
    let later = |millis| at + SignedDuration::from_millis(millis);
    let records = [
        erased(at, alone),
        marked(later(1), EventActionCode::Delete, among_many, "ehr-delete"),
        erased(later(2), EhrId(uuid::Uuid::now_v7())),
    ];
    let withdrawn = read(&records);
    let plan = svc
        .recovery_plan(&withdrawn, Timestamp::UNIX_EPOCH, loss())
        .await
        .expect("the plan");
    let expected = [Standing::ToDo, Standing::ToDo, Standing::NotInStore];
    assert_eq!(standings(&plan), expected, "{plan:?}");
    assert_eq!(plan.acts[0].ehr_id, Some(alone.to_string()));
    assert!(holds(&svc, alone).await, "a plan changes nothing");

    let (_, applied) = replayed(&svc, &records).await;
    let expected = [Standing::Done, Standing::Done, Standing::NotInStore];
    assert_eq!(standings(&applied), expected, "{applied:?}");
    assert_eq!(applied.left(), 0);
    assert!(!holds(&svc, alone).await && !holds(&svc, among_many).await);
    assert!(holds(&svc, kept).await);

    let (again, _) = replayed(&svc, &records).await;
    assert_eq!(again.left(), 0, "{again:?}");
}

/// Only the plan a person read is applied: with another digest nothing is
/// done.
#[tokio::test]
async fn a_plan_is_applied_by_its_own_digest_alone() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let withdrawn = read(&[erased(Timestamp::now(), ehr)]);
    let range = (&withdrawn, Timestamp::UNIX_EPOCH, loss());
    let refused = svc.apply_recovery(&operator(), range, "0123").await;
    assert!(matches!(refused, Err(ServiceError::Conflict(_))));
    assert!(holds(&svc, ehr).await);
}

/// An erasure is for what was there when it was made: a record or a party
/// created after it stays, under the same id too, and one that names nothing
/// but a patient is left for a person.
#[tokio::test]
async fn nothing_made_after_an_erasure_is_erased() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let svc = granting(svc).await;
    let (agent, _) = granted(&svc, "a-client", &[grant()]).await;
    let before = Timestamp::now() - SignedDuration::from_hours(1);
    let party = delivered(
        SOURCE,
        before,
        Some("admin_party_delete"),
        (EventActionCode::Delete, ObjectClass::Demographic),
        None,
        &agent.to_string(),
    );
    let mut patient = marked(before, EventActionCode::Delete, ehr, "ehr-delete");
    for entity in patient["entity"].as_array_mut().expect("entities") {
        if entity["name"] == "ehr" {
            entity["type"]["code"] = json!("1");
            entity["name"] = Value::Null;
        }
    }
    let (_, applied) = replayed(&svc, &[erased(before, ehr), party, patient]).await;
    let mut stands = standings(&applied);
    stands.sort_by_key(|standing| format!("{standing:?}"));
    let expected = [
        Standing::AlreadyDone,
        Standing::AlreadyDone,
        Standing::ByHand,
    ];
    assert_eq!(stands, expected, "{applied:?}");
    assert!(holds(&svc, ehr).await);
}

/// A restore to a moment before an opt-out: the record does not say what the
/// patient asked for, so the settings are a person's to write, and once they
/// are written the plan finds them.
#[tokio::test]
async fn an_opt_out_is_left_for_a_person_until_it_is_written_again() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let act = marked(Timestamp::now(), EventActionCode::Update, ehr, "ehr-access");
    let records = [act];
    let (_, applied) = replayed(&svc, &records).await;
    assert_eq!(standings(&applied), [Standing::ByHand]);
    assert_eq!(applied.left(), 1);
    let to_do = applied.acts[0].to_do.expect("what to do");
    assert!(to_do.contains("opt-out"), "{to_do}");

    let versions = svc.ehr_access_versions(ehr).await.expect("the versions");
    let (current, _) = versions.first().expect("a current version");
    svc.commit_ehr_access_settings(ehr, current, crate::admin_existence::restricted())
        .await
        .expect("the settings are written again");
    let (plan, _) = replayed(&svc, &records).await;
    assert_eq!(standings(&plan), [Standing::AlreadyDone]);
}

fn grant() -> Value {
    capability("data_origin", &[scope("origin", "pacs.example")])
}

/// The record of `operation` on the version `uid` of a role.
fn on_role(operation: &'static str, action: EventActionCode, uid: &str) -> Value {
    let class = (action, ObjectClass::Demographic);
    delivered(SOURCE, Timestamp::now(), Some(operation), class, None, uid)
}

/// A restore to a moment before the end of a grant: the `ROLE` that holds it
/// is deleted again, once.
#[tokio::test]
async fn an_ended_grant_is_ended_again_once() {
    let (_db, _pool, svc) = repository().await;
    let svc = granting(svc).await;
    let (_, role) = granted(&svc, "a-client", &[grant()]).await;
    let role: VoId = crate::fixtures::object(&role);
    let uid = format!("{role}::{}::2", ferroehr::service::DEFAULT_SYSTEM_ID);
    let records = [on_role("role_delete", EventActionCode::Delete, &uid)];
    let (plan, applied) = replayed(&svc, &records).await;
    assert_eq!(standings(&plan), [Standing::ToDo], "{plan:?}");
    assert_eq!(standings(&applied), [Standing::Done], "{applied:?}");
    let (again, _) = replayed(&svc, &records).await;
    assert_eq!(standings(&again), [Standing::AlreadyDone], "{again:?}");
}

/// A changed role is listed, since the change may have ended a grant, and an
/// operator closes it with a reason the audit trail keeps. A changed person is
/// counted alone.
#[tokio::test]
async fn an_act_is_closed_with_a_reason_the_trail_keeps() {
    let (_db, pool, svc) = repository().await;
    let svc = granting(svc).await;
    let (_, role) = granted(&svc, "a-client", &[grant()]).await;
    let role: VoId = crate::fixtures::object(&role);
    let uid = format!("{role}::{}::2", ferroehr::service::DEFAULT_SYSTEM_ID);
    let records = [
        on_role("role_update", EventActionCode::Update, &uid),
        on_role("person_update", EventActionCode::Update, &uid),
    ];
    let (svc, handle) = recording(svc, &pool).await;
    let (plan, _) = replayed(&svc, &records).await;
    assert_eq!(standings(&plan), [Standing::ByHand]);
    assert_eq!(plan.other_changes, 1);
    let act = plan.acts[0].id.clone();
    let refused = svc
        .close_withdrawal(&operator(), "Jane Doe", Reason::NothingEnded)
        .await;
    assert!(matches!(refused, Err(ServiceError::BadRequest(_))));
    svc.close_withdrawal(&operator(), &act, Reason::NothingEnded)
        .await
        .expect("closed");
    drained(svc, handle).await;

    let kept: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT principal, resource_id FROM audit.audit_event \
          WHERE operation = 'admin_recovery_close'",
    )
    .fetch_all(&pool)
    .await
    .expect("the system log reads");
    let closed = format!("{act}:nothing-ended");
    assert_eq!(kept, [(Some("steward".to_owned()), Some(closed))]);

    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (svc, _handle) = recording(svc, &pool).await;
    let withdrawn = read(&records);
    let plan = svc
        .recovery_plan(&withdrawn, Timestamp::UNIX_EPOCH, loss())
        .await
        .expect("the plan");
    assert_eq!(standings(&plan), [Standing::Closed]);
    assert_eq!(plan.left(), 0);
}

/// An objection comes back as it was made or withdrawn last. A restriction
/// needs its ground (GDPR Art. 18(1)), so a person places it, and a lift
/// needs none. An objection the controller overrode is left as it stands.
#[tokio::test]
async fn a_mark_comes_back_as_it_was_left() {
    let (_db, _pool, svc) = repository().await;
    let (objects, withdrew) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let (restricted, lifted) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let overridden = create_ehr(&svc).await;
    svc.set_research_objection(withdrew, true, None)
        .await
        .expect("the backup holds the objection");
    svc.set_research_objection(overridden, true, Some("a public task"))
        .await
        .expect("the backup holds the override");
    svc.restrict_processing(lifted, None, "gdpr-18-1-a", None)
        .await
        .expect("the backup holds the restriction");
    let act = |ehr, action, register| marked(Timestamp::now(), action, ehr, register);
    let records = [
        act(objects, EventActionCode::Create, "research-objection"),
        act(withdrew, EventActionCode::Delete, "research-objection"),
        act(overridden, EventActionCode::Create, "research-objection"),
        act(restricted, EventActionCode::Create, "restriction"),
        act(lifted, EventActionCode::Delete, "restriction"),
    ];
    let (_, applied) = replayed(&svc, &records).await;
    let of = |ehr: EhrId| {
        let ehr = Some(ehr.to_string());
        let line = applied.acts.iter().find(|act| act.ehr_id == ehr);
        line.map(|act| act.standing)
    };
    for (ehr, standing) in [
        (objects, Standing::Done),
        (withdrew, Standing::Done),
        (overridden, Standing::ByHand),
        (restricted, Standing::ByHand),
        (lifted, Standing::Done),
    ] {
        assert_eq!(of(ehr), Some(standing), "{applied:?}");
    }
    let row = svc.research_objection(objects).await.expect("reads");
    assert!(row.objected_at.is_some(), "the objection stands again");
    let row = svc.research_objection(withdrew).await.expect("reads");
    assert!(row.objected_at.is_none(), "its withdrawal too");
    let row = svc.research_objection(overridden).await.expect("reads");
    assert!(row.ground.is_some(), "the override is not undone");
}

/// A read of a register names the register as the act does, and a failed act
/// changed nothing: neither is replayed.
#[test]
fn a_read_and_a_failed_act_withdraw_nothing() {
    let ehr = EhrId(uuid::Uuid::now_v7());
    let at = Timestamp::now();
    let mut records: Vec<Value> = [
        "ehr-delete",
        "ehr-access",
        "restriction",
        "research-objection",
    ]
    .into_iter()
    .map(|register| marked(at, EventActionCode::Read, ehr, register))
    .collect();
    let mut failed = erased(at, ehr);
    failed["outcome"] = json!("4");
    records.push(failed);
    let withdrawn = read(&records);
    assert!(withdrawn.acts.is_empty(), "{:?}", withdrawn.acts);
}

/// What the restored server writes under the same id counts for neither end of
/// the range, and the record of another system is counted and left out.
#[test]
fn only_what_the_lost_server_did_before_the_loss_counts() {
    let ehr = EhrId(uuid::Uuid::now_v7());
    let lost_at = Timestamp::now();
    let before = lost_at - SignedDuration::from_mins(30);
    let after = lost_at + SignedDuration::from_mins(30);
    let object = ehr.to_string();
    let operation = Some("admin_ehr_delete");
    let theirs = delivered("another", before, operation, DELETE, Some(ehr), &object);
    let text = bundle(&[erased(before, ehr), erased(after, ehr), theirs]);
    let withdrawn = Withdrawn::read(&text, SOURCE, lost_at).expect("the record reads");
    assert_eq!(withdrawn.acts.len(), 1);
    assert_eq!((withdrawn.of_others, withdrawn.after_the_loss), (1, 1));
    assert!(withdrawn.heard_until < lost_at);

    let only_after = bundle(&[erased(after, ehr)]);
    assert!(matches!(
        Withdrawn::read(&only_after, SOURCE, lost_at),
        Err(RecordError::NotThisServer { .. })
    ));
}

/// A repository asked from a later instant than the restored store ends leaves
/// a gap nobody looked at, and no plan is made.
#[tokio::test]
async fn a_list_that_starts_after_the_backup_ends_is_refused() {
    let (_db, pool, svc) = repository().await;
    let (svc, handle) = recording(svc, &pool).await;
    create_ehr(&svc).await;
    svc.close_withdrawal(&operator(), "0123456789abcdef", Reason::NotOurs)
        .await
        .expect("a record the backup holds");
    drained(svc, handle).await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (svc, _handle) = recording(svc, &pool).await;
    let withdrawn = read(&[erased(Timestamp::now(), EhrId(uuid::Uuid::now_v7()))]);
    let since = Timestamp::now() + SignedDuration::from_mins(1);
    let refused = svc.recovery_plan(&withdrawn, since, loss()).await;
    assert!(matches!(refused, Err(ServiceError::BadRequest(_))));
    svc.recovery_plan(&withdrawn, Timestamp::UNIX_EPOCH, loss())
        .await
        .expect("asked from before the end");
}

/// Each gap the record shows is refused by name before anything is done: a
/// page that was not fetched (FHIR R4 `Bundle.link` `next`), a refused search,
/// a text cut off, and a record that says nothing of this server.
#[test]
fn a_gap_in_the_record_is_refused() {
    let whole = bundle(&[erased(Timestamp::now(), EhrId(uuid::Uuid::now_v7()))]);
    let mut paged: Value = serde_json::from_str(&whole).expect("a Bundle");
    paged["link"] = json!([{ "relation": "next", "url": "https://arr.example.org/?page=2" }]);
    let refused = json!({ "resourceType": "OperationOutcome", "issue": [] });
    let read = |text: &str| Withdrawn::read(text, SOURCE, loss());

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
}
