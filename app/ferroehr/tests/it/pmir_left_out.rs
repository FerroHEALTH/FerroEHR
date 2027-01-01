// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number the Registry withdraws from a patient whose merge waits finds no record, and
//! one the merge only leaves out does (#8878). PMIR 1.6.0 §2:3.93.4.1.2.4 and its Merged
//! Patient Profile say nothing of the numbers of either patient; what a Consumer makes of
//! a survivor stated without them is our own design.

use std::cell::Cell;
use std::sync::{Arc, Mutex, PoisonError};

use ferroehr::db::acquire::acquire;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::approval::Waiting;
use ferroehr::service::demographic::identity_feed::ask::Round;
use ferroehr::service::demographic::patient_numbers::PatientNumbersHealth;
use ferroehr::service::ehr_index::IndexError;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::telemetry::metrics::PMIR_NUMBERS_TO_ASK;
use ferroehr::versioning::committer::with_committer;
use ferrohealth_config::units::Duration;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::HealthIndicator;
use ihe_iti::pmir::server::notification::Notice;
use serde_json::json;
use sqlx::{Connection, PgPool};
use wiremock::matchers::{method, path};
use wiremock::{Mock, Request, ResponseTemplate};

use crate::access_path_metrics::{recorder, sample};
use crate::fixtures::record_notices;
use crate::patient_index::NATIONAL;
use crate::pmir_apart::{merges, opens};
use crate::pmir_approval::merged_on;
use crate::pmir_ask::asked;
use crate::pmir_operator::operator;
use crate::pmir_person::{Patient, consumer, reopened, states};
use crate::pmir_read_back::{check, read_all};
use crate::pmir_refusals::{apply, receive};
use crate::pmir_registry::{decided, found, read, registry, searched, searches};
use crate::pmir_signed_in::{carries, person, worked_in};
use crate::pmir_subscription::{created, subscription_within};
use crate::pmir_waiting::{Held, Pair, waiting};

/// A store in which the merge of Ben, who has a sign-in, into Eva waits.
struct Waits {
    db: testkit::TestDb,
    svc: FerroEhrService,
    pair: Pair,
}

