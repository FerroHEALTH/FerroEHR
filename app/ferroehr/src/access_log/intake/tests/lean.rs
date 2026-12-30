// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lean intake statement stores what the whole one stores, refuses what
//! it refuses, and a write it is refused goes in whole (#8471).

use std::collections::BTreeSet;

use super::super::gather::{Known, write_jobs, write_known};
use super::super::gathering::Gathering;
use super::super::lean::{
    LEAN, LEAN_GROUPED, LEAN_MAX, LEAN_MEMBERS_MAX, LEAN_PARTIES, statement_of, takes,
};
use super::super::tokens::KnownTokens;
use super::super::{EntryToken, GroupWriter, IntakeEntry, IntakeMember, columns_of, take_in};
use super::{indexed, job, keyed_entry, policy, tokens_of, writer};
use crate::access_log::member::{Member, PartyClass, Target};
use crate::access_log::seal::ACCESS_LOG;
use crate::access_log::store::AccessLogStore;
use crate::system_log::event::AuditEvent;
use crate::system_log::render::CompiledPolicy;
use crate::system_log::store::entries::{entry_tokens, index_row};

/// Takes every coding out of the store, which its triggers refuse.
const LOSE_CODINGS: &str = "ALTER TABLE audit.access_log_coding DISABLE TRIGGER USER; \
     DELETE FROM audit.access_log_coding; \
     ALTER TABLE audit.access_log_coding ENABLE TRIGGER USER";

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

/// The lean statement the writers of `known` send `entries` in, with their members.
fn lean_statement(known: &Known, entries: &[IntakeEntry]) -> Option<&'static str> {
    let mut batch = known.tokens.batch(entries).expect("a batch");
    let ids = std::mem::take(&mut batch.known);
    let stored = known.parts.stored(entries, jiff::civil::date(2026, 1, 1));
    let (columns, sent, _) = columns_of(entries, &ids, &stored);
    statement_of(entries, &columns.members, batch.settled, sent.len())
}

/// The members of a group that reached `targets`: with and without a subject, a
/// namespace, a count and categories, one whose lookup failed and one with no token.
fn members_of(targets: &[Target]) -> Vec<IntakeMember> {
    let token = |parameter, code: String, shared| EntryToken {
        parameter,
        system: None,
        code: Some(code.into()),
        shared,
    };
    targets
        .iter()
        .enumerate()
        .map(|(position, target)| {
            let full = position % 3 == 0;
            let person = matches!(
                target,
                Target::Ehr(_) | Target::Party(_, PartyClass::Person)
            );
            IntakeMember {
                member: Member {
                    target: *target,
                    subject: (full && person).then(|| format!("subject-{position}")),
                    namespace: (full && person).then(|| "example".to_owned()),
                    lookup_failed: position % 3 == 1 && matches!(target, Target::Ehr(_)),
                    result_count: (position % 2 == 0).then_some(7),
                    categories: full.then(|| r#"{"templates":["t"]}"#.to_owned()),
                },
                tokens: if position % 5 == 4 {
                    Vec::new().into()
                } else {
                    vec![
                        token("type", "rest".to_owned(), true),
                        // The ids follow the digests, so a lean write has to order them.
                        token("entity", format!("z{}", 9 - position % 5), false),
                        token("entity", target.id().to_string(), false),
                    ]
                    .into()
                },
            }
        })
        .collect()
}

/// The members of the groups `uids` as the store keeps them, in the order written,
/// without the ids drawn.
async fn member_rows(conn: &mut sqlx::PgConnection, uids: &[uuid::Uuid]) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT (to_jsonb(m) - 'id' - 'entry_id' || jsonb_build_object('group', e.uid))::text \
           FROM audit.access_log_member m JOIN audit.access_log_entry e ON e.id = m.entry_id \
          WHERE e.uid = ANY ($1) ORDER BY m.id",
    )
    .bind(uids)
    .fetch_all(conn)
    .await
    .expect("the members read")
}

