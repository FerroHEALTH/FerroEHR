// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The feed that stood still (#8342): it is told, it is switched on where the
//! Registry goes on by itself, and every tied patient is read back (ITI-78)
//! before it counts as whole. PMIR 1.6.0 §2:3.94 leaves the schedule and the
//! recovery to the subscriber: our own design.

use std::sync::Arc;

use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::health::FeedHealth;
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::service::demographic::identity_feed::read_back::ReadBack;
use ferroehr::service::demographic::identity_feed::standing::Standing;
use ferroehr::service::demographic::identity_feed::subscribe::{
    RESUMES, SubscribeOutcome, Subscription,
};
use ferroehr::versioning::committer::with_committer;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::HealthIndicator as _;
use ihe_iti::pmir::server::notification::Notice;
use ihe_iti::pmir::subscription::SubscriptionStatus;
use serde_json::{Value, json};
use stub_server::MockServer;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockGuard, ResponseTemplate};

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, sorted};
use crate::pmir_doubt_sorted::DECIDER;
use crate::pmir_no_holder::{Known, applied, known, receive_merge};
use crate::pmir_operator::{operator, read_back, retry, settle};
use crate::pmir_overtaken::assert_conflict;
use crate::pmir_parts::was_refused;
use crate::pmir_person::{reopened, states};
use crate::pmir_refusals::{FEED, consumer, national, receive, trc};
use crate::pmir_subscription::{created, subscription};

const JSON: &str = "application/fhir+json";

/// The `Subscription` in `status`, with whether the Registry states that it goes
/// on where it stopped.
pub(crate) async fn held(registry: &MockServer, status: &str, resumes: bool) -> MockGuard {
    let mut body = json!({ "resourceType": "Subscription", "id": "sub-1", "status": status,
        "reason": "feed", "criteria": "Patient",
        "channel": { "type": "message", "endpoint": FEED, "payload": JSON } });
    if resumes {
        body["extension"] = json!([{ "url": RESUMES, "valueBoolean": true }]);
    }
    Mock::given(method("GET"))
        .and(path("/fhir/Subscription/sub-1"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", JSON)
                .set_body_json(body),
        )
        .mount_as_scoped(registry)
        .await
}

/// The Registry's `Patient` `pix` with `nationals`, merged into `survivor` when
/// it names one.
async fn shows(registry: &MockServer, pix: &str, nationals: &[&str], survivor: Option<&str>) {
    let identifiers: Vec<Value> = nationals
        .iter()
        .map(|value| json!({ "system": NATIONAL, "value": value }))
        .collect();
    let mut body = json!({ "resourceType": "Patient", "id": pix, "active": survivor.is_none() });
    // FHIR R4 json.html, "an array can never be empty": one without a value is left out.
    if !identifiers.is_empty() {
        body["identifier"] = Value::Array(identifiers);
    }
    if let Some(survivor) = survivor {
        body["link"] = json!([{ "type": "replaced-by",
            "other": { "reference": format!("Patient/{survivor}") } }]);
    }
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{pix}")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", JSON)
                .set_body_json(body),
        )
        .mount(registry)
        .await;
}

/// A deployment whose feed is subscribed and tied two patients, A and B.
struct Fed {
    db: testkit::TestDb,
    svc: FerroEhrService,
    registry: MockServer,
    subscription: Subscription,
    a: Known,
    b: Known,
}

async fn fed() -> Fed {
    let registry = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/fhir/Subscription"))
        .respond_with(created(&registry))
        .mount(&registry)
        .await;
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let subscription = subscription(&registry);
    check(&svc, &subscription).await;
    let active = held(&registry, "active", false).await;
    check(&svc, &subscription).await;
    assert_eq!(
        step(&svc, &subscription).await,
        ReadBack::Idle,
        "nobody yet"
    );
    drop(active);
    let (a, b) = (
        known(&svc, "A", "NAT-A").await,
        known(&svc, "B", "NAT-B").await,
    );
    let both = [
        Notice::Updated(Box::new(national(&a.pix, &["NAT-A"]))),
        Notice::Updated(Box::new(national(&b.pix, &["NAT-B"]))),
    ];
    receive(&svc, "known", &both).await;
    applied(&svc).await;
    Fed {
        db,
        svc,
        registry,
        subscription,
        a,
        b,
    }
}

