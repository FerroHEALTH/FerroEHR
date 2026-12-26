// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One access record per request, with a member per EHR it reached (#7667),
//! against a real `PostgreSQL` (shared testkit harness).
//!
//! A request that reaches several EHRs writes one entry and one member per
//! EHR (EHDS Annex II 3.2, "every access event or group of events"). Each
//! EHR's log, the ITI-81 search by patient, agent and patient identifier,
//! the erasure of one person's record and the seals answer as they do for
//! one entry per EHR (EHDS Art. 9(2)). No openEHR spec governs audit
//! storage: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::access_log::checkpoint::Checkpoints;
use ferroehr::access_log::search::LogQuery;
use ferroehr::db::domain::DomainPools;
use ferroehr::system_log::event::{
    AuditEvent, EntryScope, EventActionCode, EventOutcome, ObjectClass,
};
use ferroehr::system_log::sender::{
    AuditHandle, AuditSender, ResolvedSubject, SubjectLookup, SubjectResolver, start,
};
use ferroehr::system_log::store::{
    AuditCriterion, AuditElement, AuditSearchFilter, AuditStore, AuditToken, AuditTokenSystem,
};
use ferroehr::versioning::signature::trust::TrustedCertificates;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use sqlx::{AssertSqlSafe, Connection as _, PgPool};

/// The system the log records as.
const SYSTEM: &str = "cdr.example.org";

/// The requests the seed records.
const REQUESTS: u32 = 20;

/// The EHRs each request reaches.
const PER_REQUEST: u32 = 3;

/// The EHRs the requests choose from.
const EHRS: u32 = 10;

/// The users who query.
const USERS: u32 = 4;

/// The EHR id of EHR `n`.
fn ehr(n: u32) -> String {
    format!("7d44b88c-4199-4bad-97dc-{n:012x}")
}

/// The subject of care of EHR `n`.
pub(crate) fn patient(n: u32) -> String {
    format!("patient-{n:012x}")
}

/// A resolver that names the subject of every EHR.
fn subjects() -> SubjectResolver {
    Arc::new(|ehr_id: String| {
        Box::pin(async move {
            SubjectLookup::Found(ResolvedSubject {
                id: format!("patient-{}", ehr_id.get(24..).unwrap_or_default()),
                namespace: Some("nl.example.patients".to_owned()),
            })
        })
    })
}

/// The EHRs request `r` reaches.
fn reached(r: u32) -> Vec<u32> {
    (0..PER_REQUEST).map(|k| (r * 7 + k * 3) % EHRS).collect()
}

/// The records of request `r`, as the middleware hands them over: the
/// statement's own and one member event per EHR it served.
fn request(r: u32) -> Vec<AuditEvent> {
    let request_id = format!("request-{r}");
    let user = format!("user-{}", r % USERS);
    let mut statement = AuditEvent::new(
        EventActionCode::Execute,
        ObjectClass::Query,
        EventOutcome::Success,
    );
    statement.user_id.clone_from(&user);
    statement.request_id = Some(request_id.clone());
    statement.client_ip = Some(format!("10.0.0.{r}"));
    let mut events = vec![statement];
    for n in reached(r) {
        let mut member = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Ehr,
            EventOutcome::Success,
        );
        member.user_id.clone_from(&user);
        member.request_id = Some(request_id.clone());
        member.client_ip = Some(format!("10.0.0.{r}"));
        member.ehr_id = Some(ehr(n));
        member.entry = EntryScope::Member;
        events.push(member);
    }
    events
}

/// The seeded log: its database, its drain and its checkpoints.
pub(crate) struct Seeded {
    pub(crate) db: testkit::TestDb,
    drain: Option<AuditHandle>,
    pub(crate) sender: AuditSender,
    pub(crate) checkpoints: Checkpoints,
}

impl Drop for Seeded {
    fn drop(&mut self) {
        drop(self.drain.take());
    }
}

/// A fresh log holding the [`REQUESTS`] requests, every record written.
pub(crate) async fn seed() -> Seeded {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let config = ferroehr::system_log::config::AuditConfig {
        enabled: true,
        ..ferroehr::system_log::config::AuditConfig::default()
    };
    let (sender, drain) = start(config, Some(subjects()), pools.audit.clone())
        .await
        .expect("the audit drain starts");
    let signer =
        crate::access_log_checkpoint::keyring(&crate::access_log_checkpoint::generate_key());
    let checkpoints = Checkpoints::new(
        pools.audit.clone(),
        SYSTEM.to_owned(),
        signer,
        Arc::new(TrustedCertificates::default()),
    );
    assert!(
        sender.store().use_access_log(checkpoints.store().clone()),
        "the store takes the access log"
    );
    for r in 0..REQUESTS {
        sender
            .record(request(r), None)
            .await
            .expect("the request is recorded");
    }
    let expected = i64::from(REQUESTS * (1 + PER_REQUEST));
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let records = written(&pool).await;
        if records == expected {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{records} of {expected} records"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Seeded {
        db,
        drain: Some(drain),
        sender,
        checkpoints,
    }
}