impl Waits {
    async fn new() -> Self {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db).await;
        let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
        worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
        pair.assert_apart(&db, &svc).await;
        Self { db, svc, pair }
    }

    /// Eva as the Registry states her with `nationals`, and both pseudonyms.
    fn eva(&self, nationals: &[&str]) -> Notice {
        let [_, eva] = self.pair.merge(nationals);
        eva
    }

    /// What `number` finds; `None` while nobody can say whose it is.
    async fn finds(&self, number: &str) -> Option<Vec<EhrId>> {
        self.svc.grants().refresh().await.expect("the copy reads");
        match self
            .svc
            .patient_ehrs(&SubjectRef::person(number, NATIONAL))
            .await
        {
            Ok(found) => Some(found),
            Err(IndexError::NumberUnsure) => None,
            Err(error) => panic!("the look-up fails: {error}"),
        }
    }

    /// Asks the Registry once about the numbers that are due and works in what it said; how
    /// many it was asked about.
    async fn asks(&self) -> usize {
        let registry = registry().await;
        let asked = Box::pin(self.svc.pmir_ask_left_out_next(&registry.subscription))
            .await
            .expect("the store answers");
        while apply(&self.svc).await.is_some() {}
        asked.asked
    }

    /// The Registry stating Eva with `nationals`, and Ben's own Patient, merged into her,
    /// with his number still.
    fn ben_has_his(&self, nationals: &[&str]) -> [Notice; 2] {
        let [mut ben, eva] = self.pair.merge(nationals);
        let [_, before] = self.pair.apart();
        let (Notice::Merged(merged), Notice::Created(alone) | Notice::Updated(alone)) =
            (&mut ben, before)
        else {
            panic!("a merge, and a patient alone");
        };
        merged.identifier.clone_from(&alone.identifier);
        [ben, eva]
    }

    /// The Registry withdrew Ben's number, and it came off his `PERSON`.
    async fn withdrawn() -> Self {
        let held = Self::new().await;
        receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
        while apply(&held.svc).await.is_some() {}
        held.asks().await;
        held.assert_withdrawn().await;
        held
    }

    /// Holds that Ben's number finds his record alone, as before, and the merge waits.
    async fn assert_back(&self) {
        assert_eq!(
            self.finds("NAT-BEN").await,
            Some(vec![self.pair.ben.ehr]),
            "his record alone"
        );
        assert_eq!(
            carries(&self.db, self.pair.ben_person).await,
            ["NI NAT-BEN", "login NAT-BEN"],
            "it is on his PERSON"
        );
        assert_eq!(
            carries(&self.db, self.pair.eva_person).await,
            ["NI NAT-EVA"],
            "and not on Eva's"
        );
        assert_eq!(waiting(&self.db).await, 1, "the merge waits");
    }

    /// How many left out numbers the store keeps.
    async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM party.pmir_left_out_number")
            .fetch_one(&self.db.pool())
            .await
            .expect("the rows count")
    }

    /// Reads every tied patient back from the Registry as it stands.
    async fn reads_back(&self) {
        sqlx::query(
            "INSERT INTO party.pmir_feed (reading_since) VALUES (now()) \
             ON CONFLICT (singleton) DO UPDATE SET reading_since = now(), read_through = NULL",
        )
        .execute(&self.db.pool())
        .await
        .expect("the reading begins");
        read_all(&self.svc, &registry().await.subscription).await;
        while apply(&self.svc).await.is_some() {}
    }

    /// The time at which each number is asked about again.
    async fn later(&self) {
        sqlx::query("UPDATE party.pmir_left_out_number SET ask_at = now()")
            .execute(&self.db.pool())
            .await
            .expect("the time passes");
    }

    async fn listed(&self) -> Vec<Waiting> {
        with_committer(Some(operator()), self.svc.pmir_refused())
            .await
            .expect("the list reads")
            .waiting
    }

    /// Holds that the number is off Ben's `PERSON`, and that his record, his sign-in, the
    /// wait and its notice are as they were.
    async fn assert_withdrawn(&self) {
        assert_eq!(self.finds("NAT-BEN").await, Some(vec![]), "by the number");
        assert_eq!(
            carries(&self.db, self.pair.ben_person).await,
            ["login NAT-BEN"],
            "the sign-in stays"
        );
        let own = SubjectRef::person(&self.pair.ben.pseudonym, crate::ehr_index_ihe::CLINICAL);
        assert_eq!(
            self.svc
                .subject_ehrs(&own)
                .await
                .expect("the index answers"),
            [self.pair.ben.ehr],
            "his record is his"
        );
        assert_eq!(waiting(&self.db).await, 1, "the merge waits");
        let told = record_notices(&self.svc, self.pair.ben.ehr).await;
        assert!(told.in_doubt_since.is_some(), "the notice stays");
        assert_eq!(
            opens(&self.svc, "NAT-EVA").await,
            [self.pair.eva.ehr],
            "by Eva's"
        );
    }
}

#[tokio::test]
async fn a_number_withdrawn_while_the_merge_waits_finds_no_record() {
    let held = Waits::new().await;
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    assert_eq!(held.finds("NAT-BEN").await, None, "closed from receipt");
    while apply(&held.svc).await.is_some() {}
    assert_eq!(held.finds("NAT-BEN").await, None, "until the answer");

    assert_eq!(held.asks().await, 1);

    held.assert_withdrawn().await;
    assert_eq!(held.asks().await, 0, "asked once");
}

#[tokio::test]
async fn a_number_the_registry_gives_to_a_third_patient_leaves_the_one_who_waits() {
    let held = Waits::new().await;
    let third = states(&uuid::Uuid::now_v7().to_string(), &["NAT-BEN"], &[]);
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    decided(&[third]);

    assert_eq!(held.asks().await, 1);

    held.assert_withdrawn().await;
}

/// The Registry states Eva without Ben's number at the merge and gives it to him still.
#[tokio::test]
async fn a_number_the_merge_leaves_out_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    let held = Waits { db, svc, pair };
    worked_in(&held.svc, "merge", &held.ben_has_his(&["NAT-EVA"])).await;
    assert_eq!(held.finds("NAT-BEN").await, None, "until the answer");

    assert_eq!(held.asks().await, 1);

    held.pair.assert_apart(&held.db, &held.svc).await;
    assert_eq!(held.asks().await, 0, "asked once");
    assert_eq!(waiting(&held.db).await, 1);
}