pub(crate) async fn check(svc: &FerroEhrService, subscription: &Subscription) -> SubscribeOutcome {
    svc.pmir_subscribe(subscription)
        .await
        .expect("the check runs")
}

async fn step(svc: &FerroEhrService, subscription: &Subscription) -> ReadBack {
    Box::pin(svc.pmir_read_back_next(subscription))
        .await
        .expect("the step runs")
}

/// Reads until nobody is left. A step that failed gives its lock back once its
/// connection has rolled back, so one after it may find the lock held.
pub(crate) async fn read_all(svc: &FerroEhrService, subscription: &Subscription) {
    while step(svc, subscription).await != ReadBack::Idle {}
}

async fn standing(svc: &FerroEhrService) -> Standing {
    svc.pmir_standing()
        .await
        .expect("the standing reads")
        .expect("a check ran")
}

/// The state and the detail the `pmir_feed` indicator answers.
async fn health(svc: FerroEhrService) -> (State, String) {
    let told = FeedHealth::new(Arc::new(svc)).check().await;
    (told.state(), told.detail().unwrap_or_default().to_owned())
}

impl Fed {
    /// One turn of the applier, which asks this Registry.
    async fn apply(&self) -> Option<Applied> {
        Box::pin(self.svc.pmir_apply_next(Uuid::now_v7(), &self.subscription))
            .await
            .expect("the apply runs")
    }

    /// Has an operator read everybody back.
    async fn read_everybody(&self) {
        let _active = held(&self.registry, "active", true).await;
        read_back(&self.svc).await;
        check(&self.svc, &self.subscription).await;
        read_all(&self.svc, &self.subscription).await;
    }

    /// Has an operator read everybody back, and applies what that found.
    async fn read_back_and_applied(&self) {
        self.read_everybody().await;
        let mut turns = 0;
        while let Some(turn) = self.apply().await {
            assert!(matches!(turn, Applied::Applied(_)), "{turn:?}");
            turns += 1;
        }
        assert!(turns > 0, "the reading back found something");
    }

    /// Settles the refused message `id`.
    async fn discard(&self, id: &str) {
        settle(&self.svc, id, Decision::Discard, "read back")
            .await
            .expect("settled");
    }

    /// Stops the feed at the Registry and has it active again.
    async fn stopped_and_active(&self) -> MockGuard {
        let stopped = held(&self.registry, "error", false).await;
        check(&self.svc, &self.subscription).await;
        drop(stopped);
        let active = held(&self.registry, "active", false).await;
        check(&self.svc, &self.subscription).await;
        active
    }
}

