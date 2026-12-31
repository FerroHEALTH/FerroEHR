// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message `FerroEHR` cannot apply whole, applied for every patient nothing ties to the
//! refused ones (#8865), and a commit a concurrent one stopped (#8866). PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: the rules are our
//! own design.

use ihe_iti::pmir::server::notification::Notice;
use sqlx::Connection as _;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_apart::{merges, unknown};
use crate::pmir_doubt::{ASKED, in_question};
use crate::pmir_no_holder::applied;
use crate::pmir_operator::{list, retry};
use crate::pmir_person::{Patient, consumer, declared, states, versions};
use crate::pmir_refusals::{apply, receive, refused, trc};
use crate::pmir_registry::apply_next;
use crate::policy_fixtures::create;
use ferroehr::db::acquire::acquire;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::types::PartyKind;

/// How many patients `FerroPIX` names in one message of a load at most.
const LOAD: usize = 50;

/// A patient of the load nothing ties to another: the id, the number, the pseudonym.
type Alone = [String; 3];

fn alone(count: usize) -> Vec<Alone> {
    (0..count)
        .map(|at| [unknown(), format!("NAT-{at}"), unknown()])
        .collect()
}

fn told(patients: &[Alone]) -> Vec<Notice> {
    let each = patients.iter();
    each.map(|[pix, number, pseudonym]| states(pix, &[number], &[pseudonym]))
        .collect()
}

/// A patient the feed made a `PERSON` for, whose pseudonym nobody else can have.
async fn holder(svc: &FerroEhrService) -> Patient {
    let one = Patient::registered(svc).await;
    let notice = states(&one.pix, &["NAT-HOLDER"], &[&one.pseudonym]);
    receive(svc, "holder", &[notice]).await;
    applied(svc).await;
    one
}

/// Every turn of the applier until nothing waits.
async fn turns(svc: &FerroEhrService) -> Vec<Applied> {
    let mut turns = Vec::new();
    while let Some(turn) = apply(svc).await {
        turns.push(turn);
    }
    turns
}

/// Asserts that the messages still refused name `parts`, each with its patients.
async fn assert_refused(svc: &FerroEhrService, parts: &[&[&str]]) {
    let listed: Vec<Vec<String>> = list(svc).await.into_iter().map(|m| m.identities).collect();
    let parts: Vec<Vec<String>> = parts
        .iter()
        .map(|part| {
            let mut part: Vec<String> = part.iter().map(|id| (*id).to_owned()).collect();
            part.sort();
            part
        })
        .collect();
    assert_eq!(listed, parts, "the refused patients and no other");
}

/// Asserts that each of `patients` has a `PERSON` with their own pseudonym.
async fn assert_worked_in(db: &testkit::TestDb, patients: &[Alone]) {
    let now = declared(db).await;
    for [_, number, pseudonym] in patients {
        assert!(now.contains(&vec![pseudonym.clone()]), "{number}: {now:?}");
    }
}

/// Two patients of one message, tied by a number, of whom the first is stated with the
/// pseudonym of `of`.
fn refused_pair(of: &Patient) -> ([String; 2], [Notice; 2]) {
    let [a, b] = [unknown(), unknown()];
    let notices = [
        states(&a, &["NAT-SHARED"], &[&of.pseudonym]),
        states(&b, &["NAT-SHARED"], &[&unknown()]),
    ];
    ([a, b], notices)
}

#[tokio::test]
async fn a_load_of_fifty_is_applied_for_all_but_the_refused_pair() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let others = alone(LOAD - 2);
    let ([a, b], pair) = refused_pair(&of);
    let mut load = told(&others);
    load.splice(20..20, pair);
    receive(&svc, "load", &load).await;

    let turns = turns(&svc).await;

    let kept: Vec<&Applied> = turns
        .iter()
        .filter(|turn| !matches!(turn, Applied::Applied(_)))
        .collect();
    assert!(
        matches!(
            kept.as_slice(),
            [Applied::Refused(_, Refusal::PseudonymHeld)]
        ),
        "{kept:?}"
    );
    assert_refused(&svc, &[&[&a, &b]]).await;
    assert_worked_in(&db, &others).await;
}

#[tokio::test]
async fn a_retry_works_in_the_refused_part_alone() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let others = alone(3);
    let ([a, b], pair) = refused_pair(&of);
    let mut load = told(&others);
    load.extend(pair);
    receive(&svc, "load", &load).await;
    turns(&svc).await;
    let written = versions(&db).await;

    let parked = list(&svc).await;
    let id = &parked.first().expect("the refused part").message_id;
    retry(&svc, id).await.expect("it is queued");
    assert_eq!(
        apply(&svc).await,
        Some(refused(id, Refusal::PseudonymHeld)),
        "tried by itself"
    );

    assert_eq!(versions(&db).await, written, "nobody else is written");
    assert_refused(&svc, &[&[&a, &b]]).await;
}

