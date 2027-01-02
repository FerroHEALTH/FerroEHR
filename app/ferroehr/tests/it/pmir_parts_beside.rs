// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parts of a refused message beside what else happens (#8872): a contested message
//! that is applied already, a server that stops between two parts, a later message about a
//! refused patient, merges and numbers that tie patients over the whole message, and a
//! commit a concurrent one stopped. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling
//! to its capabilities: the rules are our own design.

use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::patient_index::{NATIONAL, sorted};
use crate::pmir_apart::{merges, unknown};
use crate::pmir_no_holder::{applied, known};
use crate::pmir_one_number::{Shared, both};
use crate::pmir_operator::{list, retry};
use crate::pmir_overtaken::assert_conflict;
use crate::pmir_parts::{
    alone, assert_refused, assert_worked_in, holder, refused_pair, row, told, turns,
};
use crate::pmir_person::{consumer, reopened, states};
use crate::pmir_refusals::{apply, patient_with_ehr, receive, refused, trc};
use crate::pmir_registry::apply_next;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;

/// A number on a `PERSON` nobody announced keeps one patient of the load with an operator.
/// Everything else the load says is applied by then, so that patient alone is worked in
/// again, and the others stand as applied.
#[tokio::test]
async fn what_a_contested_message_applied_is_not_worked_in_again() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    patient_with_ehr(&svc, "N", &["NAT-NOBODYS"]).await;
    let others = alone(4);
    let [contested, pseudonym] = [unknown(), unknown()];
    let bind = [states(&contested, &["NAT-C"], &[&pseudonym])];
    receive(&svc, "bind", &bind).await;
    applied(&svc).await;
    let mut load = told(&others);
    let theirs = ["NAT-C", "NAT-NOBODYS"];
    load.insert(1, states(&contested, &theirs, &[&pseudonym]));
    receive(&svc, "load", &load).await;

    let turns = turns(&svc).await;

    assert_eq!(turns, [refused("load", Refusal::Contested)], "one turn");
    assert_refused(&svc, &[&[&contested]]).await;
    assert_worked_in(&db, &others).await;
    let rows: Vec<(String, String, Vec<String>)> = sqlx::query_as(
        "SELECT message_id, state, identities FROM party.pmir_message \
         WHERE message_id LIKE 'load%' ORDER BY part",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the rows read");
    let mut applied: Vec<String> = others.iter().map(|[pix, ..]| pix.clone()).collect();
    applied.sort();
    assert_eq!(
        rows,
        [
            ("load".to_owned(), "refused".to_owned(), vec![contested]),
            ("load:1".to_owned(), "applied".to_owned(), applied),
        ]
    );
}

/// The server that took the load apart stops after the first part, with the lease on the
/// next one: another server works in the rest, each part once.
#[tokio::test]
async fn another_server_goes_on_between_two_parts() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let others = alone(3);
    let ([a, b], pair) = refused_pair(&of);
    let mut load = told(&others);
    load.extend(pair);
    receive(&svc, "load", &load).await;
    assert_eq!(
        apply(&svc).await,
        Some(Applied::Applied("load".to_owned())),
        "the first part"
    );
    sqlx::query(
        "UPDATE party.pmir_message SET leased_by = $1, leased_until = now() - interval '1 second' \
         WHERE message_id = 'load:1'",
    )
    .bind(Uuid::now_v7())
    .execute(&db.pool())
    .await
    .expect("the server stopped with the lease");

    let turns = turns(&reopened(&db).await).await;

    assert_eq!(
        turns,
        [
            Applied::Applied("load:1".to_owned()),
            Applied::Applied("load:2".to_owned()),
            refused("load:3", Refusal::PseudonymHeld),
        ]
    );
    assert_worked_in(&db, &others).await;
    assert_refused(&svc, &[&[&a, &b]]).await;
}

/// A later message about one of a refused pair arrives while the parts wait. It is applied,
/// and a retry of the pair puts nothing back and says what to do for each of them.
#[tokio::test]
async fn a_later_message_about_one_of_the_refused_stands() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let others = alone(2);
    let ([a, b], pair) = refused_pair(&of);
    let mut load = told(&others);
    load.extend(pair);
    receive(&svc, "load", &load).await;
    assert!(
        matches!(apply(&svc).await, Some(Applied::Applied(_))),
        "the first part"
    );
    let later = [states(&b, &["NAT-LATER"], &[&unknown()])];
    receive(&svc, "later", &later).await;

    turns(&svc).await;
    assert_refused(&svc, &[&[&a, &b]]).await;
    let id = list(&svc).await.remove(0).message_id;
    let answer = retry(&svc, &id).await;
    turns(&svc).await;

    let next = format!("have the Registry announce {a} again");
    assert_conflict(answer, "applied", &next);
    assert_worked_in(&db, &others).await;
    let numbers: Vec<String> = sqlx::query_scalar(
        "SELECT value FROM party.binding_patient_identifier WHERE value = ANY ($1)",
    )
    .bind(vec!["NAT-SHARED", "NAT-LATER"])
    .fetch_all(&db.pool())
    .await
    .expect("the numbers read");
    assert_eq!(numbers, ["NAT-LATER"], "the later state stands");
}