/// How many records the access log holds, entries and members.
pub(crate) async fn written(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit.access_log_record")
        .fetch_one(pool)
        .await
        .expect("the access log is counted")
}

/// The ITI-81 total of the records `criteria` match.
pub(crate) async fn found(store: &AuditStore, criteria: Vec<AuditCriterion>) -> i64 {
    store
        .search(&AuditSearchFilter {
            criteria,
            count: 1,
            total: true,
            ..AuditSearchFilter::default()
        })
        .await
        .expect("the ITI-81 search answers")
        .total
        .expect("the search counts")
}

/// How many requests reached EHR `n`.
pub(crate) fn reaching(n: u32) -> i64 {
    i64::try_from((0..REQUESTS).filter(|r| reached(*r).contains(&n)).count()).expect("a count")
}

/// An erasure ground.
pub(crate) fn ground() -> NonEmptyVec<DvCodedText> {
    NonEmptyVec::new(vec![
        serde_json::from_value(serde_json::json!({
            "_type": "DV_CODED_TEXT", "value": "erasure",
            "defining_code": { "terminology_id": { "value": "local" }, "code_string": "erased" }
        }))
        .expect("the ground reads"),
    ])
    .expect("one ground")
}

/// The time of an erasure.
pub(crate) fn removed() -> DvDateTime {
    serde_json::from_value(serde_json::json!({
        "_type": "DV_DATE_TIME", "value": "2031-11-08T00:00:00Z"
    }))
    .expect("the time reads")
}

/// The records of EHR `n`'s log.
async fn log_of(seeded: &Seeded, n: u32) -> Vec<AccessLogRecord> {
    seeded
        .checkpoints
        .store()
        .search(&LogQuery {
            ehr_id: Some(ehr(n)),
            ..LogQuery::default()
        })
        .await
        .expect("the EHR's log is read")
}

