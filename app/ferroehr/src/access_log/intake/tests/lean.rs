// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lean intake statement stores what the whole one stores, refuses what
//! it refuses, and a write it is refused goes in whole (#8471).

use std::collections::BTreeSet;

use super::super::gather::{Known, write_jobs, write_known};
use super::super::gathering::Gathering;
use super::super::lean::{LEAN_MAX, takes};
use super::super::tokens::KnownTokens;
use super::super::{GroupWriter, IntakeEntry, take_in};
use super::{indexed, job, keyed_entry, policy, tokens_of, writer};
use crate::system_log::event::AuditEvent;
use crate::system_log::render::CompiledPolicy;
use crate::system_log::store::entries::{entry_tokens, index_row};

/// The EHR `n` of these cases.
fn ehr(n: usize) -> String {
    format!("7d44b88c-4199-4bad-97dc-0000000008{n:02}")
}

/// Whether the writers of `known` send `entries` in the lean statement.
pub(super) fn lean(known: &Known, entries: &[IntakeEntry]) -> bool {
    let settled = known.tokens.batch(entries).expect("a batch").settled;
    let stored = known.parts.stored(entries, jiff::civil::date(2026, 1, 1));
    let sent = super::super::gather::needed(entries)
        .keys()
        .filter(|digest| !stored.contains(*digest))
        .count();
    takes(entries, settled, sent)
}

/// The rows of the entries `uids` as the store keeps them, in the order
/// written, without the id each drew.
async fn rows(conn: &mut sqlx::PgConnection, uids: &[uuid::Uuid]) -> Vec<String> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT (to_jsonb(e) - 'id')::text FROM audit.access_log_entry e \
          WHERE e.uid = ANY ($1) ORDER BY e.id",
    )
    .bind(uids)
    .fetch_all(conn)
    .await
    .expect("the entries read");
    assert_eq!(rows.len(), uids.len(), "each entry once");
    rows
}

/// Two builds of one new entry `event` writes under the stored policy
/// `digest`, as the audit store builds it; `None` when it writes none.
fn twice(
    event: &AuditEvent,
    subject: Option<&str>,
    (digest, compiled): (&[u8], &CompiledPolicy),
) -> Option<[IntakeEntry; 2]> {
    let (entry, _) = keyed_entry(event, subject)?;
    Some([(); 2].map(|()| {
        let index = index_row(event, subject.map(str::to_owned), digest.to_vec());
        IntakeEntry::of(&mut entry.clone(), Some(index))
            .expect("the intake form")
            .with_tokens(entry_tokens(&entry, compiled))
    }))
}

/// Every shape of record goes in by the lean statement with the row the
/// whole one gives it, every column but its id.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test writes each entry in a transaction it rolls back, outside any request"
)]
async fn a_lean_write_stores_the_row_a_whole_write_stores() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (digest, known, mut conn) = writer(&pool).await;
    let compiled = crate::access_log::projection::tests::policy();
    let mut whole = Vec::new();
    let mut batch = Vec::new();
    for (name, event, subject) in crate::access_log::projection::tests::events(&compiled) {
        let under = (digest.as_slice(), &compiled);
        let [first, _] = twice(&event, subject, under).expect("an entry");
        write_known(&mut conn, &known, &[first], None)
            .await
            .unwrap_or_else(|error| panic!("{name}: the first write: {error:?}"));
        let [one, other] = twice(&event, subject, under).expect("an entry");
        let uid = one.uid();
        let mut tx = pool.begin().await.expect("begin");
        take_in(
            &mut tx,
            &[one],
            None,
            &BTreeSet::new(),
            &KnownTokens::default(),
        )
        .await
        .unwrap_or_else(|error| panic!("{name}: the whole write: {error:?}"));
        whole.extend(rows(&mut tx, &[uid]).await);
        tx.rollback().await.expect("the whole write is undone");
        let other = [other];
        assert!(lean(&known, &other), "{name}: nothing it names is new");
        let [other] = other;
        batch.push(other);
    }
    let uids: Vec<_> = batch.iter().map(IntakeEntry::uid).collect();
    while !batch.is_empty() {
        let part: Vec<_> = batch.drain(..batch.len().min(LEAN_MAX)).collect();
        assert!(lean(&known, &part), "a small batch goes in lean");
        write_known(&mut conn, &known, &part, None)
            .await
            .expect("the lean write");
    }
    assert_eq!(rows(&mut conn, &uids).await, whole);
}

/// A batch past the lean statement's size, and one that brings a token the
/// store does not hold, go in whole.
#[tokio::test]
async fn a_large_or_new_batch_is_written_whole() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    let first = [indexed(&ehr(0), &policy, "nurse")];
    assert!(!lean(&known, &first), "nothing is known yet");
    write_known(&mut conn, &known, &first, None)
        .await
        .expect("the first write");
    let many: Vec<_> = (1..=LEAN_MAX + 1)
        .map(|n| indexed(&ehr(n), &policy, "nurse"))
        .collect();
    assert!(lean(&known, &many[..LEAN_MAX]));
    assert!(!lean(&known, &many), "one past the size");
    write_known(&mut conn, &known, &many, None)
        .await
        .expect("the large write");
    let new = [indexed(&ehr(20), &policy, "doctor")];
    assert!(!lean(&known, &new), "a new caller's token");
    write_known(&mut conn, &known, &new, None)
        .await
        .expect("the new caller's write");
    let tokens = tokens_of(&pool, &ehr(0)).await;
    assert_eq!(tokens_of(&pool, &ehr(LEAN_MAX + 1)).await, tokens);
    assert_ne!(tokens_of(&pool, &ehr(20)).await, tokens);
}

