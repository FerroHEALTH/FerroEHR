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
use crate::pmir_parts::{assert_refused, turns};
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::{patient_with_ehr, receive};
use crate::pmir_registry::decided;
use crate::pmir_signed_in::carries;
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

/// Ben's number came off his `PERSON` while his merge into Eva waits, and that `PERSON` is a
/// policy party since. The load states the number for Eva again, which is left out, and another
/// number of his for a third patient: both stay listed.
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