/// A chain of two merges and the undoing of a third are each worked in whole, beside a
/// patient who is refused.
#[tokio::test]
async fn a_chain_and_an_undoing_are_applied_beside_a_refused_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let a = known(&svc, "A", "NAT-A").await;
    let b = known(&svc, "B", "NAT-B").await;
    let c = known(&svc, "C", "NAT-C").await;
    let undone = known(&svc, "D", "NAT-D").await;
    let survivor = known(&svc, "E", "NAT-E").await;
    let has = crate::pmir_apart::states;
    let bind = [
        has(&a.pix, &["NAT-A"]),
        has(&b.pix, &["NAT-B"]),
        has(&c.pix, &["NAT-C"]),
        has(&undone.pix, &["NAT-D"]),
        has(&survivor.pix, &["NAT-E"]),
    ];
    receive(&svc, "bind", &bind).await;
    applied(&svc).await;
    let merge = [
        merges(&undone.pix, &survivor.pix),
        has(&survivor.pix, &["NAT-D", "NAT-E"]),
    ];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-D").await,
        sorted(vec![undone.ehr, survivor.ehr]),
        "merged"
    );

    let stopped = unknown();
    let load = [
        merges(&a.pix, &b.pix),
        has(&undone.pix, &["NAT-D"]),
        states(&stopped, &["NAT-STOPPED"], &[&of.pseudonym]),
        merges(&b.pix, &c.pix),
        has(&survivor.pix, &["NAT-E"]),
        has(&c.pix, &["NAT-A", "NAT-B", "NAT-C"]),
    ];
    receive(&svc, "load", &load).await;
    let turns = turns(&svc).await;

    assert_eq!(
        turns,
        [
            Applied::Applied("load".to_owned()),
            Applied::Applied("load:1".to_owned()),
            refused("load:2", Refusal::PseudonymHeld),
        ],
        "the chain, the undoing and the refused one"
    );
    assert_refused(&svc, &[&[&stopped]]).await;
    let chain = sorted(vec![a.ehr, b.ehr, c.ehr]);
    for (number, records) in [
        ("NAT-A", chain.clone()),
        ("NAT-B", chain.clone()),
        ("NAT-C", chain),
        ("NAT-D", vec![undone.ehr]),
        ("NAT-E", vec![survivor.ehr]),
    ] {
        assert_eq!(trc(&svc, NATIONAL, number).await, records, "{number}");
    }
}

/// A number the load states for two patients, the first and the last it names, is settled
/// for both together, beside a patient who is refused.
#[tokio::test]
async fn a_number_of_two_patients_of_the_load_stays_with_who_has_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let two = Shared::new(&svc).await;
    receive(&svc, "first", &two.first(&["NAT-A", "NAT-N"])).await;
    applied(&svc).await;
    let others = alone(2);
    let stopped = unknown();
    let mut load = two.first(&["NAT-A", "NAT-N"]).to_vec();
    load.extend(told(&others));
    load.push(states(&stopped, &["NAT-STOPPED"], &[&of.pseudonym]));
    load.extend(two.second(&["NAT-B", "NAT-N"]));
    receive(&svc, "load", &load).await;

    turns(&svc).await;

    assert_refused(&svc, &[&[&stopped]]).await;
    assert_worked_in(&db, &others).await;
    for (number, record) in [
        ("NAT-A", two.first.2),
        ("NAT-B", two.second.2),
        ("NAT-N", two.first.2),
    ] {
        assert_eq!(trc(&svc, NATIONAL, number).await, [record], "{number}");
    }
    let waits = (Some(two.first.0.clone()), vec![two.second.0.clone()]);
    assert_eq!(both(&svc).await, [waits], "the second one waits for it");
}

/// A serialization failure and a deadlock: one that passes is tried again and applied, and
/// one that comes back each time refuses that patient alone (`PostgreSQL` 18 docs,
/// Appendix A).
#[tokio::test]
async fn a_commit_a_concurrent_one_stops_is_tried_again_or_refused_alone() {
    for class in ["40001", "40P01"] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let stops = format!(
            "CREATE FUNCTION party.stops() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS $$ \
             BEGIN \
               IF NEW.value = 'NAT-ALWAYS' OR nextval('party.stops_once') = 1 THEN \
                 RAISE EXCEPTION 'no' USING ERRCODE = '{class}'; \
               END IF; \
               RETURN NEW; \
             END $$"
        );
        for statement in [
            "CREATE SEQUENCE party.stops_once",
            stops.as_str(),
            "CREATE TRIGGER stops BEFORE INSERT ON party.binding_patient_identifier \
             FOR EACH ROW WHEN (NEW.value IN ('NAT-ONCE', 'NAT-ALWAYS')) \
             EXECUTE FUNCTION party.stops()",
        ] {
            sqlx::query(AssertSqlSafe(statement.to_owned()))
                .execute(&db.pool())
                .await
                .expect("the store stops a commit");
        }
        let once = [unknown(), "NAT-ONCE".to_owned(), unknown()];
        receive(&svc, "once", &told(std::slice::from_ref(&once))).await;
        let stopped = apply_next(&svc).await;
        assert!(stopped.is_err(), "{class}: {stopped:?}");
        let counted = ("received".to_owned(), None, 1, Some(class.to_owned()));
        assert_eq!(row(&db, "once").await, counted);
        applied(&svc).await;

        let others = alone(2);
        let always = unknown();
        let mut load = told(&others);
        load.insert(1, states(&always, &["NAT-ALWAYS"], &[&unknown()]));
        receive(&svc, "load", &load).await;
        // Five tries of the message and of the one patient, a turn per other one and spare.
        for _ in 0..20 {
            if matches!(apply_next(&svc).await, Ok(None)) {
                break;
            }
        }

        assert_refused(&svc, &[&[&always]]).await;
        assert_worked_in(&db, &[once]).await;
        assert_worked_in(&db, &others).await;
        let listed = list(&svc).await.remove(0);
        assert_eq!(
            (
                listed.reason.as_str(),
                listed.stopped,
                listed.sqlstate.as_deref()
            ),
            ("commit", 5, Some(class))
        );
    }
}