/// The record of a query over several EHRs or parties goes in by the lean statement
/// with the entry and the members the whole one gives it, every column but the ids
/// drawn; one member past its size, and one whose token is new, go in whole.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test writes each group in a transaction it rolls back, outside any request"
)]
async fn a_lean_write_stores_the_members_a_whole_write_stores() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (digest, known, mut conn) = writer(&pool).await;
    let compiled = crate::access_log::projection::tests::policy();
    let (_, event, subject) = crate::access_log::projection::tests::events(&compiled)
        .into_iter()
        .find(|(_, event, _)| event.query.is_some())
        .expect("the record of a query");
    let id = |n: usize| uuid::Uuid::from_u128(0x7d44_b88c + u128::try_from(n).expect("an id"));
    let ehrs = |count: usize| (0..count).map(|n| Target::Ehr(id(n))).collect::<Vec<_>>();
    let parties = vec![
        Target::Party(id(101), PartyClass::Person),
        Target::Ehr(id(102)),
        Target::Party(id(103), PartyClass::Role),
    ];
    let under = (digest.as_slice(), &compiled);
    let group = |targets: &[Target]| {
        twice(&event, subject, under)
            .expect("an entry")
            .map(|entry| entry.with_members(members_of(targets)))
    };
    for (what, targets, statement) in [
        ("one EHR", ehrs(1), Some(LEAN_GROUPED)),
        ("five EHRs", ehrs(5), Some(LEAN_GROUPED)),
        ("the most", ehrs(LEAN_MEMBERS_MAX), Some(LEAN_GROUPED)),
        ("one past it", ehrs(LEAN_MEMBERS_MAX + 1), None),
        ("parties", parties, Some(LEAN_PARTIES)),
    ] {
        let [first, _] = group(&targets);
        let first = [first];
        assert_eq!(lean_statement(&known, &first), None, "{what}: a new token");
        write_known(&mut conn, &known, &first, None)
            .await
            .unwrap_or_else(|error| panic!("{what}: the first write: {error:?}"));
        let [one, other] = group(&targets);
        let uids = [one.uid()];
        let mut tx = pool.begin().await.expect("begin");
        take_in(
            &mut tx,
            &[one],
            None,
            &BTreeSet::new(),
            &KnownTokens::default(),
        )
        .await
        .unwrap_or_else(|error| panic!("{what}: the whole write: {error:?}"));
        let whole = (
            rows(&mut tx, &uids).await,
            member_rows(&mut tx, &uids).await,
        );
        tx.rollback().await.expect("the whole write is undone");
        assert_eq!(whole.1.len(), targets.len(), "{what}: each member once");
        let other = [other];
        assert_eq!(lean_statement(&known, &other), statement, "{what}");
        write_known(&mut conn, &known, &other, None)
            .await
            .unwrap_or_else(|error| panic!("{what}: the second write: {error:?}"));
        let written = (
            rows(&mut conn, &uids).await,
            member_rows(&mut conn, &uids).await,
        );
        assert_eq!(written, whole, "{what}");
    }

    // Two groups and an entry with no member in one statement, each member under its own.
    let [one, _] = group(&ehrs(3));
    let [two, _] = group(&ehrs(5));
    let [alone, _] = twice(&event, subject, under).expect("an entry");
    let uids = [one.uid(), alone.uid(), two.uid()];
    let batch = [one, alone, two];
    assert_eq!(lean_statement(&known, &batch), Some(LEAN_GROUPED));
    assert_eq!(lean_statement(&known, &batch[1..2]), Some(LEAN));
    write_known(&mut conn, &known, &batch, None)
        .await
        .expect("the lean write of two groups");
    for (uid, members) in uids.into_iter().zip([3, 0, 5]) {
        assert_eq!(member_rows(&mut conn, &[uid]).await.len(), members);
    }

    // Groups that go in lean one by one go in whole together once their members or the
    // entries pass the size.
    for (groups, each) in [(2, 20), (LEAN_MAX + 1, 1)] {
        let batch: Vec<_> = (0..groups)
            .map(|_| {
                let [one, _] = group(&ehrs(each));
                one
            })
            .collect();
        assert_eq!(lean_statement(&known, &batch[1..]), Some(LEAN_GROUPED));
        assert_eq!(lean_statement(&known, &batch), None, "{groups} of {each}");
        write_known(&mut conn, &known, &batch, None)
            .await
            .expect("the whole write of the groups");
        for entry in &batch {
            assert_eq!(member_rows(&mut conn, &[entry.uid()]).await.len(), each);
        }
    }
}

