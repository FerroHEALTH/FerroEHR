// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the log says of a message of the identity feed that is refused: which check, or
//! which class of database error, and no value of a patient (#8865, #8866). PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use tracing_subscriber::layer::SubscriberExt as _;
use uuid::Uuid;

use crate::pmir_parts::{alone, holder, stopped_turn, told};
use crate::pmir_person::consumer;
use crate::pmir_refusals::{apply, consumer as granted_or_not, merged, national, refused};
use crate::pmir_refusals::{patient_with_ehr, receive};
use crate::privacy_leak::CapturedTraces;
use ferroehr::service::demographic::identity_feed::Refusal;

/// The log lines of `act` at the default level, with what it answers.
async fn logged<T>(act: impl Future<Output = T>) -> (T, String) {
    let captured = CapturedTraces::default();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::INFO)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(captured.clone()),
        );
    let guard = tracing::subscriber::set_default(subscriber);
    let answer = act.await;
    drop(guard);
    (answer, captured.text())
}

/// The one line of `log` that says `what`.
fn line<'a>(log: &'a str, what: &str) -> &'a str {
    let mut lines = log.lines().filter(|line| line.contains(what));
    let line = lines.next().unwrap_or_else(|| panic!("{what:?} in {log}"));
    assert_eq!(lines.next(), None, "once");
    line
}

/// Holds that `log` has none of `values`, in any case.
fn assert_names_none(log: &str, values: &[&str]) {
    let log = log.to_lowercase();
    for value in values {
        assert!(!log.contains(&value.to_lowercase()), "{value} in {log}");
    }
}

#[tokio::test]
async fn the_log_says_which_check_refused_a_message_and_no_value_of_a_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = granted_or_not(&db, false).await;
    let ehrs = [
        patient_with_ehr(&svc, "A", &["NAT-A"]).await,
        patient_with_ehr(&svc, "B", &["NAT-B"]).await,
    ];
    let (pix_a, pix_b) = (Uuid::now_v7().to_string(), Uuid::now_v7().to_string());
    let known = [
        Notice::Updated(Box::new(national(&pix_a, &["NAT-A"]))),
        Notice::Updated(Box::new(national(&pix_b, &["NAT-B"]))),
    ];
    receive(&svc, "bind", &known).await;
    apply(&svc).await;
    let merge = [
        Notice::Merged(Box::new(merged(&pix_a, &pix_b))),
        Notice::Updated(Box::new(national(&pix_b, &["NAT-A", "NAT-B"]))),
    ];
    receive(&svc, "ungranted", &merge).await;

    let (applied, log) = logged(apply(&svc)).await;

    assert_eq!(applied, Some(refused("ungranted", Refusal::Commit)));
    let checks = line(&log, "is refused by the commit checks");
    assert!(
        checks.contains("EHR_ACCESS") || checks.contains("grant"),
        "{checks}"
    );
    let of_the_message = line(&log, "an ITI-93 message is refused");
    for said in ["message_id=\"ungranted\"", "reason=\"commit\""] {
        assert!(of_the_message.contains(said), "{of_the_message}");
    }
    let [a, b] = ehrs.map(|ehr| ehr.to_string());
    assert_names_none(&log, &["NAT-A", "NAT-B", &a, &b]);
}

#[tokio::test]
async fn the_log_names_the_class_of_a_stopped_commit_and_no_value_of_a_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let other = holder(&svc).await;
    let one = alone(1);
    let [_, number, pseudonym] = &one[0];
    let id = Uuid::now_v7().to_string();
    receive(&svc, &id, &told(&one)).await;

    let ((), log) = logged(stopped_turn(&svc, &db, pseudonym)).await;

    let stopped = line(&log, "the database refused the commit of an ITI-93 message");
    for said in [&*format!("message_id=\"{id}\""), "sqlstate=\"23505\""] {
        assert!(stopped.contains(said), "{stopped}");
    }
    assert_names_none(&log, &[number, pseudonym, "NAT-HOLDER", &other.pseudonym]);
}