#[tokio::test]
async fn without_an_answer_the_number_stays_closed_and_the_list_says_since_when() {
    let held = Waits::new().await;
    assert_eq!(held.listed().await[0].number_unsure_since, None);
    let cara = Patient::registered(&held.svc).await;
    person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    searched(Some(ResponseTemplate::new(503)));

    assert_eq!(held.asks().await, 1);

    assert_eq!(held.finds("NAT-BEN").await, None, "nobody can say");
    assert!(
        held.listed().await[0].number_unsure_since.is_some(),
        "the list says since when"
    );
    searches();
    assert_eq!(held.asks().await, 0, "not due yet");
    assert_eq!(searches(), 0);
    let other = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    assert_eq!(
        worked_in(&held.svc, "other", &[other]).await,
        Vec::<String>::new(),
        "the feed goes on"
    );

    searched(None);
    held.later().await;
    assert_eq!(held.asks().await, 1);
    held.assert_withdrawn().await;
    assert_eq!(held.listed().await[0].number_unsure_since, None);
}

/// The gauge counts the patient until the Registry says whose the left out number is.
#[tokio::test]
async fn the_gauge_counts_a_left_out_number_until_the_answer() {
    let telemetry = recorder();
    let held = Waits::new().await;
    let counted = async || {
        let count = held.svc.pmir_to_ask_count().await;
        count.expect("the store answers");
        let rendered = telemetry.render_prometheus().expect("the metrics render");
        sample(&rendered, PMIR_NUMBERS_TO_ASK)
    };
    asked(&held.svc, &mut Round::default()).await;
    assert_eq!(counted().await, 0, "everybody was asked about");
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    searched(Some(ResponseTemplate::new(503)));

    assert_eq!(held.asks().await, 1);
    assert_eq!(counted().await, 1, "without an answer");

    searched(None);
    held.later().await;
    assert_eq!(held.asks().await, 1);
    assert_eq!(counted().await, 0, "with one");
}

/// The feed was stopped when the Registry withdrew the number.
#[tokio::test]
async fn reading_back_finds_a_withdrawn_number_once() {
    let held = Waits::new().await;
    decided(&[held.eva(&["NAT-EVA"])]);
    for asked in [1, 0] {
        held.reads_back().await;

        assert_eq!(held.asks().await, asked);

        held.assert_withdrawn().await;
    }
}

/// What the administrator read before the number went is not what they approve.
#[tokio::test]
async fn an_approval_of_the_list_as_it_was_moves_nothing() {
    let held = Waits::new().await;
    let [before] = held.listed().await.try_into().expect("one thing waits");
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    held.asks().await;

    let decided = with_committer(
        Some(operator()),
        held.svc.pmir_approve(before.id, &before.digest),
    )
    .await
    .expect("the list is read again");

    assert!(
        matches!(
            decided,
            ferroehr::service::demographic::identity_feed::approval::Decided::Changed(_)
        ),
        "it is shown again"
    );
    held.assert_withdrawn().await;
}

/// The Registry left the number out by mistake and states Eva with it the next day.
#[tokio::test]
async fn a_withdrawn_number_stated_again_for_the_survivor_finds_the_one_who_waits() {
    let held = Waits::withdrawn().await;

    let listed = worked_in(&held.svc, "again", &[held.eva(&["NAT-EVA", "NAT-BEN"])]).await;

    held.assert_back().await;
    assert_eq!(listed, Vec::<String>::new(), "nothing is refused");
    assert_eq!(held.rows().await, 0);
}

#[tokio::test]
async fn a_withdrawn_number_both_are_stated_with_again_finds_the_one_who_waits() {
    let held = Waits::withdrawn().await;
    let both = held.ben_has_his(&["NAT-EVA", "NAT-BEN"]);

    worked_in(&held.svc, "again", &both).await;

    held.assert_back().await;
}

/// His own Patient states the number again, and Eva's does not.
#[tokio::test]
async fn a_withdrawn_number_stated_again_for_the_one_who_waits_finds_him() {
    let held = Waits::withdrawn().await;

    worked_in(&held.svc, "again", &held.ben_has_his(&["NAT-EVA"])).await;
    assert_eq!(held.asks().await, 1, "Eva is stated without it");

    held.assert_back().await;
}

/// The feed was stopped when the Registry stated the number again, for Eva or for Ben.
#[tokio::test]
async fn reading_back_gives_a_withdrawn_number_back_to_the_one_who_waits() {
    for nationals in [["NAT-EVA", "NAT-BEN"].as_slice(), &["NAT-EVA"]] {
        let held = Waits::withdrawn().await;
        let [ben, eva] = held.ben_has_his(nationals);
        if nationals.len() == 2 {
            decided(&[eva]);
        } else {
            decided(&[ben, eva]);
        }

        held.reads_back().await;
        held.asks().await;

        held.assert_back().await;
    }
}