#[tokio::test]
async fn a_merge_missed_while_the_feed_stood_still_is_read_back_and_worked_in() {
    let fed = fed().await;
    let outcome = {
        let _stopped = held(&fed.registry, "error", false).await;
        check(&fed.svc, &fed.subscription).await
    };
    assert_eq!(outcome, SubscribeOutcome::Held(SubscriptionStatus::Error));
    let stopped = standing(&fed.svc).await;
    assert!(stopped.stopped_since.is_some(), "{stopped:?}");
    let other = consumer(&fed.db, false).await;
    let (state, detail) = health(other).await;
    assert_eq!(state, State::Degraded);
    assert!(
        detail.contains("switch the subscription on there"),
        "{detail}"
    );

    shows(&fed.registry, &fed.a.pix, &[], Some(&fed.b.pix)).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B", "NAT-A"], None).await;
    let _active = held(&fed.registry, "active", false).await;
    check(&fed.svc, &fed.subscription).await;
    let begun = standing(&fed.svc).await;
    assert_eq!((begun.patients_read, begun.patients_total), (0, 2));
    assert_eq!(begun.behind_since(), stopped.stopped_since);

    // Another replica goes on where the first one stopped.
    assert_eq!(step(&fed.svc, &fed.subscription).await, ReadBack::Read);
    let two = consumer(&fed.db, false).await;
    let (state, detail) = health(consumer(&fed.db, false).await).await;
    assert_eq!(state, State::Degraded);
    assert!(detail.starts_with("catching up: 1 of 2"), "{detail}");
    assert_eq!(step(&two, &fed.subscription).await, ReadBack::Read);
    assert_eq!(step(&two, &fed.subscription).await, ReadBack::Idle);
    while let Some(turn) = fed.apply().await {
        assert!(matches!(turn, Applied::Applied(_)), "{turn:?}");
    }
    assert_eq!(
        trc(&fed.svc, NATIONAL, "NAT-A").await,
        sorted(vec![fed.a.ehr, fed.b.ehr]),
        "the merge holds"
    );
    let whole = standing(&fed.svc).await;
    assert_eq!(whole.behind_since(), None);
    assert!(whole.behind_until.is_some(), "the last period stays told");
    assert_eq!(health(two).await.0, State::Up);

    let told: Vec<String> = sqlx::query_scalar(
        "SELECT origin FROM party.pmir_message WHERE state = 'applied' ORDER BY sequence",
    )
    .fetch_all(&fed.db.pool())
    .await
    .expect("the messages read");
    assert_eq!(told.first().map(String::as_str), Some("feed"));
    assert!(told.iter().skip(1).all(|origin| origin == "read-back"));
    let asked = fed.registry.received_requests().await.expect("recorded");
    assert!(
        asked
            .iter()
            .filter(|request| request.url.path().contains("/Patient"))
            .all(|request| request.method.as_str() == "GET"),
        "nothing is written at the Registry"
    );
}

#[tokio::test]
async fn an_undoing_missed_while_the_feed_stood_still_separates_the_records() {
    let fed = fed().await;
    let merge = [
        Notice::Merged(Box::new(crate::pmir_refusals::merged(
            &fed.a.pix, &fed.b.pix,
        ))),
        Notice::Updated(Box::new(national(&fed.b.pix, &["NAT-B", "NAT-A"]))),
    ];
    receive(&fed.svc, "merge", &merge).await;
    applied(&fed.svc).await;
    shows(&fed.registry, &fed.a.pix, &["NAT-A"], None).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    let _active = fed.stopped_and_active().await;
    read_all(&fed.svc, &fed.subscription).await;
    while let Some(turn) = fed.apply().await {
        assert!(matches!(turn, Applied::Applied(_)), "{turn:?}");
    }
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-A").await, [fed.a.ehr]);
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-B").await, [fed.b.ehr]);
}

/// A patient without a `PERSON` was merged into B, and the undoing was missed: the
/// reading back takes the two apart, and B's record stays B's.
#[tokio::test]
async fn an_undoing_read_back_gives_a_patient_without_a_person_no_record() {
    let fed = fed().await;
    let c = Uuid::now_v7().to_string();
    let merge = [
        Notice::Merged(Box::new(crate::pmir_refusals::merged(&c, &fed.b.pix))),
        Notice::Updated(Box::new(national(&fed.b.pix, &["NAT-B", "NAT-C"]))),
    ];
    receive(&fed.svc, "merge", &merge).await;
    applied(&fed.svc).await;
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-C").await, [fed.b.ehr]);
    shows(&fed.registry, &fed.a.pix, &["NAT-A"], None).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    shows(&fed.registry, &c, &["NAT-C"], None).await;
    let _active = fed.stopped_and_active().await;
    read_all(&fed.svc, &fed.subscription).await;
    while let Some(turn) = fed.apply().await {
        assert!(matches!(turn, Applied::Applied(_)), "{turn:?}");
    }
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-C").await, Vec::new());
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-B").await, [fed.b.ehr]);
}