/// A group written lean is sealed with its members and verifies, and one of its members
/// changed afterwards is reported.
#[tokio::test]
async fn a_lean_group_is_sealed_and_verifies() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    let targets = [7, 8, 9].map(|n| Target::Ehr(uuid::Uuid::from_u128(n)));
    let group = |n| [indexed(&ehr(n), &policy, "nurse").with_members(members_of(&targets))];
    write_known(&mut conn, &known, &group(0), None)
        .await
        .expect("the first write");
    let second = group(1);
    let uid = second[0].uid();
    assert_eq!(lean_statement(&known, &second), Some(LEAN_GROUPED));
    write_known(&mut conn, &known, &second, None)
        .await
        .expect("the lean write");
    let log = AccessLogStore::new(pool.clone());
    log.seal_committed(&ACCESS_LOG).await.expect("the seals");
    let findings = log
        .verify_windows(&ACCESS_LOG, false)
        .await
        .expect("the verification runs");
    assert!(findings.is_empty(), "{findings:?}");
    let sealed: i64 = sqlx::query_scalar("SELECT last_id FROM audit.access_log_seal_state")
        .fetch_one(&mut *conn)
        .await
        .expect("the seal state reads");
    let newest: i64 = sqlx::query_scalar(
        "SELECT max(m.id) FROM audit.access_log_member m \
           JOIN audit.access_log_entry e ON e.id = m.entry_id WHERE e.uid = $1",
    )
    .bind(uid)
    .fetch_one(&mut *conn)
    .await
    .expect("the newest member reads");
    assert!(newest <= sealed, "the seals reach the group's last member");

    sqlx::raw_sql(
        "ALTER TABLE audit.access_log_member DISABLE TRIGGER USER; \
         UPDATE audit.access_log_member SET subject = 'someone-else' \
          WHERE id = (SELECT max(id) FROM audit.access_log_member WHERE subject IS NOT NULL); \
         ALTER TABLE audit.access_log_member ENABLE TRIGGER USER",
    )
    .execute(&mut *conn)
    .await
    .expect("a member of the lean group is changed");
    let findings = log
        .verify_windows(&ACCESS_LOG, false)
        .await
        .expect("the verification runs");
    assert!(!findings.is_empty(), "the changed member is reported");
}

/// A lean group whose shared part or whose coding the store lost is refused and goes in
/// whole, with its members and what was lost, once.
#[tokio::test]
async fn a_lean_group_of_a_lost_part_or_coding_goes_in_whole() {
    for (lost, loss) in [
        ("shared part", "DELETE FROM audit.access_log_shared"),
        ("coding", LOSE_CODINGS),
    ] {
        let db = testkit::db().await.expect("testkit database");
        let pool = db.pool();
        let (policy, known, mut conn) = writer(&pool).await;
        let targets = [7, 8].map(|n| Target::Ehr(uuid::Uuid::from_u128(n)));
        let group = |n| [indexed(&ehr(n), &policy, "nurse").with_members(members_of(&targets))];
        write_known(&mut conn, &known, &group(0), None)
            .await
            .expect("the first write");
        sqlx::raw_sql(loss)
            .execute(&mut *conn)
            .await
            .unwrap_or_else(|error| panic!("lose the {lost}: {error:?}"));
        let second = group(1);
        let uids = [second[0].uid()];
        assert_eq!(
            lean_statement(&known, &second),
            Some(LEAN_GROUPED),
            "the writer still knows the {lost}"
        );
        write_known(&mut conn, &known, &second, None)
            .await
            .unwrap_or_else(|error| panic!("{lost}: refused once and sent again: {error:?}"));
        assert_eq!(member_rows(&mut conn, &uids).await.len(), 2, "{lost}");
        let held: Vec<bool> = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM audit.access_log_shared s WHERE s.digest = e.shared) \
                AND EXISTS (SELECT FROM audit.access_log_coding c WHERE c.key = e.coding) \
               FROM audit.access_log_entry e WHERE e.uid = ANY ($1)",
        )
        .bind(uids)
        .fetch_all(&mut *conn)
        .await
        .expect("the entry reads");
        assert_eq!(held, [true], "one entry, whose {lost} the store holds");
    }
}

/// A lean group whose tokens retention deleted is refused and goes in whole.
#[tokio::test]
async fn a_lean_group_of_lost_tokens_goes_in_whole() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    let targets = [Target::Ehr(uuid::Uuid::from_u128(7))];
    let group = |n| [indexed(&ehr(n), &policy, "nurse").with_members(members_of(&targets))];
    write_known(&mut conn, &known, &group(0), None)
        .await
        .expect("the first write");
    sqlx::query("SELECT pg_catalog.nextval('audit.audit_search_token_epoch')")
        .execute(&mut *conn)
        .await
        .expect("retention deleted a token");
    let second = group(1);
    let uids = [second[0].uid()];
    assert_eq!(lean_statement(&known, &second), Some(LEAN_GROUPED));
    write_known(&mut conn, &known, &second, None)
        .await
        .expect("the write, refused once and sent again whole");
    assert_eq!(
        member_rows(&mut conn, &uids).await.len(),
        1,
        "one member, once"
    );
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
    sqlx::raw_sql(LOSE_CODINGS)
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
