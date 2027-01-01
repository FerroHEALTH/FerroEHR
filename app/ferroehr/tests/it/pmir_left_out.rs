// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number the Registry withdraws from a patient whose merge waits finds no record, and
//! one the merge only leaves out does (#8878). PMIR 1.6.0 §2:3.93.4.1.2.4 lets a Registry
//! leave out the numbers of the merged patient; what a Consumer makes of it is our own
//! design.

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::approval::Waiting;
use ferroehr::service::demographic::identity_feed::ask::Round;
use ferroehr::service::ehr_index::IndexError;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::telemetry::metrics::PMIR_NUMBERS_TO_ASK;
use ferroehr::versioning::committer::with_committer;
use ihe_iti::pmir::server::notification::Notice;
use wiremock::ResponseTemplate;

use crate::access_path_metrics::{recorder, sample};
use crate::fixtures::record_notices;
use crate::patient_index::NATIONAL;
use crate::pmir_apart::opens;
use crate::pmir_ask::asked;
use crate::pmir_operator::operator;
use crate::pmir_person::{Patient, consumer, states};
use crate::pmir_read_back::read_all;
use crate::pmir_refusals::{apply, receive};
use crate::pmir_registry::{decided, registry, searched, searches};
use crate::pmir_signed_in::{carries, person, worked_in};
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
        asked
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
    let [mut ben, eva] = pair.merge(&["NAT-EVA"]);
    let [_, before] = pair.apart();
    let (Notice::Merged(merged), Notice::Created(alone) | Notice::Updated(alone)) =
        (&mut ben, before)
    else {
        panic!("a merge, and a patient alone");
    };
    merged.identifier = alone.identifier.clone();
    worked_in(&svc, "merge", &[ben, eva]).await;
    let held = Waits { db, svc, pair };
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
    let registry = registry().await;
    for asked in [1, 0] {
        sqlx::query(
            "INSERT INTO party.pmir_feed (reading_since) VALUES (now()) \
             ON CONFLICT (singleton) DO UPDATE SET reading_since = now(), read_through = NULL",
        )
        .execute(&held.db.pool())
        .await
        .expect("the reading begins");
        read_all(&held.svc, &registry.subscription).await;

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
