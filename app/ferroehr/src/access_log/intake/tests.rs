// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gathered writer answers each request by its own outcome (#5881): an
//! entry the database refuses refuses only the request that brought it, and
//! the others of its statement are written once each.

use super::gather::{Job, write_jobs};
use super::{Derived, IntakeEntry};
use crate::access_log::entry::entry_of;
use crate::access_log::retention::stated;
use crate::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};
use crate::system_log::retention::LogRetention;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;

/// The intake form of a granted read of the EHR `ehr`.
fn intake(ehr: &str) -> IntakeEntry {
    let mut event = AuditEvent::new(
        EventActionCode::Read,
        ObjectClass::Ehr,
        EventOutcome::Success,
    );
    event.user_id = "alice".to_owned();
    event.ehr_id = Some(ehr.to_owned());
    event.object_id = Some(ehr.to_owned());
    let retention = stated(
        Some(jiff::civil::date(2031, 11, 8)),
        &LogRetention::default(),
    );
    let mut entry =
        entry_of(&event, None, "cdr-intake-writer.example.org", retention).expect("an entry");
    IntakeEntry::of(&mut entry, None).expect("the intake form")
}

/// A request of `entries`, with the receiver of its answer.
fn job(
    entries: Vec<IntakeEntry>,
) -> (
    Job,
    tokio::sync::oneshot::Receiver<Result<(), std::sync::Arc<super::AccessLogError>>>,
) {
    let (done, answer) = tokio::sync::oneshot::channel();
    (Job { entries, done }, answer)
}

/// Of three requests gathered into one statement, the one whose entry the
/// database refuses is refused, and the other two are written.
#[tokio::test]
async fn a_refused_entry_refuses_only_its_own_request() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let mut refused = intake("7d44b88c-4199-4bad-97dc-0000000000f2");
    refused.derived.uid = Some("not-a-uuid".to_owned());
    let (first, first_answer) = job(vec![intake("7d44b88c-4199-4bad-97dc-0000000000f1")]);
    let (bad, bad_answer) = job(vec![refused]);
    let (last, last_answer) = job(vec![
        intake("7d44b88c-4199-4bad-97dc-0000000000f3"),
        intake("7d44b88c-4199-4bad-97dc-0000000000f4"),
    ]);
    write_jobs(
        &pool,
        &super::gather::Known::default(),
        vec![first, bad, last],
        4,
    )
    .await;
    assert!(
        first_answer.await.expect("an answer").is_ok(),
        "the first request is written"
    );
    assert!(
        bad_answer.await.expect("an answer").is_err(),
        "the refused entry's request is refused"
    );
    assert!(
        last_answer.await.expect("an answer").is_ok(),
        "the last request is written"
    );
    let ehrs: Vec<String> =
        sqlx::query_scalar("SELECT e.ehr_id::text FROM audit.access_log_entry e ORDER BY 1")
            .fetch_all(&pool)
            .await
            .expect("the intake");
    assert_eq!(
        ehrs,
        [
            "7d44b88c-4199-4bad-97dc-0000000000f1",
            "7d44b88c-4199-4bad-97dc-0000000000f3",
            "7d44b88c-4199-4bad-97dc-0000000000f4",
        ],
        "each written entry once, the refused one not at all"
    );
}

/// A statement that fails before the database answers, here because no
/// connection can be had, refuses every request it gathered: none is
/// answered as written.
#[tokio::test]
async fn a_failure_with_no_answer_refuses_every_request() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    pool.close().await;
    let (first, first_answer) = job(vec![intake("7d44b88c-4199-4bad-97dc-0000000000f5")]);
    let (second, second_answer) = job(vec![intake("7d44b88c-4199-4bad-97dc-0000000000f6")]);
    write_jobs(
        &pool,
        &super::gather::Known::default(),
        vec![first, second],
        2,
    )
    .await;
    assert!(first_answer.await.expect("an answer").is_err());
    assert!(second_answer.await.expect("an answer").is_err());
}