#[tokio::test]
async fn a_patient_who_is_as_the_store_has_them_changes_nothing() {
    let fed = fed().await;
    shows(&fed.registry, &fed.a.pix, &["NAT-A"], None).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    let _active = fed.stopped_and_active().await;
    read_all(&fed.svc, &fed.subscription).await;
    assert_eq!(fed.apply().await, None, "no message is made");
    assert_eq!(standing(&fed.svc).await.behind_since(), None);
}

/// A Supplier may leave a merged patient out, so no answer proves nothing.
#[tokio::test]
async fn a_patient_without_an_answer_is_named_and_a_retry_reads_everybody_again() {
    let fed = fed().await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{}", fed.a.pix)))
        .respond_with(
            ResponseTemplate::new(404)
                .insert_header("content-type", JSON)
                .set_body_json(json!({ "resourceType": "OperationOutcome",
                    "issue": [{ "severity": "error", "code": "not-found" }] })),
        )
        .up_to_n_times(1)
        .mount(&fed.registry)
        .await;
    let _active = fed.stopped_and_active().await;
    read_all(&fed.svc, &fed.subscription).await;
    let turn = fed.apply().await;
    let Some(Applied::Refused(message, Refusal::Unanswered)) = turn else {
        panic!("one message names the patient: {turn:?}");
    };
    let named: Vec<String> =
        sqlx::query_scalar("SELECT identities FROM party.pmir_message WHERE message_id = $1")
            .bind(&message)
            .fetch_one(&fed.db.pool())
            .await
            .expect("the message reads");
    assert_eq!(named, std::slice::from_ref(&fed.a.pix));
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-A").await, [fed.a.ehr]);
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-B").await, [fed.b.ehr]);

    shows(&fed.registry, &fed.a.pix, &["NAT-A"], None).await;
    retry(&fed.svc, &message)
        .await
        .expect("the operator retries");
    applied(&fed.svc).await;
    check(&fed.svc, &fed.subscription).await;
    assert_eq!(standing(&fed.svc).await.patients_total, 2, "all of them");
    read_all(&fed.svc, &fed.subscription).await;
    assert_eq!(fed.apply().await, None);
    assert_eq!(standing(&fed.svc).await.behind_since(), None);
}

/// One message names everybody without an answer, however often they are read.
#[tokio::test]
async fn patients_without_an_answer_stay_one_message_however_often_they_are_read() {
    let fed = fed().await;
    for pix in [&fed.a.pix, &fed.b.pix] {
        Mock::given(method("GET"))
            .and(path(format!("/fhir/Patient/{pix}")))
            .respond_with(
                ResponseTemplate::new(404)
                    .insert_header("content-type", JSON)
                    .set_body_json(json!({ "resourceType": "OperationOutcome",
                        "issue": [{ "severity": "error", "code": "not-found" }] })),
            )
            .mount(&fed.registry)
            .await;
    }
    let mut both = vec![fed.a.pix.clone(), fed.b.pix.clone()];
    both.sort();
    let one_names_both = async |when: &str| {
        while fed.apply().await.is_some() {}
        let listed = crate::pmir_operator::list(&fed.svc).await;
        let named: Vec<Vec<String>> = listed.iter().map(|m| m.identities.clone()).collect();
        assert_eq!(named, std::slice::from_ref(&both), "{when}");
        listed[0].message_id.clone()
    };
    let _active = fed.stopped_and_active().await;
    read_all(&fed.svc, &fed.subscription).await;
    let mut waits = one_names_both("the first reading").await;

    for when in ["a retry", "a second retry"] {
        retry(&fed.svc, &waits).await.expect("the operator retries");
        applied(&fed.svc).await;
        check(&fed.svc, &fed.subscription).await;
        read_all(&fed.svc, &fed.subscription).await;
        waits = one_names_both(when).await;
    }
    read_back(&fed.svc).await;
    check(&fed.svc, &fed.subscription).await;
    read_all(&fed.svc, &fed.subscription).await;
    one_names_both("a reading an operator asks for").await;
}