/// A request writes one entry and one member per EHR, and each EHR's log,
/// the ITI-81 search by patient, by patient identifier and by agent, the
/// erasure of one person's record and the seals answer as they do with one
/// entry per EHR.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_grouped_log_reads_searches_erases_and_verifies_per_ehr() {
    let seeded = seed().await;
    let pool = seeded.db.pool();
    let store = seeded.sender.store();

    let entries: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the entries are counted");
    assert_eq!(entries, i64::from(REQUESTS), "one entry per request");
    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_member")
        .fetch_one(&pool)
        .await
        .expect("the members are counted");
    assert_eq!(
        members,
        i64::from(REQUESTS * PER_REQUEST),
        "one member per EHR"
    );
    let findings = crate::fixtures::verify_chain(&pool)
        .await
        .expect("the chains are verified");
    assert!(
        findings.is_empty(),
        "the grouped log verifies: {findings:?}"
    );

    for n in [0, 3, 7] {
        assert_eq!(
            found(store, vec![AuditCriterion::Patient(vec![patient(n)])]).await,
            reaching(n),
            "the patient of EHR {n}"
        );
        assert_eq!(
            found(
                store,
                vec![AuditCriterion::Element(
                    AuditElement::PatientIdentifier,
                    vec![AuditToken {
                        system: AuditTokenSystem::Any,
                        code: Some(patient(n)),
                    }],
                )]
            )
            .await,
            reaching(n),
            "the patient identifier of EHR {n}"
        );
        let own = log_of(&seeded, n).await;
        assert_eq!(i64::try_from(own.len()).expect("a count"), reaching(n));
        for record in &own {
            let AccessLogRecord::AccessLogEntry(entry) = record else {
                panic!("a member reads as an entry: {record:?}");
            };
            assert_eq!(
                entry.ehr_id.as_ref().map(|id| id.value().to_owned()),
                Some(ehr(n))
            );
            let uid = uuid::Uuid::parse_str(entry.uid.value()).expect("a uuid");
            assert!(
                ferroehr::access_log::member::position(uid).is_some(),
                "a member's uid names its position"
            );
        }
    }
    let per_user = i64::from(REQUESTS.div_euclid(USERS) * (1 + PER_REQUEST));
    assert_eq!(
        found(
            store,
            vec![AuditCriterion::Agent(vec!["user-1".to_owned()])]
        )
        .await,
        per_user,
        "the agent's records: each request's entry and its members"
    );
    assert_eq!(
        found(store, Vec::new()).await,
        i64::from(REQUESTS * (1 + PER_REQUEST))
    );

    // One person's record is erased: that member alone becomes a tombstone.
    let log = seeded.checkpoints.store();
    let before: Vec<i64> = (0..EHRS).map(reaching).collect();
    let own = log_of(&seeded, 3).await;
    let Some(AccessLogRecord::AccessLogEntry(erased)) = own.first() else {
        panic!("EHR 3's log holds entries: {own:?}");
    };
    log.tombstone(erased.uid.value(), removed(), ground())
        .await
        .expect("the tombstone is written")
        .expect("the member is there");
    for n in 0..EHRS {
        let expected = before[usize::try_from(n).expect("an index")] - i64::from(n == 3);
        assert_eq!(
            i64::try_from(log_of(&seeded, n).await.len()).expect("a count"),
            expected,
            "EHR {n}'s log after one member of EHR 3 is erased"
        );
    }
    assert!(matches!(
        log.read(erased.uid.value()).await.expect("read"),
        Some(AccessLogRecord::AccessLogTombstone(_))
    ));
    assert_eq!(
        found(store, Vec::new()).await,
        i64::from(REQUESTS * (1 + PER_REQUEST)) - 1
    );
    let groups_live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_entry WHERE time_removed IS NULL",
    )
    .fetch_one(&pool)
    .await
    .expect("the live entries are counted");
    assert_eq!(groups_live, i64::from(REQUESTS), "the group stays whole");

    // A group is erased: its members go with it.
    let group_uid: uuid::Uuid =
        sqlx::query_scalar("SELECT e.uid FROM audit.access_log_entry e ORDER BY e.id DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .expect("the newest entry");
    log.tombstone(&group_uid.to_string(), removed(), ground())
        .await
        .expect("the tombstone is written")
        .expect("the entry is there");
    let live_members: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_member m \
           JOIN audit.access_log_entry e ON e.id = m.entry_id \
          WHERE e.uid = $1 AND m.tombstone IS NULL",
    )
    .bind(group_uid)
    .fetch_one(&pool)
    .await
    .expect("the group's live members are counted");
    assert_eq!(live_members, 0, "a group's erasure replaces its members");

    let findings = crate::fixtures::verify_chain(&pool)
        .await
        .expect("the chains are verified");
    assert!(
        findings.is_empty(),
        "the log verifies over the tombstones: {findings:?}"
    );
}

/// Run `statement` with the member table's triggers off, as only its owner
/// can: the change the seals detect.
#[expect(
    clippy::disallowed_methods,
    reason = "a test changes the log on a raw pool connection, outside any request"
)]
pub(crate) async fn tamper(pool: &PgPool, statement: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    for statement in [
        "ALTER TABLE audit.access_log_member DISABLE TRIGGER USER",
        statement,
        "ALTER TABLE audit.access_log_member ENABLE TRIGGER USER",
    ] {
        sqlx::query(AssertSqlSafe(statement.to_owned()))
            .execute(&mut *tx)
            .await
            .expect("the change");
    }
    tx.commit().await.expect("commit");
}

/// A member moved to another EHR, or removed, inside a sealed window is
/// reported, as a changed or removed entry is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_or_removed_member_is_reported() {
    for change in [
        "UPDATE audit.access_log_member SET ehr_id = '7d44b88c-4199-4bad-97dc-0000000000ff' \
          WHERE id = (SELECT min(id) FROM audit.access_log_member)",
        "UPDATE audit.access_log_member SET subject = 'someone-else' \
          WHERE id = (SELECT min(id) FROM audit.access_log_member)",
        "DELETE FROM audit.access_log_member \
          WHERE id = (SELECT min(id) FROM audit.access_log_member)",
    ] {
        let seeded = seed().await;
        let pool = seeded.db.pool();
        let findings = crate::fixtures::verify_chain(&pool)
            .await
            .expect("the chains are verified");
        assert!(findings.is_empty(), "the log verifies first: {findings:?}");
        tamper(&pool, change).await;
        let findings = crate::fixtures::verify_chain(&pool)
            .await
            .expect("the chains are verified");
        assert!(!findings.is_empty(), "{change} is reported");
    }
}