/// Eva is merged on into Cara, or Ben into Cara instead: he waits for her then.
#[tokio::test]
async fn a_withdrawn_number_stated_for_another_survivor_finds_the_one_who_waits() {
    for on in [true, false] {
        let held = Waits::withdrawn().await;
        let cara = Patient::registered(&held.svc).await;
        person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
        let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
        worked_in(&held.svc, "cara", &[known]).await;
        let [eva, _] = held.pair.apart();
        let merge = if on {
            merged_on(&held.pair, &cara).to_vec()
        } else {
            let both = [cara.pseudonym.as_str(), &held.pair.ben.pseudonym];
            vec![
                merges(&held.pair.ben.pix, &cara.pix),
                states(&cara.pix, &["NAT-CARA", "NAT-BEN"], &both),
                eva,
            ]
        };

        worked_in(&held.svc, "another", &merge).await;

        assert_eq!(waiting(&held.db).await, 1, "merged on: {on}");
        assert_eq!(
            held.finds("NAT-BEN").await,
            Some(vec![held.pair.ben.ehr]),
            "merged on: {on}"
        );
    }
}

/// Eva is merged on into Cara, and his own Patient states the number again.
#[tokio::test]
async fn a_withdrawn_number_stated_again_for_him_finds_him_when_the_survivor_is_merged_on() {
    let held = Waits::withdrawn().await;
    let cara = Patient::registered(&held.svc).await;
    person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&held.svc, "cara", &[known]).await;
    let on = [
        merges(&held.pair.eva.pix, &cara.pix),
        states(
            &cara.pix,
            &["NAT-CARA", "NAT-EVA"],
            &[
                &cara.pseudonym,
                &held.pair.eva.pseudonym,
                &held.pair.ben.pseudonym,
            ],
        ),
    ];
    worked_in(&held.svc, "on", &on).await;
    let [ben, _] = held.ben_has_his(&["NAT-EVA"]);

    worked_in(&held.svc, "again", &[ben]).await;

    assert_eq!(
        held.finds("NAT-BEN").await,
        Some(vec![held.pair.ben.ehr]),
        "his record alone"
    );
    assert_eq!(waiting(&held.db).await, 1, "the merge waits");
}

/// The number was given to a third patient meanwhile, who has it.
#[tokio::test]
async fn a_withdrawn_number_a_third_patient_has_stays_theirs() {
    let held = Waits::withdrawn().await;
    let cara = Patient::registered(&held.svc).await;
    person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let third = states(&cara.pix, &["NAT-CARA", "NAT-BEN"], &[&cara.pseudonym]);

    worked_in(&held.svc, "third", &[third]).await;

    assert_eq!(held.finds("NAT-BEN").await, Some(vec![cara.ehr]));
    assert_eq!(
        carries(&held.db, held.pair.ben_person).await,
        ["login NAT-BEN"]
    );
}

/// Only a third patient is stated with the number, and the check finds the survivor without it.
#[tokio::test]
async fn a_number_taken_by_a_third_patient_and_corrected_finds_the_one_who_waits() {
    let held = Waits::new().await;
    let cara = Patient::registered(&held.svc).await;
    person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = || states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&held.svc, "cara", &[known()]).await;
    decided(&held.pair.merge(&["NAT-EVA"]));
    let third = states(&cara.pix, &["NAT-CARA", "NAT-BEN"], &[&cara.pseudonym]);
    worked_in(&held.svc, "third", &[third]).await;
    assert_eq!(held.finds("NAT-BEN").await, Some(vec![cara.ehr]), "hers");

    let corrected = [known(), held.eva(&["NAT-EVA", "NAT-BEN"])];
    worked_in(&held.svc, "corrected", &corrected).await;

    held.assert_back().await;
}