#[tokio::test]
async fn a_feed_in_error_is_switched_on_only_where_the_registry_goes_on_by_itself() {
    let fed = fed().await;
    let switched = Mock::given(method("PUT"))
        .and(path("/fhir/Subscription/sub-1"))
        .respond_with(created(&fed.registry).insert_header("content-type", JSON))
        .expect(0)
        .mount_as_scoped(&fed.registry)
        .await;
    for (status, resumes) in [("error", false), ("off", true)] {
        let _held = held(&fed.registry, status, resumes).await;
        let outcome = check(&fed.svc, &fed.subscription).await;
        assert!(matches!(outcome, SubscribeOutcome::Held(_)), "{status}");
    }
    drop(switched);
    let _error = held(&fed.registry, "error", true).await;
    let refused = Mock::given(method("PUT"))
        .and(path("/fhir/Subscription/sub-1"))
        .respond_with(ResponseTemplate::new(503))
        .mount_as_scoped(&fed.registry)
        .await;
    fed.svc
        .pmir_subscribe(&fed.subscription)
        .await
        .expect_err("the Registry does not take it");
    assert!(standing(&fed.svc).await.resumes, "what was found is kept");
    drop(refused);
    Mock::given(method("PUT"))
        .and(path("/fhir/Subscription/sub-1"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", JSON)
                .set_body_json(json!({ "resourceType": "Subscription", "status": "active",
                    "reason": "feed", "criteria": "Patient",
                    "channel": { "type": "message", "endpoint": FEED } })),
        )
        .expect(1)
        .mount(&fed.registry)
        .await;
    assert_eq!(
        check(&fed.svc, &fed.subscription).await,
        SubscribeOutcome::Resumed
    );
    assert!(standing(&fed.svc).await.stopped_since.is_some());
}

/// A merged patient whose Registry does not say into whom proves no more than one
/// it does not answer for, and a request that went astray is no answer at all.
#[tokio::test]
async fn a_patient_merged_into_nobody_named_is_named_and_a_request_astray_is_repeated() {
    let fed = fed().await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    let _active = fed.stopped_and_active().await;
    // Nothing answers for A yet, so the step fails and stays where it is.
    if fed.b.pix < fed.a.pix {
        assert_eq!(step(&fed.svc, &fed.subscription).await, ReadBack::Read);
    }
    Box::pin(fed.svc.pmir_read_back_next(&fed.subscription))
        .await
        .expect_err("a bare 404 says nothing about a patient");
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{}", fed.a.pix)))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", JSON)
                .set_body_json(json!({ "resourceType": "Patient", "id": fed.a.pix,
                                       "active": false })),
        )
        .mount(&fed.registry)
        .await;
    read_all(&fed.svc, &fed.subscription).await;
    let turn = fed.apply().await;
    assert!(
        matches!(turn, Some(Applied::Refused(_, Refusal::Unanswered))),
        "{turn:?}"
    );
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-A").await, [fed.a.ehr]);
}

/// A check that comes long after the one before cannot tell whether the feed
/// stopped in between, but the Registry can: where it states that it goes on where
/// it stopped, it kept every message.
#[tokio::test]
async fn a_long_time_without_a_check_costs_nothing_where_the_registry_kept_every_message() {
    let fed = fed().await;
    for resumes in [true, false] {
        let _active = held(&fed.registry, "active", resumes).await;
        sqlx::query("UPDATE party.pmir_subscription SET checked_at = now() - interval '1 hour'")
            .execute(&fed.db.pool())
            .await
            .expect("an hour passes");
        check(&fed.svc, &fed.subscription).await;
        let told = standing(&fed.svc).await;
        assert_eq!(told.reading_since.is_none(), resumes, "{told:?}");
        assert_eq!(told.behind_since().is_none(), resumes, "{told:?}");
    }
}

