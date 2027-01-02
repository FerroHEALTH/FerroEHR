// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose what a message left out is (#8872): a part is marked applied only when nothing of its
//! patients was left out, whatever the Registry or the store says of them by then. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::patient_index::NATIONAL;
use crate::pmir_apart::{merges, unknown};
use crate::pmir_left_out::Waits;
use crate::pmir_no_holder::applied;
use crate::pmir_operator::{list, retry};
use crate::pmir_parts::{
    alone, assert_refused, assert_worked_in, holder, refused_pair, told, turns,
};
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::{patient_with_ehr, receive};
use crate::pmir_registry::{answers_for, apply_next, decided, reads_of, silent_about};
use crate::pmir_signed_in::carries;
use crate::pmir_waiting::waiting;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;

/// A patient the feed knows: the id, the number, the pseudonym.
struct Known {
    pix: String,
    number: &'static str,
    pseudonym: String,
}

impl Known {
    fn states(&self, more: &[&str]) -> Notice {
        let numbers: Vec<&str> = std::iter::once(self.number)
            .chain(more.iter().copied())
            .collect();
        states(&self.pix, &numbers, &[&self.pseudonym])
    }
}

/// Two patients nothing ties, each with a `PERSON` the feed made.
async fn two(svc: &FerroEhrService) -> [Known; 2] {
    let known = ["NAT-ONE", "NAT-OTHER"].map(|number| Known {
        pix: unknown(),
        number,
        pseudonym: unknown(),
    });
    let bind = [known[0].states(&[]), known[1].states(&[])];
    receive(svc, "bind", &bind).await;
    applied(svc).await;
    known
}

/// The `PERSON` of the patient `pix`.
async fn person_of(db: &testkit::TestDb, pix: &str) -> Uuid {
    sqlx::query_scalar("SELECT person_id FROM party.pmir_identity WHERE pix_id = $1")
        .bind(pix)
        .fetch_one(&db.pool())
        .await
        .expect("the patient has a PERSON")
}

/// Marks the `PERSON` of the patient `pix` as a policy party, or takes the mark off.
async fn policy_party(db: &testkit::TestDb, pix: &str, marked: bool) {
    sqlx::query(
        "UPDATE party.vo_head SET policy_party_at = CASE WHEN $2 THEN now() END WHERE vo_id = $1",
    )
    .bind(person_of(db, pix).await)
    .bind(marked)
    .execute(&db.pool())
    .await
    .expect("the mark is written");
}

/// Each merge that was applied, as who was merged into whom.
async fn merged(db: &testkit::TestDb) -> Vec<(String, String)> {
    sqlx::query_as("SELECT merged_pix, survivor_pix FROM party.pmir_merge ORDER BY merged_pix")
        .fetch_all(&db.pool())
        .await
        .expect("the merges read")
}

/// Applies `message` but for what it leaves out, and has the store refuse every write after
/// that of its state and its changes, as when the server stops there. Then the store takes
/// them again and the lease of the stopped server is over.
async fn stops_after_the_apply(db: &testkit::TestDb, svc: &FerroEhrService, message: &str) {
    for statement in [
        "CREATE FUNCTION party.stops() RETURNS trigger LANGUAGE plpgsql \
         AS $$ BEGIN RAISE EXCEPTION 'no'; END $$",
        "CREATE TRIGGER stops BEFORE UPDATE OF state, events ON party.pmir_message \
         FOR EACH ROW EXECUTE FUNCTION party.stops()",
    ] {
        sqlx::query(AssertSqlSafe(statement.to_owned()))
            .execute(&db.pool())
            .await
            .expect("the store stops what follows the apply");
    }
    let stopped = apply_next(svc).await;
    assert!(stopped.is_err(), "nothing follows the apply: {stopped:?}");
    sqlx::query("DROP TRIGGER stops ON party.pmir_message")
        .execute(&db.pool())
        .await
        .expect("the store takes it again");
    let left = sqlx::query(
        "UPDATE party.pmir_message SET leased_until = now() - interval '1 second' \
         WHERE message_id = $1 AND state = 'received' AND attempts = 0",
    )
    .bind(message)
    .execute(&db.pool())
    .await
    .expect("the lease runs out");
    assert_eq!(left.rows_affected(), 1, "the message is still to apply");
}

