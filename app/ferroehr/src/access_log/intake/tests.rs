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

/// The access-log entry of alice's granted read of the EHR `ehr`, naming
/// it as the read's object when `object` holds.
fn read_entry(ehr: &str, object: bool) -> AccessLogEntry {
    let mut event = AuditEvent::new(
        EventActionCode::Read,
        ObjectClass::Ehr,
        EventOutcome::Success,
    );
    event.user_id = "alice".to_owned();
    event.ehr_id = Some(ehr.to_owned());
    if object {
        event.object_id = Some(ehr.to_owned());
    }
    let retention = stated(
        Some(jiff::civil::date(2031, 11, 8)),
        &LogRetention::default(),
    );
    entry_of(&event, None, "cdr-intake-writer.example.org", retention).expect("an entry")
}

/// The intake form of a granted read of the EHR `ehr`.
fn intake(ehr: &str) -> IntakeEntry {
    IntakeEntry::of(&mut read_entry(ehr, true), None).expect("the intake form")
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

/// A request's entries go to the population writer only when they span more
/// than one EHR (#7658).
#[test]
fn only_entries_of_more_than_one_ehr_are_a_population_request() {
    let one = "7d44b88c-4199-4bad-97dc-0000000000e1";
    let other = "7d44b88c-4199-4bad-97dc-0000000000e2";
    assert!(!super::gather::spans_ehrs(&[]));
    assert!(!super::gather::spans_ehrs(&[intake(one)]));
    assert!(!super::gather::spans_ehrs(&[intake(one), intake(one)]));
    assert!(super::gather::spans_ehrs(&[intake(one), intake(other)]));
    assert!(super::gather::spans_ehrs(&[
        intake(one),
        intake(one),
        intake(other)
    ]));
}

/// A population request and a request of one EHR written through the
/// writers at once are both written, each by its own writer (#7658).
#[tokio::test]
async fn a_population_request_and_a_read_are_both_written() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let writer = super::GroupWriter::spawn(&pool);
    let population = (1..=40)
        .map(|n| intake(&format!("7d44b88c-4199-4bad-97dc-0000000003{n:02}")))
        .collect();
    let read = vec![intake("7d44b88c-4199-4bad-97dc-0000000004f1")];
    let (wide, one) = tokio::join!(writer.write(population), writer.write(read));
    wide.expect("the population request is written");
    one.expect("the read is written");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the intake");
    assert_eq!(count, 41, "every entry once");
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

/// A demographic query that served several parties stores the bytes and the
/// digest a fresh rendering stores, its shared part among them, and a reader
/// joins them back into the entry it wrote.
#[test]
fn a_query_that_served_parties_keeps_its_shared_part() {
    use crate::access_log::member::PartyClass;
    use crate::system_log::event::{AccessDomain, QueryNaming, ServedParties};
    let mut event = AuditEvent::new(
        EventActionCode::Execute,
        ObjectClass::Query,
        EventOutcome::Success,
    );
    event.domain = AccessDomain::Demographic;
    event.user_id = "alice".to_owned();
    event.request_id = Some("of-parties".to_owned());
    event.result_count = Some(2);
    event.query = Some(QueryNaming::of("AQL", "SELECT p FROM PARTY p", None));
    event.parties = Some(std::sync::Arc::new(ServedParties {
        namespace: "demographic".into(),
        parties: vec![
            (uuid::Uuid::from_u128(1), PartyClass::Person),
            (uuid::Uuid::from_u128(2), PartyClass::Role),
        ],
    }));
    let parts = crate::access_log::shared_key::SharedParts::default();
    for round in ["miss", "hit"] {
        let (kept, fresh) = kept_and_fresh(&event, None, &parts).expect("an entry");
        let (_, shared, ..) = kept.as_ref().expect("the entry is admitted");
        assert!(shared.is_some(), "{round}: who asked is kept");
        assert_eq!(kept, fresh, "{round}");
    }
    let (entry, key) = keyed_entry(&event, None).expect("an entry");
    let stored = IntakeEntry::keyed(&mut entry.clone(), Some(index_of(&event)), &key, &parts)
        .expect("the intake form");
    let shared = stored.shared.as_ref().map(|part| part.text.as_str());
    let columns = super::row_columns(&stored.derived, stored.index.as_ref()).expect("the columns");
    let read =
        crate::access_log::stored_form::parts::assemble::whole(&stored.row, shared, &columns)
            .expect("the parts join");
    let whole = crate::access_log::store::canonical_form(&entry).expect("the canonical form");
    assert_eq!(read, whole);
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

/// An indexed read of the EHR `ehr` under the render policy `policy`, with
/// a shared search token and the caller's token `caller`.
fn indexed(ehr: &str, policy: &[u8], caller: &str) -> IntakeEntry {
    let mut entry = read_entry(ehr, false);
    let index = super::IndexRow {
        action: "R",
        outcome: 0,
        principal: Some("alice".to_owned()),
        patient_id: None,
        resource_id: None,
        request_id: None,
        client_ip: None,
        ehr_id: None,
        render_policy: policy.to_vec(),
    };
    IntakeEntry::of(&mut entry, Some(index))
        .expect("the intake form")
        .with_tokens(vec![
            super::EntryToken {
                parameter: "type",
                system: Some("http://terminology.hl7.org/CodeSystem/audit-event-type".into()),
                code: Some("rest".into()),
                shared: true,
            },
            super::EntryToken {
                parameter: "agent.identifier",
                system: None,
                code: Some(caller.to_owned().into()),
                shared: false,
            },
        ])
}

/// A render policy the store holds, by its digest.
async fn policy(pool: &sqlx::PgPool) -> Vec<u8> {
    sqlx::query_scalar("SELECT audit.register_render_policy('{\"intake_tokens\": true}'::jsonb)")
        .fetch_one(pool)
        .await
        .expect("the render policy")
}

/// The search tokens of the entry of the EHR `ehr`, as the store keeps them.
async fn tokens_of(pool: &sqlx::PgPool, ehr: &str) -> Vec<i32> {
    sqlx::query_scalar(
        "SELECT e.search_tokens FROM audit.access_log_entry e WHERE e.ehr_id = $1::uuid",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the entry")
}

/// The render policy, the writers' learned ids and a connection of a test
/// that writes indexed entries on `pool`.
async fn writer(
    pool: &sqlx::PgPool,
) -> (Vec<u8>, super::gather::Known, crate::db::acquire::Checkout) {
    let policy = policy(pool).await;
    let conn = crate::db::acquire::acquire(pool)
        .await
        .expect("a connection");
    (policy, super::gather::Known::default(), conn)
}

/// Asserts the caller's token `own` an entry names is stored and is not
/// `gone`, the id retention deleted.
async fn assert_stored(pool: &sqlx::PgPool, own: i32, gone: i32) {
    assert_ne!(own, gone, "the deleted id is not named");
    let stored: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM audit.audit_search_token t WHERE t.id = $1)",
    )
    .bind(own)
    .fetch_one(pool)
    .await
    .expect("the token reads");
    assert!(stored, "the entry names a stored token");
}

/// A statement that names the ids the writers learned stores the same search
/// tokens as the statement that resolved their text (#7552).
#[tokio::test]
async fn learned_token_ids_store_the_tokens_their_text_resolved_to() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    let first = "7d44b88c-4199-4bad-97dc-0000000000d1";
    let second = "7d44b88c-4199-4bad-97dc-0000000000d2";
    super::gather::write_known(&mut conn, &known, &[indexed(first, &policy, "nurse")], None)
        .await
        .expect("the first write");
    assert!(known.tokens.held(), "the writer learned the ids");
    super::gather::write_known(
        &mut conn,
        &known,
        &[indexed(second, &policy, "nurse")],
        None,
    )
    .await
    .expect("the second write, by the learned ids");
    let tokens = tokens_of(&pool, first).await;
    assert_eq!(
        tokens.len(),
        2,
        "a shared set and the caller's token: {tokens:?}"
    );
    assert!(tokens.first().is_some_and(|set| *set < 0), "{tokens:?}");
    assert_eq!(tokens_of(&pool, second).await, tokens);
}