/// After an `error` the feed is whole as soon as it is active where the Registry
/// kept every message; after `off`, during which none is kept, it is not.
#[tokio::test]
async fn a_feed_switched_off_is_read_back_whatever_the_registry_states() {
    let fed = fed().await;
    Mock::given(method("PUT"))
        .and(path("/fhir/Subscription/sub-1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&fed.registry)
        .await;
    for (status, read) in [("error", false), ("off", true)] {
        let stopped = held(&fed.registry, status, true).await;
        // The Registry sets the feed to active by itself; the switch does not matter.
        let _outcome = fed.svc.pmir_subscribe(&fed.subscription).await;
        assert!(standing(&fed.svc).await.stopped_since.is_some(), "{status}");
        drop(stopped);
        let _active = held(&fed.registry, "active", true).await;
        check(&fed.svc, &fed.subscription).await;
        let told = standing(&fed.svc).await;
        assert_eq!(told.stopped_since, None, "{status}");
        assert_eq!(told.reading_since.is_some(), read, "{status}: {told:?}");
        assert!(told.behind_from.is_some(), "the period stays told");
    }
}

/// What no check can see, an operator says.
#[tokio::test]
async fn an_operator_has_everybody_read_back() {
    let fed = fed().await;
    let _active = held(&fed.registry, "active", true).await;
    check(&fed.svc, &fed.subscription).await;
    fed.svc
        .pmir_read_back()
        .await
        .expect_err("an act names its operator");
    read_back(&fed.svc).await;
    check(&fed.svc, &fed.subscription).await;
    let told = standing(&fed.svc).await;
    assert!(told.reading_since.is_some(), "{told:?}");
    assert_eq!(told.patients_total, 2);
}

/// A merge found by reading back is undone at the Registry before it is applied.
#[tokio::test]
async fn a_merge_read_back_and_undone_since_is_never_made() {
    let fed = fed().await;
    shows(&fed.registry, &fed.a.pix, &[], Some(&fed.b.pix)).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B", "NAT-A"], None).await;
    let _active = fed.stopped_and_active().await;
    read_all(&fed.svc, &fed.subscription).await;
    crate::pmir_registry::decided(&[
        Notice::Updated(Box::new(national(&fed.a.pix, &["NAT-A"]))),
        Notice::Updated(Box::new(national(&fed.b.pix, &["NAT-B"]))),
    ]);
    applied(&fed.svc).await;
    while let Some(turn) = crate::pmir_refusals::apply(&fed.svc).await {
        assert!(matches!(turn, Applied::Applied(_)), "{turn:?}");
    }
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-A").await, [fed.a.ehr]);
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-B").await, [fed.b.ehr]);
}

/// What an overtaken message said of a tied patient is read back, once the later one that
/// said it too was settled (#8865).
#[tokio::test]
async fn a_number_of_two_messages_nobody_can_retry_is_read_back() {
    let fed = fed().await;
    for id in ["old", "later"] {
        let new = national(&fed.a.pix, &["NAT-A", "NAT-NEW"]);
        receive(&fed.svc, id, &[Notice::Updated(Box::new(new))]).await;
        was_refused(&fed.db, id, "commit").await;
    }
    fed.discard("later").await;
    let next = format!("`ferroehr pmir read-back` reads {}", fed.a.pix);
    assert_conflict(retry(&fed.svc, "old").await, "settled", &next);
    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-NEW").await, []);

    shows(&fed.registry, &fed.a.pix, &["NAT-A", "NAT-NEW"], None).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    fed.read_back_and_applied().await;
    fed.discard("old").await;

    assert_eq!(trc(&fed.svc, NATIONAL, "NAT-NEW").await, [fed.a.ehr]);
}

/// What only the older message says of a patient is worked in by the steps the conflict names
/// for each: the reading back for one tied here, a new announcement for anybody else (#8872).
#[tokio::test]
async fn the_others_of_an_overtaken_message_are_worked_in_as_the_conflict_says() {
    let fed = fed().await;
    let stranger = known(&fed.svc, "C", "NAT-C").await.pix;
    let new = Notice::Updated(Box::new(national(&stranger, &["NAT-C"])));
    let old = [
        Notice::Updated(Box::new(national(&fed.a.pix, &["NAT-A", "NAT-A2"]))),
        Notice::Updated(Box::new(national(&fed.b.pix, &["NAT-B", "NAT-B2"]))),
        new.clone(),
    ];
    receive(&fed.svc, "old", &old).await;
    was_refused(&fed.db, "old", "commit").await;
    let later = national(&fed.a.pix, &["NAT-A", "NAT-A3"]);
    receive(&fed.svc, "later", &[Notice::Updated(Box::new(later))]).await;
    applied(&fed.svc).await;

    let next = format!(
        "`ferroehr pmir read-back` reads {}, and have the Registry announce {stranger} again",
        fed.b.pix
    );
    let over = format!("{} in later, applied", fed.a.pix);
    let answer = retry(&fed.svc, "old").await;
    let told = answer.as_ref().expect_err("overtaken").to_string();
    assert!(told.contains(&over), "{told}");
    assert_conflict(answer, "applied", &next);

    shows(&fed.registry, &fed.a.pix, &["NAT-A", "NAT-A3"], None).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B", "NAT-B2"], None).await;
    fed.read_back_and_applied().await;
    receive(&fed.svc, "again", &[new]).await;
    applied(&fed.svc).await;
    fed.discard("old").await;

    for (number, records) in [
        ("NAT-A2", vec![]),
        ("NAT-A3", vec![fed.a.ehr]),
        ("NAT-B2", vec![fed.b.ehr]),
    ] {
        assert_eq!(trc(&fed.svc, NATIONAL, number).await, records, "{number}");
    }
    let tied: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM party.pmir_identity \
         WHERE pix_id = $1 AND person_id IS NOT NULL)",
    )
    .bind(&stranger)
    .fetch_one(&fed.db.pool())
    .await
    .expect("the identity reads");
    assert!(tied, "the announced patient has a PERSON");
}