/// The load tells two patients apart whom the Registry merges by now, into a policy party. The
/// merge is left out, so the merged patient stays listed, and a retry merges them.
#[tokio::test]
async fn a_merge_the_registry_states_by_now_is_listed_when_it_is_left_out() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let [gone, survivor] = two(&svc).await;
    policy_party(&db, &survivor.pix, true).await;
    let load = [gone.states(&["NAT-NEW"]), survivor.states(&[])];
    receive(&svc, "load", &load).await;
    decided(&[merges(&gone.pix, &survivor.pix)]);

    turns(&svc).await;

    assert_refused(&svc, &[&[&gone.pix], &[&survivor.pix]]).await;
    assert!(merged(&db).await.is_empty(), "the merge is left out");
    policy_party(&db, &survivor.pix, false).await;
    retry(&svc, "load").await.expect("the retry is taken");
    turns(&svc).await;
    assert_refused(&svc, &[&[&survivor.pix]]).await;
    assert_eq!(merged(&db).await, [(gone.pix, survivor.pix)], "merged");
}

/// A number on a `PERSON` nobody announced, which the load tells of one patient and the
/// Registry states of another by now: the one who has it now stays listed.
#[tokio::test]
async fn a_number_that_went_to_another_patient_since_is_listed_for_them() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    patient_with_ehr(&svc, "N", &["NAT-NOBODYS"]).await;
    let [had, has] = two(&svc).await;
    let load = [had.states(&["NAT-NOBODYS"]), has.states(&["NAT-NEW"])];
    receive(&svc, "load", &load).await;
    decided(&[had.states(&[]), has.states(&["NAT-NEW", "NAT-NOBODYS"])]);

    turns(&svc).await;

    assert_refused(&svc, &[&[&has.pix]]).await;
    let listed = list(&svc).await.remove(0);
    assert_eq!(listed.reason, Refusal::Contested.code());
}

/// One patient, told with a new number and by now stated with one on a `PERSON` nobody
/// announced too. The first apply writes the new number, so what was told moves nothing any
/// more: a retry asks the Registry all the same, and leaves the other number out again.
#[tokio::test]
async fn a_retry_asks_the_registry_though_what_was_told_moves_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    patient_with_ehr(&svc, "N", &["NAT-NOBODYS"]).await;
    let [one, _] = two(&svc).await;
    receive(&svc, "one", &[one.states(&["NAT-NEW"])]).await;
    decided(&[one.states(&["NAT-NEW", "NAT-NOBODYS"])]);
    turns(&svc).await;
    assert_refused(&svc, &[&[&one.pix]]).await;
    let person = person_of(&db, &one.pix).await;
    assert_eq!(carries(&db, person).await, ["NI NAT-NEW", "NI NAT-ONE"]);

    retry(&svc, "one").await.expect("the retry is taken");
    turns(&svc).await;

    assert_refused(&svc, &[&[&one.pix]]).await;
    assert_eq!(list(&svc).await.remove(0).reason, Refusal::Contested.code());
}

/// One patient, told with a new number and by now stated with one on a `PERSON` nobody
/// announced too. The server writes the new number and stops before it refuses the message:
/// the next one asks the Registry again, though what was told moves nothing any more.
#[tokio::test]
async fn a_stop_before_the_refusal_loses_nothing_that_was_left_out() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    patient_with_ehr(&svc, "N", &["NAT-NOBODYS"]).await;
    let [one, _] = two(&svc).await;
    receive(&svc, "one", &[one.states(&["NAT-NEW"])]).await;
    decided(&[one.states(&["NAT-NEW", "NAT-NOBODYS"])]);
    stops_after_the_apply(&db, &svc, "one").await;
    let person = person_of(&db, &one.pix).await;
    assert_eq!(carries(&db, person).await, ["NI NAT-NEW", "NI NAT-ONE"]);

    turns(&svc).await;

    assert_refused(&svc, &[&[&one.pix]]).await;
    assert_eq!(list(&svc).await.remove(0).reason, Refusal::Contested.code());
}

/// The same of a load of two patients, whose server stops before it takes the load apart: the
/// patient something was left out of stays listed, and the other is applied.
#[tokio::test]
async fn a_stop_before_the_parting_loses_nothing_that_was_left_out() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    patient_with_ehr(&svc, "N", &["NAT-NOBODYS"]).await;
    let [one, other] = two(&svc).await;
    let load = [one.states(&["NAT-NEW"]), other.states(&["NAT-BESIDE"])];
    receive(&svc, "load", &load).await;
    decided(&[
        one.states(&["NAT-NEW", "NAT-NOBODYS"]),
        other.states(&["NAT-BESIDE"]),
    ]);
    stops_after_the_apply(&db, &svc, "load").await;

    turns(&svc).await;

    assert_refused(&svc, &[&[&one.pix]]).await;
    assert_eq!(
        carries(&db, person_of(&db, &other.pix).await).await,
        ["NI NAT-BESIDE", "NI NAT-OTHER"]
    );
}