/// The merge, the question and the pseudonym each tie a refused patient to one who
/// could be applied alone.
#[tokio::test]
async fn patients_a_message_ties_are_refused_together() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let others = alone(1);
    let refused = |pix: &str, number: &str| states(pix, &[number], &[&of.pseudonym]);
    let [gone, survivor, asked, beside, first, second] = std::array::from_fn(|_| unknown());
    let doubtful = unknown();
    let open = ("open", ASKED);
    let mut load = vec![merges(&gone, &survivor), refused(&survivor, "NAT-SURVIVOR")];
    load.extend(told(&others));
    receive(&svc, "merge", &load).await;
    turns(&svc).await;
    assert_refused(&svc, &[&[&gone, &survivor]]).await;

    let question = [
        in_question(refused(&asked, "NAT-ASKED"), &doubtful, open),
        in_question(
            states(&beside, &["NAT-BESIDE"], &[&unknown()]),
            &doubtful,
            open,
        ),
        states(&others[0][0], &[&others[0][1]], &[&others[0][2]]),
    ];
    receive(&svc, "question", &question).await;
    turns(&svc).await;
    assert_refused(&svc, &[&[&gone, &survivor], &[&asked, &beside]]).await;

    let pseudonym = [
        states(&first, &["NAT-FIRST"], &[&doubtful, &of.pseudonym]),
        states(&second, &["NAT-SECOND"], &[&doubtful]),
        states(&others[0][0], &[&others[0][1]], &[&others[0][2]]),
    ];
    receive(&svc, "pseudonym", &pseudonym).await;
    turns(&svc).await;
    let listed = list(&svc).await;
    let last = listed.last().expect("a refused part");
    for pix in [&first, &second] {
        assert!(last.identities.contains(pix), "{:?}", last.identities);
    }
    assert!(
        !last.identities.contains(&others[0][0]),
        "the other is applied"
    );
    assert_worked_in(&db, &others).await;
}

/// What the refused part splits off a `PERSON` stays closed from the receipt on, and what
/// an applied part gives up is given up.
#[tokio::test]
async fn what_a_refused_part_splits_stays_closed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let known = Patient::registered(&svc).await;
    let both = states(&known.pix, &["NAT-KEPT", "NAT-LEFT"], &[&known.pseudonym]);
    receive(&svc, "known", &[both]).await;
    applied(&svc).await;
    assert_ne!(trc(&svc, NATIONAL, "NAT-LEFT").await, [], "it opens");

    let others = alone(2);
    let less = states(
        &known.pix,
        &["NAT-KEPT"],
        &[&known.pseudonym, &of.pseudonym],
    );
    let mut load = told(&others);
    load.push(less);
    receive(&svc, "load", &load).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-LEFT").await, [], "from receipt");
    turns(&svc).await;

    assert_refused(&svc, &[&[&known.pix]]).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-LEFT").await, [], "still closed");
    assert_worked_in(&db, &others).await;
}

/// A patient who can sign in follows the Registry as the others do, but for the sign-in (#8867).
#[tokio::test]
async fn a_patient_with_a_sign_in_stops_nobody_else_of_the_load() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pseudonym = unknown();
    let sign_in = identifier("https://login.example", "sub-1", "login");
    let own = identifier(CLINICAL, &pseudonym, "PI");
    let body = patient("Eva", &[sign_in], &[own]);
    create(&svc, PartyKind::Person, &body)
        .await
        .expect("the patient commits");
    let others = alone(LOAD - 1);
    let eva = unknown();
    let mut load = told(&others);
    load.insert(20, states(&eva, &["NAT-EVA"], &[&pseudonym]));
    receive(&svc, "load", &load).await;

    turns(&svc).await;

    assert_refused(&svc, &[]).await;
    assert_worked_in(&db, &others).await;
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT b.identifier_type || ' ' || b.value FROM party.binding_patient_identifier b \
         WHERE b.holder_id = (SELECT o.holder_id FROM party.binding_patient_identifier o \
           WHERE o.issuer = 'https://login.example') ORDER BY b.identifier_type COLLATE \"C\" DESC",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the identifiers read");
    assert_eq!(
        keys,
        ["login sub-1", "NI NAT-EVA"],
        "the sign-in as it was, and the number beside it"
    );
}