/// A merge is read back when the later message about the survivor waits for that merge and
/// is refused again (#8865).
#[tokio::test]
async fn a_merge_whose_later_message_is_refused_again_is_read_back() {
    let fed = fed().await;
    receive_merge(&fed.svc, &fed.a, &fed.b).await;
    was_refused(&fed.db, "merge", "commit").await;
    let survivor = national(&fed.b.pix, &["NAT-B"]);
    receive(&fed.svc, "later", &[Notice::Updated(Box::new(survivor))]).await;
    was_refused(&fed.db, "later", "pseudonym-held").await;
    let next = "retry later first";
    assert_conflict(retry(&fed.svc, "merge").await, "refused", next);
    retry(&fed.svc, "later")
        .await
        .expect("the newest one is retried");
    was_refused(&fed.db, "later", "pseudonym-held").await;

    shows(&fed.registry, &fed.a.pix, &[], Some(&fed.b.pix)).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B", "NAT-A"], None).await;
    fed.read_back_and_applied().await;
    fed.discard("later").await;
    fed.discard("merge").await;

    assert_eq!(
        trc(&fed.svc, NATIONAL, "NAT-A").await,
        sorted(vec![fed.a.ehr, fed.b.ehr]),
        "the merge holds"
    );
}

/// The one patient a person answered about is read back and what differs is worked in, while
/// everybody else still waits for the reading back that is under way.
async fn reads_the_one_answered(svc: &FerroEhrService, subscription: &Subscription) {
    let asked = Box::pin(svc.pmir_read_answered(subscription)).await;
    assert_eq!(asked.expect("the Registry answers"), 1, "one alone");
    let turn = Box::pin(svc.pmir_apply_next(Uuid::now_v7(), subscription)).await;
    assert!(matches!(turn, Ok(Some(Applied::Applied(_)))), "{turn:?}");
    let under_way = standing(svc).await;
    assert!(under_way.reading_since.is_some(), "{under_way:?}");
    assert_eq!(under_way.patients_read, 0, "nobody else yet");
    let asked = Box::pin(svc.pmir_read_answered(subscription)).await;
    assert_eq!(asked.expect("nobody is asked about"), 0, "it agrees now");
}