/// The Registry fails on one patient of a load that is taken apart, whose news moves nothing
/// here: that part waits for an operator, and the others are applied.
#[tokio::test]
async fn a_part_the_registry_fails_on_stays_open_and_stops_no_other() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let of = holder(&svc).await;
    let others = alone(3);
    let ([a, b], pair) = refused_pair(&of);
    let mut load = pair.to_vec();
    load.extend(told(&others));
    receive(&svc, "load", &load).await;
    silent_about(&others[0][0]);

    turns(&svc).await;

    assert_refused(&svc, &[&[&a, &b], &[&others[0][0]]]).await;
    assert_worked_in(&db, &others[1..]).await;
    let silent = list(&svc).await.remove(1);
    assert_eq!(silent.reason, Refusal::Unanswered.code());
    answers_for(&others[0][0]);
    retry(&svc, &silent.message_id)
        .await
        .expect("the retry is taken");
    turns(&svc).await;
    assert_refused(&svc, &[&[&a, &b]]).await;
    assert_worked_in(&db, &others).await;
}

/// A message nobody refused asks the Registry about the patient it moves something of, once,
/// and not about the one it moves nothing of.
#[tokio::test]
async fn an_ordinary_message_asks_about_what_it_moves_alone() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let [moved, still] = two(&svc).await;
    reads_of(&moved.pix);
    reads_of(&still.pix);
    let load = [moved.states(&["NAT-NEW"]), still.states(&[])];
    receive(&svc, "load", &load).await;

    turns(&svc).await;

    assert_eq!((reads_of(&moved.pix), reads_of(&still.pix)), (1, 0));
}

/// Ben's number came off his `PERSON` while his merge into Eva waits, and that `PERSON` is a
/// policy party since, which no merge of the feed takes along. The load states the number for
/// Eva again and another number of his for a third patient. Both are left out and both stay
/// listed: the merge waits on, so the number kept back for Ben is not hers (#8970).
#[tokio::test]
async fn a_number_kept_for_a_policy_party_is_listed_for_who_is_stated_with_it() {
    let held = Waits::withdrawn().await;
    let (db, svc, pair) = (&held.db, &held.svc, &held.pair);
    let [third, _] = two(svc).await;
    sqlx::query(
        "INSERT INTO party.binding_patient_identifier (holder_id, ordinal, issuer, \
           identifier_type, value, lifecycle_state) VALUES ($1, 9, $2, 'NI', 'NAT-HIS', '532')",
    )
    .bind(pair.ben_person)
    .bind(NATIONAL)
    .execute(&db.pool())
    .await
    .expect("his PERSON carries another number");
    policy_party(db, &pair.ben.pix, true).await;
    let load = [
        states(&pair.eva.pix, &["NAT-EVA", "NAT-BEN"], &[]),
        third.states(&["NAT-HIS"]),
    ];
    receive(svc, "load", &load).await;

    turns(svc).await;

    assert_refused(svc, &[&[&pair.eva.pix], &[&third.pix]]).await;
    assert_eq!(carries(db, pair.eva_person).await, ["NI NAT-EVA"]);
    assert_eq!(waiting(db).await, 1, "the merge waits");
}

/// The load states two numbers of a `PERSON` nobody announced, each for a patient of its own.
/// The `PERSON` loses the first one once the load is applied but for both, before it is parted:
/// the first patient is worked in again and has the number.
#[tokio::test]
async fn a_number_taken_off_a_person_before_the_parting_is_worked_in_for_its_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    patient_with_ehr(&svc, "N", &["NAT-NOBODYS", "NAT-BESIDE"]).await;
    let [first, other] = two(&svc).await;
    for statement in [
        "CREATE FUNCTION party.edits() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS $$ \
         BEGIN \
           DELETE FROM party.binding_patient_identifier WHERE value = 'NAT-NOBODYS'; \
           RETURN NEW; \
         END $$",
        "CREATE CONSTRAINT TRIGGER edits AFTER UPDATE OF left_out ON party.pmir_message \
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.message_id = 'load') \
         EXECUTE FUNCTION party.edits()",
    ] {
        sqlx::query(AssertSqlSafe(statement.to_owned()))
            .execute(&db.pool())
            .await
            .expect("the PERSON is edited as the apply commits");
    }
    let load = [
        first.states(&["NAT-NOBODYS"]),
        other.states(&["NAT-BESIDE"]),
    ];
    receive(&svc, "load", &load).await;

    turns(&svc).await;

    assert_refused(&svc, &[&[&other.pix]]).await;
    assert_eq!(
        carries(&db, person_of(&db, &first.pix).await).await,
        ["NI NAT-NOBODYS", "NI NAT-ONE"]
    );
}