/// Runs what the migration does with the messages an earlier release refused.
async fn upgraded(db: &testkit::TestDb) {
    let migration = include_str!("../../migrations/party/0049_refused_pair_alone.sql");
    let head = "UPDATE pmir_message\n";
    let (_, rest) = migration.split_once(head).expect("the retry");
    let (rest, _) = rest.split_once(";\n").expect("its end");
    let pool = db.pool();
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    for statement in [
        "SET LOCAL search_path = party, ext, public".to_owned(),
        format!("{head}{rest}"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *tx)
            .await
            .expect("it runs");
    }
    tx.commit().await.expect("committed");
}

/// A later message moved one of its patients on, so that one stays refused.
#[tokio::test]
async fn a_load_an_earlier_release_refused_whole_is_worked_in_after_the_upgrade() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let others = alone(4);
    receive(&svc, "load", &told(&others)).await;
    sqlx::query(
        "UPDATE party.pmir_message SET state = 'refused', reason = 'pseudonym-held', \
         refused_at = now(), attempts = 1 WHERE message_id = 'load'",
    )
    .execute(&db.pool())
    .await
    .expect("refused as before");
    let [pix, _, pseudonym] = &others[1];
    let later = [states(pix, &["NAT-LATER"], &[pseudonym])];
    receive(&svc, "later", &later).await;
    applied(&svc).await;

    upgraded(&db).await;
    turns(&svc).await;

    assert_refused(&svc, &[&[pix]]).await;
    assert_worked_in(&db, &others).await;
    let numbers: Vec<String> = sqlx::query_scalar(
        "SELECT value FROM party.binding_patient_identifier WHERE value = ANY ($1) ORDER BY value",
    )
    .bind(vec!["NAT-1", "NAT-LATER"])
    .fetch_all(&db.pool())
    .await
    .expect("the numbers read");
    assert_eq!(numbers, ["NAT-LATER"], "the later state stands");
}

/// Applies one turn while another transaction writes `pseudonym` for the `PERSON` of
/// somebody else, which commits once the apply waits for it.
async fn stopped_turn(svc: &FerroEhrService, db: &testkit::TestDb, pseudonym: &str) {
    let pool = db.pool();
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut other = conn.begin().await.expect("a transaction");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *other)
        .await
        .expect("its backend");
    sqlx::query(
        "INSERT INTO party.binding_record_subject \
           (holder_id, ordinal, namespace, subject_id, lifecycle_state) \
         SELECT holder_id, 99, $1, $2, lifecycle_state FROM party.binding_record_subject LIMIT 1",
    )
    .bind(CLINICAL)
    .bind(pseudonym)
    .execute(&mut *other)
    .await
    .expect("the other commit writes it");
    let commit = async {
        loop {
            let waits: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1 = ANY (pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(&pool)
            .await
            .expect("who waits reads");
            if waits {
                break;
            }
            tokio::task::yield_now().await;
        }
        other.commit().await.expect("the other commits");
    };
    let (turn, ()) = tokio::join!(apply_next(svc), commit);
    println!("the stopped turn: {turn:?}");
    sqlx::query("DELETE FROM party.binding_record_subject WHERE ordinal = 99")
        .execute(&pool)
        .await
        .expect("the other gives it up");
}

/// The state, the reason, the stopped commits and the database's class of `id`.
async fn row(db: &testkit::TestDb, id: &str) -> (String, Option<String>, i32, Option<String>) {
    sqlx::query_as(
        "SELECT state, reason, stopped, sqlstate FROM party.pmir_message WHERE message_id = $1",
    )
    .bind(id)
    .fetch_one(&db.pool())
    .await
    .expect("the row reads")
}

#[tokio::test]
async fn a_commit_another_one_stopped_is_tried_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    holder(&svc).await;
    let one = alone(1);
    let id = Uuid::now_v7().to_string();
    receive(&svc, &id, &told(&one)).await;

    stopped_turn(&svc, &db, &one[0][2]).await;
    let class = Some("23505".to_owned());
    assert_eq!(row(&db, &id).await, ("received".to_owned(), None, 1, class));

    applied(&svc).await;
    assert_worked_in(&db, &one).await;
    assert_refused(&svc, &[]).await;
}

#[tokio::test]
async fn a_commit_that_is_stopped_each_time_is_refused_with_its_class() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    holder(&svc).await;
    let one = alone(1);
    let id = Uuid::now_v7().to_string();
    receive(&svc, &id, &told(&one)).await;

    for _ in 0..5 {
        stopped_turn(&svc, &db, &one[0][2]).await;
    }

    let (class, reason) = (Some("23505".to_owned()), Some("commit".to_owned()));
    assert_eq!(
        row(&db, &id).await,
        ("refused".to_owned(), reason, 5, class)
    );
    assert_refused(&svc, &[&[&one[0][0]]]).await;
}