/// A lean write naming a shared part the store lost is refused and goes in
/// whole, the part with it, once.
#[tokio::test]
async fn a_lean_write_of_a_lost_part_goes_in_whole() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    write_known(
        &mut conn,
        &known,
        &[indexed(&ehr(0), &policy, "nurse")],
        None,
    )
    .await
    .expect("the first write");
    sqlx::query("DELETE FROM audit.access_log_shared")
        .execute(&mut *conn)
        .await
        .expect("lose the shared part");
    let second = [indexed(&ehr(1), &policy, "nurse")];
    assert!(lean(&known, &second), "the writer still knows the part");
    write_known(&mut conn, &known, &second, None)
        .await
        .expect("the write, refused once and sent again whole");
    let held: Vec<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM audit.access_log_shared s WHERE s.digest = e.shared) \
           FROM audit.access_log_entry e WHERE e.ehr_id = $1::uuid",
    )
    .bind(ehr(1))
    .fetch_all(&mut *conn)
    .await
    .expect("the entry reads");
    assert_eq!(held, [true], "one entry, whose part the store holds");
}

/// A lean write whose coding the store lost is refused and goes in whole,
/// which stores the coding again.
#[tokio::test]
async fn a_lean_write_of_a_lost_coding_goes_in_whole() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    write_known(
        &mut conn,
        &known,
        &[indexed(&ehr(0), &policy, "nurse")],
        None,
    )
    .await
    .expect("the first write");
    sqlx::raw_sql(
        "ALTER TABLE audit.access_log_coding DISABLE TRIGGER USER; \
         DELETE FROM audit.access_log_coding; \
         ALTER TABLE audit.access_log_coding ENABLE TRIGGER USER",
    )
    .execute(&mut *conn)
    .await
    .expect("lose the coding");
    let second = [indexed(&ehr(1), &policy, "nurse")];
    assert!(lean(&known, &second), "the writer still knows the coding");
    write_known(&mut conn, &known, &second, None)
        .await
        .expect("the write, refused once and sent again whole");
    let held: Vec<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM audit.access_log_coding c WHERE c.key = e.coding) \
           FROM audit.access_log_entry e WHERE e.ehr_id = $1::uuid",
    )
    .bind(ehr(1))
    .fetch_all(&mut *conn)
    .await
    .expect("the entry reads");
    assert_eq!(held, [true], "one entry, whose coding the store holds");
}

/// Of the requests one lean statement gathers, the one whose entry the
/// database refuses is refused and the others are written.
#[tokio::test]
async fn a_refused_entry_of_a_lean_batch_refuses_only_its_own_request() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    write_known(
        &mut conn,
        &known,
        &[indexed(&ehr(0), &policy, "nurse")],
        None,
    )
    .await
    .expect("the first write");
    drop(conn);
    let good = vec![indexed(&ehr(1), &policy, "nurse")];
    let mut bad = vec![indexed(&ehr(2), &policy, "nurse")];
    for entry in &mut bad {
        entry.derived.uid = Some("not-a-uuid".to_owned());
    }
    assert!(lean(&known, &good) && lean(&known, &bad));
    let (good, written) = job(good);
    let (bad, refused) = job(bad);
    write_jobs(&pool, &known, vec![bad, good], 2).await;
    assert!(refused.await.expect("an answer").is_err());
    assert!(written.await.expect("an answer").is_ok());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the entries count");
    assert_eq!(count, 2, "the first write and the one not refused");
}

/// A request that stops waiting leaves its entry in the log: the writer
/// holds it from the moment it is handed over.
#[tokio::test]
async fn a_cancelled_request_leaves_its_entry() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let policy = policy(&pool).await;
    let one = Gathering {
        window: std::time::Duration::ZERO,
        writers: 1,
    };
    let writer = GroupWriter::spawn_gathering(&pool, one);
    let left = writer.write(vec![indexed(&ehr(0), &policy, "nurse")]);
    // NOTE: futures `FutureExt::now_or_never`, one poll hands the entry over and the drop cancels it.
    assert!(
        futures::FutureExt::now_or_never(left).is_none(),
        "the request waits for its entry"
    );
    writer
        .write(vec![indexed(&ehr(1), &policy, "nurse")])
        .await
        .expect("the next request, which the one writer takes no earlier");
    assert_eq!(
        tokens_of(&pool, &ehr(0)).await,
        tokens_of(&pool, &ehr(1)).await,
        "the cancelled request's entry stands"
    );
}