/// A token retention deleted while a writer still knew its id is never
/// named by that id: the generation moved, the statement is refused, and the
/// writer writes it again from the text, under a stored token (#7552).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test releases a token as retention does, on a raw pool connection"
)]
async fn a_token_retention_deleted_is_resolved_again_from_its_text() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    let first = "7d44b88c-4199-4bad-97dc-0000000000e1";
    super::gather::write_known(
        &mut conn,
        &known,
        &[indexed(first, &policy, "leaving")],
        None,
    )
    .await
    .expect("the first write");
    let gone = *tokens_of(&pool, first)
        .await
        .last()
        .expect("the caller's token");
    let mut tx = pool.begin().await.expect("begin");
    for statement in [
        "ALTER TABLE audit.access_log_entry DISABLE TRIGGER USER",
        "UPDATE audit.access_log_entry SET search_tokens = '{}'",
        "ALTER TABLE audit.access_log_entry ENABLE TRIGGER USER",
        "SELECT audit.lock_search_tokens()",
        "SELECT set_config('ferroehr.audit_reaping', 'on', true)",
    ] {
        sqlx::query(statement)
            .execute(&mut *tx)
            .await
            .expect("retention's setting");
    }
    let released: i64 = sqlx::query_scalar("SELECT audit.release_search_tokens(ARRAY[$1])")
        .bind(gone)
        .fetch_one(&mut *tx)
        .await
        .expect("retention releases the token no record names");
    // NOTE: our own design (#5762), a test commit of retention that no request makes.
    tx.commit().await.expect("commit");
    assert!(released >= 1, "the caller's token is deleted");
    assert!(known.tokens.held(), "the writer still knows the deleted id");
    let second = "7d44b88c-4199-4bad-97dc-0000000000e2";
    super::gather::write_known(
        &mut conn,
        &known,
        &[indexed(second, &policy, "leaving")],
        None,
    )
    .await
    .expect("the write, refused once and written again from the text");
    let own = *tokens_of(&pool, second)
        .await
        .last()
        .expect("the caller's token");
    assert_stored(&pool, own, gone).await;
}

