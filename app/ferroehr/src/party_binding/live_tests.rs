// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The binding copy holds at most its capacity of lookups and of names, and
//! a lookup or a name the cap evicted is read again with the store's
//! answer, so the cap changes no answer (#5926). Concurrent misses of one
//! login share one store read (#6374). A lookup is taken only when the
//! store's read found no binding stamp unseen that reaches it (#6875). A
//! miss waiting for another request's read keeps no connection (#7029).

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ferrohealth_smart::party::source::{Lookup, PartyRecord};
use ferrohealth_smart::party::{Markers, Membership, PartyRef, PartyState};
use uuid::Uuid;

use super::{BindingCopy, Change, Filled, LiveBindings, LookupKey};
use crate::db::snapshot::Snapshot;
use crate::party_binding::grants::live::revisions::BindingsRead;

/// The entries the copies keep in these tests.
const CAP: u64 = 8;

/// More keys than [`CAP`].
const KEYS: usize = 64;

/// A read of the store's revisions that found no binding stamp unseen.
const SEEN: Option<&BindingsRead> = Some(&BindingsRead::Seen);

/// A copy of [`CAP`] lookups and names, which holds what it reads.
fn holding() -> LiveBindings {
    holding_copy(BindingCopy::new(CAP))
}

/// The bindings over `copy`.
fn holding_copy(copy: BindingCopy) -> LiveBindings {
    LiveBindings {
        copy: Arc::new(copy),
    }
}

/// The key of the `n`th login.
fn key(n: usize) -> LookupKey {
    LookupKey {
        issuer: "https://idp.example".to_owned(),
        identifier_type: "sub".to_owned(),
        value: format!("login-{n}"),
        group_issuer: n
            .is_multiple_of(2)
            .then(|| "https://groups.example".to_owned()),
        today: "2026-11-17".to_owned(),
    }
}

/// `lookup`, resting on no party.
fn filled(lookup: Lookup) -> Filled {
    Filled {
        lookup,
        parties: Vec::new(),
    }
}

/// What the store answers for the `n`th login.
fn found(n: usize) -> Lookup {
    if n.is_multiple_of(7) {
        return Lookup::Deprovisioned;
    }
    let party = PartyRef::new("ferroehr", "PERSON", format!("{n}"));
    let ward = PartyRef::new("ferroehr", "GROUP", "ward");
    Lookup::Parties(vec![
        PartyRecord::new(party, PartyState::Active, Markers::PROFESSIONAL)
            .with_memberships(vec![Membership::new(ward, "ward-1")]),
    ])
}

/// The snapshot `xmin:xmax:` with no transaction running.
fn snapshot(xmax: u64) -> Arc<Snapshot> {
    Arc::new(format!("{xmax}:{xmax}:").parse().expect("a snapshot reads"))
}

/// A read of the store's revisions that found `changes` unseen by the copy
/// at `generation`, under the snapshot `xmax`.
fn behind(changes: &str, xmax: u64, generation: u64) -> BindingsRead {
    BindingsRead::Behind {
        changes: Some(Change::read_all(&format!("[{changes}]"))),
        snapshot: Some(snapshot(xmax)),
        generation,
    }
}