/// The Registry still gives Ben his number when it is asked, and a message that came before
/// takes it off him before the answer is stored.
#[tokio::test]
async fn a_number_that_came_off_while_the_registry_was_asked_is_still_kept_for_him() {
    let held = Waits::new().await;
    worked_in(&held.svc, "left-out", &[held.eva(&["NAT-EVA"])]).await;
    let cara = Patient::registered(&held.svc).await;
    person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let third = states(&cara.pix, &["NAT-CARA", "NAT-BEN"], &[&cara.pseudonym]);
    receive(&held.svc, "third", &[third]).await;
    decided(&held.ben_has_his(&["NAT-EVA"]));
    let registry = registry().await;
    let (asks, mut asked_now) = tokio::sync::mpsc::unbounded_channel();
    let (lets_go, waits) = std::sync::mpsc::channel::<()>();
    let waits = Mutex::new(waits);
    // Eva is read last, after the search and after Ben, who still has his number. Each read of her
    // waits until `lets_go` is gone.
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{}", held.pair.eva.pix)))
        .respond_with(move |request: &Request| {
            let _told = asks.send(());
            let _let_go = waits.lock().unwrap_or_else(PoisonError::into_inner).recv();
            read(request)
        })
        .with_priority(1)
        .mount(&registry.server)
        .await;
    let patient = subscription_within(&registry.server, Duration::from_mins(10));
    let asking = Box::pin(held.svc.pmir_ask_left_out_next(&patient));
    let applying = async {
        asked_now.recv().await.expect("the Registry is asked");
        decided(&held.pair.merge(&["NAT-EVA"]));
        while apply(&held.svc).await.is_some() {}
        assert_eq!(
            carries(&held.db, held.pair.ben_person).await,
            ["login NAT-BEN"],
            "it came off"
        );
        drop(lets_go);
    };

    let (round, ()) = tokio::join!(asking, applying);

    assert_eq!(round.expect("the store answers").asked, 1);
    assert_eq!(held.rows().await, 1, "it is kept for him");
    let without = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    let corrected = [without, held.eva(&["NAT-EVA", "NAT-BEN"])];
    worked_in(&held.svc, "corrected", &corrected).await;
    held.assert_back().await;
}

/// Waits until another transaction waits for a lock the backend `pid` holds, or `over`.
async fn blocked(pool: &PgPool, pid: i32, over: &Cell<bool>) {
    while !over.get() {
        let waits: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
               WHERE $1 = ANY (pg_blocking_pids(pid)))",
        )
        .bind(pid)
        .fetch_one(pool)
        .await
        .expect("who waits reads");
        if waits {
            break;
        }
        tokio::task::yield_now().await;
    }
}

/// The Registry undoes the merge while nobody knows whose the number is, and makes it again.
#[tokio::test]
async fn a_left_out_number_goes_with_an_undone_merge_and_is_asked_about_anew() {
    let telemetry = recorder();
    let held = Waits::new().await;
    asked(&held.svc, &mut Round::default()).await;
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    assert_eq!(held.rows().await, 1, "before");

    worked_in(&held.svc, "undone", &held.pair.apart()).await;

    assert_eq!(waiting(&held.db).await, 0);
    assert_eq!(held.rows().await, 0, "nothing is kept");
    asked(&held.svc, &mut Round::default()).await;
    held.svc
        .pmir_to_ask_count()
        .await
        .expect("the store answers");
    let rendered = telemetry.render_prometheus().expect("the metrics render");
    assert_eq!(sample(&rendered, PMIR_NUMBERS_TO_ASK), 0);

    worked_in(&held.svc, "merged-again", &held.ben_has_his(&["NAT-EVA"])).await;
    assert_eq!(held.finds("NAT-BEN").await, None, "until the answer");
    assert_eq!(held.asks().await, 1);
    held.pair.assert_apart(&held.db, &held.svc).await;
}

#[tokio::test]
async fn a_left_out_number_goes_with_the_approval() {
    let held = Waits::new().await;
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    let [one] = held.listed().await.try_into().expect("one thing waits");

    with_committer(Some(operator()), held.svc.pmir_approve(one.id, &one.digest))
        .await
        .expect("approved");
    while apply(&held.svc).await.is_some() {}

    assert_eq!(waiting(&held.db).await, 0);
    assert_eq!(held.rows().await, 0);
}

/// An erasure has taken the merge off the list and commits while the message comes in.
#[tokio::test]
async fn a_number_left_out_beside_an_erasure_is_not_kept() {
    let held = Waits::new().await;
    let pool = held.db.pool();
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut erasure = conn.begin().await.expect("a transaction");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *erasure)
        .await
        .expect("its backend");
    sqlx::query("DELETE FROM party.pmir_waiting")
        .execute(&mut *erasure)
        .await
        .expect("nothing waits");
    let over = Cell::new(false);
    let commit = async {
        blocked(&pool, pid, &over).await;
        erasure.commit().await.expect("the erasure commits");
    };
    let receipt = async {
        receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
        over.set(true);
    };

    tokio::join!(receipt, commit);

    assert_eq!(held.rows().await, 0);
}