/// The reference intake form, built over a `Value` (#5849): the entry's
/// JSON value without its link, canonicalised whole, split, its row without
/// the members its columns give back (#5784), and read at the derive's
/// paths, its digest taken over those stored facts (#6322).
#[expect(
    clippy::disallowed_types,
    reason = "the reference is computed over the entry's ITS-JSON value (#1694 boundary class: \
              canonical form)"
)]
fn through_value(entry: &AccessLogEntry) -> (String, String, Option<(String, String)>, Derived) {
    use openehr_rm::v1_2::common::change_control::canonical_form_impl::canonical_json;
    use serde_json::Value;
    let Value::Object(mut members) = serde_json::to_value(entry).expect("the entry serialises")
    else {
        panic!("an entry is an object");
    };
    members.remove("link");
    let document = Value::Object(members.clone());
    let text = |path: &str| {
        document
            .pointer(path)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let derived = Derived {
        record_type: text("/_type"),
        uid: text("/uid/value"),
        time_recorded: text("/time_recorded/value"),
        ehr_id: text("/ehr_id/value"),
        action_terminology: text("/action/defining_code/terminology_id/value"),
        action_code: text("/action/defining_code/code_string"),
        result_terminology: text("/outcome/result/defining_code/terminology_id/value"),
        result_code: text("/outcome/result/defining_code/code_string"),
        party_id: text("/accessor/party/external_ref/id/value"),
        retain_until: text("/retention/retain_until/value"),
        time_removed: text("/time_removed/value"),
    };
    let mut form = crate::access_log::stored_form::split(members);
    if let Value::Object(row) = &mut form.row {
        row.remove("_type");
        let value_of = |member: Option<&Value>, kind: &str| {
            member
                .and_then(Value::as_object)
                .filter(|object| {
                    object.len() == 2 && object.get("_type").and_then(Value::as_str) == Some(kind)
                })
                .and_then(|object| object.get("value"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        for id in ["uid", "ehr_id"] {
            if value_of(row.get(id), "HIER_OBJECT_ID")
                .is_some_and(|text| crate::access_log::stored_form::column_uuid(&text).is_some())
            {
                row.remove(id);
            }
        }
        if value_of(row.get("time_recorded"), "DV_DATE_TIME")
            .is_some_and(|text| crate::access_log::stored_form::column_instant(&text))
        {
            row.remove("time_recorded");
        }
    }
    let row = canonical_json(&form.row).expect("the row");
    let shared = form.shared.map(|shared| {
        let text = canonical_json(&shared).expect("the shared part");
        (crate::digest::sha256_hex(&text), text)
    });
    let columns = crate::access_log::stored_form::parts::assemble::RowColumns {
        record_type: derived.record_type.as_deref().expect("a class"),
        uid: uuid::Uuid::parse_str(derived.uid.as_deref().expect("a uid")).expect("a UUID"),
        time_recorded: derived
            .time_recorded
            .as_deref()
            .expect("a time")
            .parse()
            .expect("an instant"),
        ehr_id: derived
            .ehr_id
            .as_deref()
            .and_then(crate::access_log::stored_form::column_uuid),
        index: crate::access_log::stored_form::parts::index::IndexColumns {
            request_id: None,
            resource_id: None,
        },
    };
    let digest = crate::access_log::stored_form::parts::facts::facts_digest(
        crate::access_log::stored_form::parts::facts::FORM,
        &row,
        shared.as_ref().map(|(digest, _)| digest.as_str()),
        &columns,
    )
    .expect("the facts digest");
    (crate::digest::hex(&digest), row, shared, derived)
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(4096))]

    /// The intake form written straight from an entry is the one its JSON
    /// value gave: the content digest, the row, the shared part and every
    /// derived column (#5849).
    #[test]
    fn the_intake_form_is_the_one_the_value_path_wrote(
        event in crate::access_log::stored_form::parts::tests::event(),
    ) {
        let retention = stated(Some(jiff::civil::date(2031, 11, 8)), &LogRetention::default());
        if let Some(entry) = entry_of(&event, None, "cdr.example.org", retention) {
            let (digest, row, shared, derived) = through_value(&entry);
            let mut linked = entry;
            let intake = IntakeEntry::of(&mut linked, None).expect("the intake form");
            proptest::prop_assert_eq!(crate::digest::hex(&intake.content_digest), digest);
            proptest::prop_assert_eq!(intake.row, row);
            proptest::prop_assert_eq!(
                intake.shared.as_ref().map(|part| (part.hex.clone(), part.text.clone())),
                shared
            );
            proptest::prop_assert_eq!(intake.derived, derived);
        }
    }
}

/// The index row the writer keeps for `event`, naming its request and
/// object.
fn index_of(event: &AuditEvent) -> super::IndexRow {
    super::IndexRow {
        action: "R",
        outcome: 0,
        principal: Some(event.user_id.clone()),
        patient_id: None,
        resource_id: event.object_id.clone(),
        request_id: event.request_id.clone(),
        client_ip: None,
        ehr_id: event.ehr_id.clone(),
        render_policy: vec![7; 32],
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(2048))]

    /// The intake form written in one pass holds the row, the shared part,
    /// the derived columns and the facts digest the whole form, its cut, the
    /// column step and the columns read from the text gave, byte for byte
    /// (#7111).
    #[test]
    fn the_intake_form_is_the_one_its_text_gave(
        event in crate::access_log::stored_form::parts::tests::event(),
        indexed in proptest::prelude::any::<bool>(),
    ) {
        let retention = stated(Some(jiff::civil::date(2031, 11, 8)), &LogRetention::default());
        let Some(entry) = entry_of(&event, None, "cdr.example.org", retention) else {
            return Ok(());
        };
        let index = indexed.then(|| index_of(&event));
        let whole = crate::access_log::store::canonical_form(&entry).expect("the canonical form");
        let cut = crate::access_log::stored_form::parts::Cut::of(&whole).expect("the form reads");
        let (row, shared) = cut.parts(None).expect("the parts cut");
        let columns = crate::access_log::stored_form::parts::index::IndexColumns {
            request_id: index.as_ref().and_then(|index| index.request_id.as_deref()),
            resource_id: index.as_ref().and_then(|index| index.resource_id.as_deref()),
        };
        let row = crate::access_log::stored_form::parts::index::without_columns(&row, &columns)
            .expect("the row reads");
        let derived = Derived::of(&cut).expect("the columns read");
        let shared_hex = shared
            .as_deref()
            .map(|text| crate::digest::hex(&crate::digest::sha256(text)));
        let digest = crate::access_log::stored_form::parts::facts::facts_digest(
            crate::access_log::stored_form::parts::facts::FORM,
            &row,
            shared_hex.as_deref(),
            &super::row_columns(&derived, index.as_ref()).expect("the row columns"),
        )
        .expect("the facts digest");
        let written = IntakeEntry::stored(&entry, index.clone()).expect("the intake form");
        proptest::prop_assert_eq!(&written.row, &row);
        proptest::prop_assert_eq!(
            written.shared.as_ref().map(|part| (part.hex.as_str(), part.text.as_str())),
            shared_hex.as_deref().zip(shared.as_deref())
        );
        proptest::prop_assert_eq!(&written.derived, &derived);
        proptest::prop_assert_eq!(written.content_digest, digest);
    }
}

/// What an intake form stores: its row, its shared part with its digest, its
/// derived columns and its facts digest; `None` when the entry is refused.
type Stored = Option<(String, Option<(String, String)>, Derived, [u8; 32])>;

/// What `written` stores.
fn stored_of(written: Result<IntakeEntry, super::AccessLogError>) -> Stored {
    written.ok().map(|entry| {
        let shared = entry
            .shared
            .as_ref()
            .map(|part| (part.hex.clone(), part.text.clone()));
        (entry.row, shared, entry.derived, entry.content_digest)
    })
}

/// The entry `event` writes, with its shared-part key; `None` when it writes
/// none.
fn keyed_entry(
    event: &AuditEvent,
    subject: Option<&str>,
) -> Option<(AccessLogEntry, crate::access_log::shared_key::SharedKey)> {
    let retention = stated(
        Some(jiff::civil::date(2031, 11, 8)),
        &LogRetention::default(),
    );
    let entry = entry_of(event, subject, "cdr.example.org", retention)?;
    let key = crate::access_log::shared_key::SharedKey::of(
        event.clone(),
        &entry.system_id,
        &entry.retention,
    )
    .expect("the key");
    Some((entry, key))
}

/// What the entry `event` writes stores through `parts` and as a fresh
/// rendering of its whole form; `None` when it writes no entry.
fn kept_and_fresh(
    event: &AuditEvent,
    subject: Option<&str>,
    parts: &crate::access_log::shared_key::SharedParts,
) -> Option<(Stored, Stored)> {
    let (entry, key) = keyed_entry(event, subject)?;
    let index = Some(index_of(event));
    let kept = stored_of(IntakeEntry::keyed(
        &mut entry.clone(),
        index.clone(),
        &key,
        parts,
    ));
    let fresh = stored_of(IntakeEntry::of(&mut entry.clone(), index));
    Some((kept, fresh))
}

/// Through a miss, a hit, a hit from another access of the same key and a
/// fresh rendering, every record shape stores the same bytes and digests; a
/// change of any key fact takes a new shared part, and a change of any other
/// fact reuses the one kept (#7103).
#[test]
fn a_kept_shared_part_stores_what_a_fresh_rendering_stores() {
    use crate::access_log::shared_key::tests::{KEY_CHANGES, ROW_CHANGES};
    let policy = crate::access_log::projection::tests::policy();
    for (name, event, subject) in crate::access_log::projection::tests::events(&policy) {
        let parts = crate::access_log::shared_key::SharedParts::default();
        for round in ["miss", "hit"] {
            let (kept, fresh) = kept_and_fresh(&event, subject, &parts).expect("an entry");
            assert_eq!(kept, fresh, "{name}: {round}");
        }
        assert_eq!(parts.kept(), 1, "{name}");
        for (fact, change) in ROW_CHANGES {
            let mut changed = event.clone();
            change(&mut changed);
            let (kept, fresh) = kept_and_fresh(&changed, subject, &parts).expect("an entry");
            assert_eq!(kept, fresh, "{name}: {fact}");
            assert_eq!(parts.kept(), 1, "{name}: {fact} shares the kept part");
        }
        let mut distinct = 1;
        for (fact, change) in KEY_CHANGES {
            let mut changed = event.clone();
            change(&mut changed);
            if let Some((kept, fresh)) = kept_and_fresh(&changed, subject, &parts) {
                assert_eq!(kept, fresh, "{name}: {fact}");
                distinct += 1;
                assert_eq!(parts.kept(), distinct, "{name}: {fact} takes its own part");
            }
        }
    }
}

/// A store of two shared parts, filled far past them twice over, still
/// stores for every access what a fresh rendering stores (#7103).
#[test]
fn a_full_shared_part_store_still_stores_what_a_fresh_rendering_stores() {
    use crate::access_log::shared_key::tests::KEY_CHANGES;
    let policy = crate::access_log::projection::tests::policy();
    let parts = crate::access_log::shared_key::SharedParts::with_capacity(2);
    let base = crate::access_log::projection::tests::classified_read(&policy);
    for round in 0..2 {
        for (fact, change) in KEY_CHANGES {
            let mut changed = base.clone();
            change(&mut changed);
            if let Some((kept, fresh)) = kept_and_fresh(&changed, Some("subject-1"), &parts) {
                assert_eq!(kept, fresh, "round {round}: {fact}");
            }
        }
        assert!(parts.kept() <= 2, "round {round}: the store stays bounded");
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(2048))]

    /// Over generated audit events, a miss, a hit and a fresh rendering store
    /// the same bytes and digests (#7103).
    #[test]
    fn a_generated_kept_shared_part_stores_what_a_fresh_rendering_stores(
        event in crate::access_log::stored_form::parts::tests::event(),
    ) {
        let parts = crate::access_log::shared_key::SharedParts::default();
        if let Some((miss, fresh)) = kept_and_fresh(&event, None, &parts) {
            proptest::prop_assert_eq!(&miss, &fresh);
            let (hit, fresh) = kept_and_fresh(&event, None, &parts).expect("an entry");
            proptest::prop_assert_eq!(hit, fresh);
        }
    }
}