/// A Registry that never says whose a pseudonym is states the patient as before, so the
/// reading back sees nothing new but for what a person answered here (#8847). That one is read
/// before everybody else.
#[tokio::test]
async fn an_answer_and_its_taking_back_are_worked_in_by_a_read_back() {
    let fed = fed().await;
    let (svc, pix) = (&reopened(&fed.db).await, fed.a.pix.as_str());
    let pseudonym: String = sqlx::query_scalar("SELECT subject_id FROM clinical.ehr WHERE id = $1")
        .bind(fed.a.ehr)
        .fetch_one(&fed.db.pool())
        .await
        .expect("the EHR");
    let other = Uuid::now_v7().to_string();
    for (id, stated) in [("announced", &pseudonym), ("left-out", &other)] {
        receive(svc, id, &[states(pix, &["NAT-A"], &[stated])]).await;
        applied(svc).await;
    }
    assert!(trc(svc, NATIONAL, "NAT-A").await.is_empty(), "at neither");
    let why = (DECIDER, "from the paper chart");
    let work = svc.answer_record_in_doubt(fed.a.ehr, Some(pix), why);
    Box::pin(with_committer(Some(operator()), work))
        .await
        .expect("answered");

    let patient = json!({ "resourceType": "Patient", "id": pix, "active": true, "identifier": [
        { "system": NATIONAL, "value": "NAT-A" }, { "system": CLINICAL, "value": other }
    ] });
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{pix}")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", JSON)
                .set_body_json(patient),
        )
        .mount(&fed.registry)
        .await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B"], None).await;
    let _active = held(&fed.registry, "active", true).await;
    read_back(svc).await;
    check(svc, &fed.subscription).await;
    reads_the_one_answered(svc, &fed.subscription).await;
    assert_eq!(trc(svc, NATIONAL, "NAT-A").await, [fed.a.ehr], "it opens");

    let work = svc.withdraw_answer_in_doubt(fed.a.ehr, (DECIDER, "the wrong chart"));
    Box::pin(with_committer(Some(operator()), work))
        .await
        .expect("taken back");
    assert!(trc(svc, NATIONAL, "NAT-A").await.is_empty(), "at once");
    let gone = MockServer::start().await;
    let silent = subscription(&gone);
    let unread = Box::pin(svc.pmir_read_answered(&silent)).await;
    assert!(unread.is_err(), "the Registry is down: {unread:?}");
    assert!(trc(svc, NATIONAL, "NAT-A").await.is_empty(), "all the same");
    reads_the_one_answered(svc, &fed.subscription).await;
    assert!(trc(svc, NATIONAL, "NAT-A").await.is_empty(), "at neither");
}

/// A merge is read back from either of its patients. While it stays refused, no round of
/// reading back adds to what the operator has before them (#8865).
#[tokio::test]
async fn a_merge_that_stays_refused_is_read_back_once() {
    let fed = fed().await;
    shows(&fed.registry, &fed.a.pix, &[], Some(&fed.b.pix)).await;
    shows(&fed.registry, &fed.b.pix, &["NAT-B", "NAT-A"], None).await;
    let mut rows: Vec<i64> = Vec::new();
    for _ in 0..3 {
        fed.read_everybody().await;
        sqlx::query(
            "UPDATE party.pmir_message SET state = 'refused', reason = 'commit', \
             refused_at = now(), attempts = 1 WHERE state = 'received'",
        )
        .execute(&fed.db.pool())
        .await
        .expect("refused");
        let stored = "SELECT count(*) FROM party.pmir_message WHERE origin = 'read-back'";
        let stored = sqlx::query_scalar(stored).fetch_one(&fed.db.pool()).await;
        rows.push(stored.expect("the messages count"));
    }
    assert_eq!(rows, [2, 2, 2], "one from either patient, and no more");
}