/// Retention that deletes a token a writer knows the id of, and commits
/// while that writer's statement waits for the writers' hold on the tokens,
/// after the statement took its snapshot: the statement reads the moved
/// epoch once its hold is granted, is refused, and the writer writes the
/// entry again under a stored token (#7552, #7721).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retention_between_the_lookup_and_the_insert_names_no_deleted_token() {
    race_a_deletion(&["SELECT audit.lock_search_tokens()"]).await;
}

/// A deletion of a token that takes no hold of its own first still holds
/// the writers back until it commits: its statement trigger takes the
/// exclusive hold before it moves the epoch, so the writer's statement waits
/// and reads the moved epoch (#7721).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deletion_without_a_hold_of_its_own_names_no_deleted_token() {
    race_a_deletion(&[]).await;
}

/// A writer's statement racing a deletion that runs `before` first, then
/// releases a token the writer knows the id of: the entry the writer stores
/// names no deleted token.
#[expect(
    clippy::disallowed_methods,
    reason = "a test runs retention on a raw pool connection beside a waiting writer"
)]
async fn race_a_deletion(before: &[&'static str]) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let policy = policy(&pool).await;
    let known = std::sync::Arc::new(super::gather::Known::default());
    let first = "7d44b88c-4199-4bad-97dc-0000000000f7";
    {
        let mut conn = crate::db::acquire::acquire(&pool)
            .await
            .expect("a connection");
        super::gather::write_known(
            &mut conn,
            &known,
            &[indexed(first, &policy, "racing")],
            None,
        )
        .await
        .expect("the first write");
    }
    let gone = *tokens_of(&pool, first)
        .await
        .last()
        .expect("the caller's token");
    let mut unnamed = pool.begin().await.expect("begin");
    for statement in [
        "ALTER TABLE audit.access_log_entry DISABLE TRIGGER USER",
        "UPDATE audit.access_log_entry SET search_tokens = '{}'",
        "ALTER TABLE audit.access_log_entry ENABLE TRIGGER USER",
    ] {
        sqlx::query(statement)
            .execute(&mut *unnamed)
            .await
            .expect("no record names the token");
    }
    // NOTE: our own design (#5762), a test commit that unnames tokens, which no request makes.
    unnamed.commit().await.expect("commit");
    let mut retention = pool.begin().await.expect("begin");
    for statement in before
        .iter()
        .chain(&["SELECT set_config('ferroehr.audit_reaping', 'on', true)"])
        .copied()
    {
        sqlx::query(statement)
            .execute(&mut *retention)
            .await
            .expect("retention's setting");
    }
    let released: i64 = sqlx::query_scalar("SELECT audit.release_search_tokens(ARRAY[$1])")
        .bind(gone)
        .fetch_one(&mut *retention)
        .await
        .expect("retention releases the token no record names");
    assert!(released >= 1, "the caller's token is deleted");
    let second = "7d44b88c-4199-4bad-97dc-0000000000f8";
    let writer = tokio::spawn({
        let (pool, known, policy) = (pool.clone(), std::sync::Arc::clone(&known), policy.clone());
        async move {
            let mut conn = crate::db::acquire::acquire(&pool)
                .await
                .expect("a connection");
            super::gather::write_known(
                &mut conn,
                &known,
                &[indexed(second, &policy, "racing")],
                None,
            )
            .await
        }
    });
    let mut waited = false;
    for _ in 0..200 {
        waited = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pg_locks l WHERE l.locktype = 'advisory' \
             AND NOT l.granted AND l.classid::int = hashtext('audit.audit_search_token') \
             AND l.objid = 0 AND l.objsubid = 2)",
        )
        .fetch_one(&pool)
        .await
        .expect("the lock table reads");
        if waited {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(waited, "the writer's statement waits for the writers' hold");
    // NOTE: our own design (#5762), a test commit of retention that no request makes.
    retention.commit().await.expect("retention commits");
    writer
        .await
        .expect("the writer task")
        .expect("the write, refused once and written again from the text");
    let own = *tokens_of(&pool, second)
        .await
        .last()
        .expect("the caller's token");
    assert_stored(&pool, own, gone).await;
}