/// One gathering writer over `pool`, with the statements in flight `flight`
/// counts and the hold `hold`, and the sender its requests go to (#7545).
fn writer(
    pool: &sqlx::PgPool,
    flight: &super::gather::Flight,
    hold: std::time::Duration,
) -> tokio::sync::mpsc::Sender<Job> {
    let (jobs, queue) = tokio::sync::mpsc::channel(8);
    tokio::spawn(super::gather::gather(
        pool.clone(),
        std::sync::Arc::new(tokio::sync::Mutex::new(queue)),
        std::sync::Arc::new(super::gather::Known::default()),
        std::time::Duration::ZERO,
        hold,
        std::sync::Arc::clone(flight),
    ));
    jobs
}

/// The transactions the entries in the log were written in.
async fn statements(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(DISTINCT e.xmin::text) FROM audit.access_log_entry e")
        .fetch_one(pool)
        .await
        .expect("the intake reads")
}

/// While the other writer's statement is in flight, a request that arrives
/// after the writer took the first one rides the same statement, which is
/// written once the other returns.
#[tokio::test]
async fn a_request_waits_for_the_statement_in_flight_and_rides_the_next() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let flight: super::gather::Flight = std::sync::Arc::new(tokio::sync::watch::Sender::new(1));
    let jobs = writer(&pool, &flight, std::time::Duration::from_secs(30));
    let (first, first_answer) = job(vec![intake("7d44b88c-4199-4bad-97dc-0000000000a1")]);
    jobs.send(first).await.expect("the writer runs");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (second, second_answer) = job(vec![intake("7d44b88c-4199-4bad-97dc-0000000000a2")]);
    jobs.send(second).await.expect("the writer runs");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        statements(&pool).await,
        0,
        "nothing is written while the other is in flight"
    );
    flight.send_replace(0);
    assert!(first_answer.await.expect("an answer").is_ok());
    assert!(second_answer.await.expect("an answer").is_ok());
    assert_eq!(
        statements(&pool).await,
        1,
        "both requests ride one statement"
    );
}