/// The search of the Registry names nobody, while one of the two Patients states the number,
/// or while it does not know the domain: the number stays, closed.
#[tokio::test]
async fn nobody_is_no_answer_while_a_patient_states_the_number_or_the_domain_is_unknown() {
    let nobody = || found(b"identifier=urn%3Aoid%3A2.999%7Cnobody");
    let unknown = || {
        ResponseTemplate::new(404)
            .insert_header("content-type", "application/fhir+json")
            .set_body_json(json!({ "resourceType": "OperationOutcome",
                "issue": [{ "severity": "error", "code": "not-found" }] }))
    };
    for (case, answer) in [("Ben", nobody()), ("Eva", nobody()), ("domain", unknown())] {
        let held = Waits::new().await;
        receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
        while apply(&held.svc).await.is_some() {}
        match case {
            "Ben" => decided(&held.ben_has_his(&["NAT-EVA"])),
            "Eva" => decided(&[held.eva(&["NAT-EVA", "NAT-BEN"])]),
            _ => {}
        }
        searched(Some(answer));

        assert_eq!(held.asks().await, 1, "{case}");

        assert_eq!(held.finds("NAT-BEN").await, None, "{case}: it is closed");
        assert_eq!(
            carries(&held.db, held.pair.ben_person).await,
            ["NI NAT-BEN", "login NAT-BEN"],
            "{case}: it stays"
        );
        searched(None);
    }
}

/// The error names the health indicator and the list, and both tell of the number.
#[tokio::test]
async fn the_error_and_the_health_page_lead_to_a_left_out_number() {
    let held = Waits::new().await;
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    let svc = Arc::new(reopened(&held.db).await);
    let health = PatientNumbersHealth::of(&svc).expect("a patient template is mapped");

    let told = IndexError::NumberUnsure.to_string();
    for named in ["`patient_numbers`", "number_unsure_since"] {
        assert!(told.contains(named), "{told}");
    }
    let page = health.check().await;
    assert_eq!(page.state(), State::Degraded);
    assert!(
        page.detail()
            .is_some_and(|detail| detail.contains("number_unsure_since")),
        "{page:?}"
    );

    held.asks().await;
    assert_eq!(health.check().await.state(), State::Up);
}

/// The Registry did not answer. The next check of the subscription finds that it does.
#[tokio::test]
async fn a_number_is_asked_about_as_soon_as_the_registry_answers_again() {
    let held = Waits::new().await;
    receive(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    while apply(&held.svc).await.is_some() {}
    searched(Some(ResponseTemplate::new(503)));
    assert_eq!(held.asks().await, 1);
    searched(None);
    assert_eq!(held.asks().await, 0, "not due yet");
    let registry = registry().await;
    Mock::given(method("POST"))
        .and(path("/fhir/Subscription"))
        .respond_with(created(&registry.server))
        .mount(&registry.server)
        .await;

    check(&held.svc, &registry.subscription).await;

    assert_eq!(held.asks().await, 1);
    held.assert_withdrawn().await;
}

/// The store had lost the numbers (#8881), and the Registry names Eva for Ben's: the list
/// says to decide the merge, not to take the number out of his `PERSON`.
#[tokio::test]
async fn the_list_of_closed_numbers_says_to_decide_a_merge_that_waits() {
    let held = Waits::new().await;
    sqlx::query("DELETE FROM party.binding_patient_identifier")
        .execute(&held.db.pool())
        .await
        .expect("the numbers are lost");
    held.svc
        .refill_binding(std::time::Duration::ZERO)
        .await
        .expect("the refill runs");
    let registry = registry().await;
    Box::pin(held.svc.pmir_ask_closed_next(&registry.subscription))
        .await
        .expect("the Registry answers");

    let listed = with_committer(Some(operator()), held.svc.pmir_refused())
        .await
        .expect("the list reads")
        .closed_numbers
        .stay_closed;

    let ben = listed
        .iter()
        .find(|closed| closed.person == held.pair.ben_person)
        .expect("Ben's stay closed");
    assert!(
        ben.to_check.contains("decide the merge first"),
        "{}",
        ben.to_check
    );
}