/// The stamp of the key of the `n`th login.
fn key_change(n: usize) -> String {
    format!(r#"{{"k": {}}}"#, super::key_number(&key(n)))
}

#[tokio::test]
async fn the_lookups_stay_under_the_cap_and_an_evicted_one_reads_the_store() {
    let bindings = holding();
    let reads = AtomicUsize::new(0);
    for round in 0..2 {
        for n in 0..KEYS {
            let read = async {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok::<_, Infallible>(filled(found(n)))
            };
            let lookup = bindings
                .lookup(key(n), SEEN, read)
                .await
                .expect("the read succeeds");
            assert_eq!(lookup, found(n), "round {round}, login {n}");
        }
        bindings.copy.lookups.run_pending_tasks().await;
        let (lookups, _) = bindings.held();
        assert!(lookups.entries <= CAP, "{lookups:?} within {CAP}");
        assert!(lookups.bytes > 0, "{lookups:?} weighs its entries");
    }
    assert!(
        reads.load(Ordering::Relaxed) > KEYS,
        "the evicted lookups were read again"
    );
}

/// A held lookup is taken while the store's read finds no stamp unseen, and
/// read again once a read finds a stamp that reaches it, whatever the
/// notification's delay; the copy then moves to that read's snapshot
/// (#6048, #6875).
#[tokio::test]
async fn a_lookup_a_stamp_unseen_reaches_is_read_again() {
    let bindings = holding();
    let reads = AtomicUsize::new(0);
    let at = |store: BindingsRead| {
        let (bindings, reads) = (&bindings, &reads);
        async move {
            let read = async {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok::<_, Infallible>(filled(found(1)))
            };
            bindings
                .lookup(key(1), Some(&store), read)
                .await
                .expect("the read succeeds")
        }
    };
    at(BindingsRead::Seen).await;
    at(BindingsRead::Seen).await;
    assert_eq!(
        reads.load(Ordering::Relaxed),
        1,
        "held while none is unseen"
    );
    at(behind(&key_change(2), 10, 0)).await;
    assert_eq!(
        reads.load(Ordering::Relaxed),
        1,
        "held past a stamp of another key"
    );
    let held = bindings.confirmed_at();
    assert_eq!(held.generation, 1, "the copy moved");
    assert_eq!(
        held.snapshot.as_deref(),
        Some(&*snapshot(10)),
        "to the read's snapshot"
    );
    at(behind(&key_change(1), 20, 1)).await;
    assert_eq!(reads.load(Ordering::Relaxed), 2, "read again past its own");
    at(BindingsRead::Seen).await;
    assert_eq!(reads.load(Ordering::Relaxed), 2, "held at the read");
    at(behind(&key_change(1), 15, 1)).await;
    assert_eq!(
        reads.load(Ordering::Relaxed),
        2,
        "a read the copy's newer snapshot covers drops nothing"
    );
}

/// A read that judged no stamp reads the store and holds nothing.
#[tokio::test]
async fn a_read_that_judged_no_stamp_holds_nothing() {
    let bindings = holding();
    let reads = AtomicUsize::new(0);
    for _ in 0..2 {
        let read = async {
            reads.fetch_add(1, Ordering::Relaxed);
            Ok::<_, Infallible>(filled(found(1)))
        };
        bindings
            .lookup(
                key(1),
                Some(&BindingsRead::Unread {
                    newest_stamp: i64::MAX,
                }),
                read,
            )
            .await
            .expect("the read succeeds");
    }
    assert_eq!(reads.load(Ordering::Relaxed), 2, "each read the store");
    assert!(
        bindings.copy.lookups.get(&key(1)).await.is_none(),
        "nothing held"
    );
}

/// A lookup read before a confirmation that a stamp reached, and held after
/// it, is dropped: its read may predate the stamp, which the copy's moved
/// snapshot saw (#6875).
#[tokio::test]
async fn a_lookup_read_between_a_stamp_and_its_confirmation_is_dropped() {
    let bindings = holding();
    let reads = AtomicUsize::new(0);
    let stale = async {
        reads.fetch_add(1, Ordering::Relaxed);
        let changes = Change::read_all(&format!("[{}]", key_change(1)));
        bindings
            .copy
            .confirm(&changes, Some(&snapshot(10)), 0)
            .await;
        Ok::<_, Infallible>(filled(Lookup::Deprovisioned))
    };
    let answered = bindings
        .lookup(key(1), SEEN, stale)
        .await
        .expect("the read succeeds");
    assert_eq!(
        answered,
        Lookup::Deprovisioned,
        "the request answers its read"
    );
    assert!(
        bindings.copy.lookups.get(&key(1)).await.is_none(),
        "the read the confirmation overtook is not held"
    );
    let fresh = async {
        reads.fetch_add(1, Ordering::Relaxed);
        Ok::<_, Infallible>(filled(found(1)))
    };
    let lookup = bindings
        .lookup(key(1), SEEN, fresh)
        .await
        .expect("the read succeeds");
    assert_eq!(lookup, found(1), "the next request reads the store");
    assert_eq!(reads.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn the_names_stay_under_the_cap_and_an_evicted_one_reads_the_store() {
    let bindings = holding();
    let reads = AtomicUsize::new(0);
    let parties: Vec<(Uuid, Option<String>)> = (0..KEYS)
        .map(|n| (Uuid::now_v7(), (n % 3 != 0).then(|| format!("Person {n}"))))
        .collect();
    for round in 0..2 {
        for (party, name) in &parties {
            let read = async {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok::<_, Infallible>(name.clone())
            };
            let answer = bindings
                .name(*party, read)
                .await
                .expect("the read succeeds");
            assert_eq!(&answer, name, "round {round}");
        }
        bindings.copy.names.run_pending_tasks().await;
        let (_, names) = bindings.held();
        assert!(names.entries <= CAP, "{names:?} within {CAP}");
    }
    assert!(
        reads.load(Ordering::Relaxed) > KEYS,
        "the evicted names were read again"
    );
}

/// What `misses` concurrent lookups of login 1 at the store read `store`
/// answer, and how many store reads they made, each read answering `answer`
/// after a pause.
async fn concurrent<E: Clone>(
    bindings: &LiveBindings,
    misses: usize,
    store: &BindingsRead,
    answer: Result<Lookup, E>,
) -> (Vec<Result<Lookup, E>>, usize) {
    let reads = AtomicUsize::new(0);
    let lookups = (0..misses).map(|_| {
        let read = async {
            reads.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            answer.clone().map(filled)
        };
        bindings.lookup(key(1), Some(store), read)
    });
    let answers = futures::future::join_all(lookups).await;
    (answers, reads.load(Ordering::Relaxed))
}

/// Concurrent misses of one login on a cold copy share one store read and
/// are all answered what the store holds (#6374).
#[tokio::test]
async fn concurrent_misses_of_one_login_make_one_store_read() {
    let bindings = holding();
    let (answers, reads) = concurrent(
        &bindings,
        16,
        &BindingsRead::Seen,
        Ok::<_, Infallible>(found(1)),
    )
    .await;
    for answer in answers {
        assert_eq!(answer.expect("the read succeeds"), found(1));
    }
    assert_eq!(reads, 1, "one store read");
}

/// A failed read holds nothing, so each waiter behind it reads on its own.
#[tokio::test]
async fn a_failed_read_leaves_each_miss_to_read_on_its_own() {
    let bindings = holding();
    let (answers, reads) =
        concurrent(&bindings, 4, &BindingsRead::Seen, Err::<Lookup, _>("down")).await;
    for answer in answers {
        assert_eq!(answer, Err("down"));
    }
    assert_eq!(reads, 4, "each miss read the store");
    assert!(
        bindings.copy.lookups.get(&key(1)).await.is_none(),
        "nothing held"
    );
}

/// Concurrent lookups whose store read found a stamp that reaches the held
/// lookup share one read of it.
#[tokio::test]
async fn concurrent_lookups_behind_the_store_make_one_store_read() {
    let bindings = holding();
    let (_, reads) = concurrent(
        &bindings,
        1,
        &BindingsRead::Seen,
        Ok::<_, Infallible>(found(1)),
    )
    .await;
    assert_eq!(reads, 1, "the first read");
    let unseen = behind(&key_change(1), 10, 0);
    let (answers, reads) = concurrent(&bindings, 16, &unseen, Ok::<_, Infallible>(found(2))).await;
    for answer in answers {
        assert_eq!(answer.expect("the read succeeds"), found(2));
    }
    assert_eq!(reads, 1, "one read past the stamp");
}

/// Two logins whose reads share one stripe are each answered their own
/// lookup, from one read each.
#[tokio::test]
async fn two_logins_on_one_stripe_are_each_answered_their_own_lookup() {
    let bindings = holding_copy(BindingCopy::striped(CAP, 1));
    let reads = AtomicUsize::new(0);
    let reads = &reads;
    let lookups = [1, 2, 1, 2].map(|n| {
        let read = async move {
            reads.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            Ok::<_, Infallible>(filled(found(n)))
        };
        let bindings = &bindings;
        async move { (n, bindings.lookup(key(n), SEEN, read).await) }
    });
    for (n, answer) in futures::future::join_all(lookups).await {
        assert_eq!(answer.expect("the read succeeds"), found(n), "login {n}");
    }
    assert_eq!(reads.load(Ordering::Relaxed), 2, "one read per login");
}

/// A miss waiting for another request's read of the same login keeps no
/// connection meanwhile, so that read takes the one connection of the pool
/// and both are answered (#7029).
#[tokio::test]
async fn a_miss_waiting_for_a_read_keeps_no_connection() {
    let db = testkit::db().await.expect("testkit database");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(db.url())
        .await
        .expect("a pool of one connection");
    let bindings = holding();
    let waiting = tokio::sync::Notify::new();
    let reader = crate::db::acquire::request_scope(async {
        let read = async {
            waiting.notified().await;
            let mut conn = crate::db::acquire::acquire(&pool).await?;
            sqlx::query("SELECT 1").execute(&mut *conn).await?;
            Ok::<_, crate::storage::error::StorageError>(filled(found(1)))
        };
        bindings.lookup(key(1), SEEN, read).await
    });
    let waiter = crate::db::acquire::request_scope(async {
        let kept = crate::db::acquire::acquire(&pool).await;
        drop(kept.expect("the waiter's own statement connects"));
        waiting.notify_one();
        let read = async { Ok::<_, crate::storage::error::StorageError>(filled(found(2))) };
        bindings.lookup(key(1), SEEN, read).await
    });
    let (read, behind) = tokio::join!(reader, waiter);
    assert_eq!(read.expect("the read takes the connection"), found(1));
    assert_eq!(behind.expect("the waiter is answered"), found(1));
}

/// The party the `n`th login's lookup rests on.
fn party_of(n: usize) -> Uuid {
    Uuid::from_u128(u128::try_from(n).expect("a small index"))
}

/// Looks up logins `logins` at the store read `store`, each read resting on
/// [`party_of`]; the logins that read the store.
async fn reading(bindings: &LiveBindings, logins: &[usize], store: &BindingsRead) -> Vec<usize> {
    let mut read = Vec::new();
    for &n in logins {
        let reads = AtomicUsize::new(0);
        let fill = async {
            reads.fetch_add(1, Ordering::Relaxed);
            Ok::<_, Infallible>(Filled {
                lookup: found(n),
                parties: vec![party_of(n)],
            })
        };
        let lookup = bindings
            .lookup(key(n), Some(store), fill)
            .await
            .expect("the read succeeds");
        assert_eq!(lookup, found(n), "login {n}");
        if reads.load(Ordering::Relaxed) > 0 {
            read.push(n);
        }
    }
    read
}

/// A read of the store's revisions that found `changes` unseen by the copy
/// as it stands, under a snapshot past every earlier one.
fn unseen(bindings: &LiveBindings, changes: &str) -> BindingsRead {
    let held = bindings.confirmed_at();
    let xmax = held.snapshot.as_deref().map_or(10, |held| held.xmin() + 10);
    behind(changes, xmax, held.generation)
}

/// A change set found unseen by the store's read drops the lookups it
/// reaches, by party, by key or by group issuer, and holds the others, so
/// they are taken with no read (#6403, #6875).
#[tokio::test]
async fn a_change_set_drops_only_the_lookups_it_reaches() {
    let bindings = holding();
    let logins = [1, 2, 3, 4, 5];
    let seen = BindingsRead::Seen;
    assert_eq!(reading(&bindings, &logins, &seen).await, logins.to_vec());
    let party = format!(r#"{{"p": "{}"}}"#, party_of(1));
    assert_eq!(
        reading(&bindings, &logins, &unseen(&bindings, &party)).await,
        vec![1],
        "by party"
    );
    assert_eq!(
        reading(&bindings, &logins, &unseen(&bindings, &key_change(3))).await,
        vec![3],
        "by key"
    );
    let groups = r#"{"g": "https://groups.example"}"#;
    assert_eq!(
        reading(&bindings, &logins, &unseen(&bindings, groups)).await,
        vec![2, 4],
        "by the group issuer of the logins read with memberships"
    );
    assert!(
        reading(&bindings, &logins, &unseen(&bindings, ""))
            .await
            .is_empty(),
        "an empty set drops none"
    );
    assert!(
        reading(&bindings, &logins, &seen).await.is_empty(),
        "and each moved the copy past what it found"
    );
}

/// A change set that names a change no row names, or does not parse, drops
/// every lookup (#6403, #6875).
#[tokio::test]
async fn a_change_set_unread_drops_every_lookup() {
    let bindings = holding();
    let logins = [1, 2, 3];
    let seen = BindingsRead::Seen;
    reading(&bindings, &logins, &seen).await;
    assert_eq!(
        reading(&bindings, &logins, &unseen(&bindings, r#""*""#)).await,
        logins.to_vec(),
        "a stamp of every row"
    );
    assert_eq!(
        reading(&bindings, &logins, &unseen(&bindings, r#"{"x": 1}"#)).await,
        logins.to_vec(),
        "an unread change"
    );
}

/// The names `bindings` holds of parties `parties`: each read through it,
/// counting the reads of the store.
async fn named(bindings: &LiveBindings, parties: &[usize]) -> Vec<usize> {
    let mut read = Vec::new();
    for &n in parties {
        let reads = AtomicUsize::new(0);
        let name = bindings
            .name(party_of(n), async {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok::<_, Infallible>(Some(format!("name {n}")))
            })
            .await
            .expect("the read succeeds");
        assert_eq!(name.as_deref(), Some(format!("name {n}").as_str()));
        if reads.load(Ordering::Relaxed) > 0 {
            read.push(n);
        }
    }
    read
}

/// A stamp of a party the store's read found unseen drops that party's name
/// with the lookups it reaches, and a change no row names drops every name,
/// so a rename committed on another replica holds on this one's next
/// request with no notification (#7003).
#[tokio::test]
async fn a_party_stamp_drops_its_name() {
    let bindings = holding();
    let parties = [1, 2];
    assert_eq!(named(&bindings, &parties).await, parties.to_vec());
    assert!(named(&bindings, &parties).await.is_empty(), "held");
    let party = format!(r#"{{"p": "{}"}}"#, party_of(1));
    reading(&bindings, &[1], &unseen(&bindings, &party)).await;
    assert_eq!(named(&bindings, &parties).await, vec![1], "by party");
    reading(&bindings, &[1], &unseen(&bindings, &key_change(1))).await;
    assert!(
        named(&bindings, &parties).await.is_empty(),
        "a key change drops no name"
    );
    reading(&bindings, &[1], &unseen(&bindings, r#""*""#)).await;
    assert_eq!(
        named(&bindings, &parties).await,
        parties.to_vec(),
        "a change no row names"
    );
}

/// An exact read that found no stamp unseen moves the copy to its snapshot
/// and drops nothing, and one that found a stamp drops what it reaches
/// (#6875).
#[tokio::test]
async fn an_exact_read_moves_the_copy_and_drops_only_what_it_found() {
    let bindings = holding();
    let logins = [1, 2];
    let seen = BindingsRead::Seen;
    assert_eq!(reading(&bindings, &logins, &seen).await, logins.to_vec());
    let held = bindings.confirmed_at();
    bindings
        .settle(&seen, Some(&snapshot(30)), held.generation)
        .await;
    let moved = bindings.confirmed_at();
    assert_eq!(moved.generation, held.generation + 1, "the copy moved");
    assert_eq!(moved.snapshot.as_deref(), Some(&*snapshot(30)));
    assert!(
        reading(&bindings, &logins, &seen).await.is_empty(),
        "nothing dropped"
    );
    bindings
        .settle(&seen, Some(&snapshot(40)), held.generation)
        .await;
    assert_eq!(
        bindings.confirmed_at().generation,
        moved.generation,
        "a read against an older move moves nothing"
    );
    let party = format!(r#"{{"p": "{}"}}"#, party_of(2));
    let found = behind(&party, 50, moved.generation);
    bindings
        .settle(&found, Some(&snapshot(50)), moved.generation)
        .await;
    assert_eq!(
        reading(&bindings, &logins, &seen).await,
        vec![2],
        "the stamp found"
    );
}

/// A read that settled the stamps exactly moves the copy before the lookup
/// is taken, and drops nothing (#6875).
#[tokio::test]
async fn a_settled_read_moves_the_copy_and_keeps_its_lookups() {
    let bindings = holding();
    let logins = [1, 2];
    assert_eq!(
        reading(&bindings, &logins, &BindingsRead::Seen).await,
        logins.to_vec()
    );
    let settled = BindingsRead::Settled {
        snapshot: snapshot(60),
        generation: bindings.confirmed_at().generation,
    };
    assert!(
        reading(&bindings, &logins, &settled).await.is_empty(),
        "nothing dropped"
    );
    assert_eq!(
        bindings.confirmed_at().snapshot.as_deref(),
        Some(&*snapshot(60)),
        "the copy moved"
    );
}

/// A lookup a ride took is reached by a change of its key, its group issuer
/// or a party it rests on, or by a change no row names, and by no other
/// (#6875).
#[test]
fn a_taken_lookup_is_reached_only_by_the_changes_it_rests_on() {
    let taken = super::Taken {
        key: key(2),
        kept: Arc::new(super::Kept {
            number: super::key_number(&key(2)),
            lookup: found(2),
            parties: Box::new([party_of(2)]),
        }),
    };
    let reaches = |changes: &str| taken.reached_by(&Change::read_all(&format!("[{changes}]")));
    assert!(
        reaches(&format!(r#"{{"p": "{}"}}"#, party_of(2))),
        "its party"
    );
    assert!(reaches(&key_change(2)), "its key");
    assert!(
        reaches(r#"{"g": "https://groups.example"}"#),
        "its group issuer"
    );
    assert!(reaches(r#""*""#), "a change no row names");
    assert!(
        !reaches(&format!(r#"{{"p": "{}"}}"#, party_of(3))),
        "another party"
    );
    assert!(!reaches(&key_change(3)), "another key");
    assert!(!reaches(""), "no change");
}