/// A statement in flight that does not return holds a request no longer
/// than the hold: the request is written and answered on its own.
#[tokio::test]
async fn a_statement_that_does_not_return_holds_a_request_only_for_the_hold() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let flight: super::gather::Flight = std::sync::Arc::new(tokio::sync::watch::Sender::new(1));
    let jobs = writer(&pool, &flight, std::time::Duration::from_millis(50));
    let (only, answer) = job(vec![intake("7d44b88c-4199-4bad-97dc-0000000000b1")]);
    jobs.send(only).await.expect("the writer runs");
    let answered = tokio::time::timeout(std::time::Duration::from_secs(20), answer)
        .await
        .expect("the request is answered past the hold");
    assert!(answered.expect("an answer").is_ok());
    assert_eq!(
        flight.borrow().to_owned(),
        1,
        "the other statement is still in flight"
    );
}

/// With no other statement in flight, a request is written at once, so two
/// requests sent apart take two statements.
#[tokio::test]
async fn with_no_statement_in_flight_a_request_is_written_at_once() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let flight: super::gather::Flight = std::sync::Arc::new(tokio::sync::watch::Sender::new(0));
    let jobs = writer(&pool, &flight, std::time::Duration::from_secs(30));
    for ehr in [
        "7d44b88c-4199-4bad-97dc-0000000000c1",
        "7d44b88c-4199-4bad-97dc-0000000000c2",
    ] {
        let (request, answer) = job(vec![intake(ehr)]);
        jobs.send(request).await.expect("the writer runs");
        let answered = tokio::time::timeout(std::time::Duration::from_secs(20), answer)
            .await
            .expect("the request is answered without waiting for the hold");
        assert!(answered.expect("an answer").is_ok());
    }
    assert_eq!(statements(&pool).await, 2);
}
