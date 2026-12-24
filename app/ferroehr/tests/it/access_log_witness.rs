// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The publication of the access log's checkpoints to an external witness
//! beside the write-once directory, against a stub witness (#7059).

use ehds_logging::witness::http::{HeldCheckpoint, Problem};
use ferroehr::access_log::config::WitnessConfig;
use ferroehr::access_log::publish::{Publication, PublicationState, PublishError, file_name};
use ferroehr::access_log::witness::Witness;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_smart::config::endpoint::EndpointSection;
use serde_json::value::RawValue;
use stub_server::MockServer;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::access_log_checkpoint::{
    append, checkpoints, generate_key, id_of, keyring, publish_directory,
};

const SYSTEM: &str = "cdr-witness.example.org";

/// The witness at `server`.
fn witness(server: &MockServer) -> Witness {
    Witness::new(&WitnessConfig {
        endpoint: EndpointSection {
            url: SecretUrl::new(server.uri()),
            ..EndpointSection::default()
        },
    })
    .expect("the witness client builds")
}

/// A held checkpoint as the witness writes it, at `sequence`, in the
/// contract's own type.
fn held(sequence: i64) -> HeldCheckpoint {
    HeldCheckpoint {
        system_id: SYSTEM.to_owned(),
        sequence,
        depositor: "ferroehr".to_owned(),
        received: "2026-12-05T12:00:00Z".parse().expect("an instant"),
        checkpoint: RawValue::from_string(format!(
            r#"{{"system_id":"{SYSTEM}","sequence":{sequence}}}"#
        ))
        .expect("the checkpoint is JSON"),
    }
}

/// With a directory and a witness configured, the newest checkpoint is
/// written to the directory and deposited with the witness as the same JSON,
/// and counts as published once both hold it.
#[tokio::test]
async fn the_checkpoint_goes_to_the_directory_and_the_witness_alike() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = &testdb.pool();
    let log = checkpoints(pool, SYSTEM, keyring(&generate_key()));
    let first = append(&log, SYSTEM).await;
    log.seal().await.expect("seal");
    let head = id_of(pool, first.last().expect("an entry")).await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/access-log-checkpoints"))
        .respond_with(ResponseTemplate::new(201).set_body_json(held(head)))
        .expect(1)
        .mount(&server)
        .await;
    let directory = publish_directory();
    let publication = Publication::new(Some(directory.clone()), Some(witness(&server)));
    publication.run(&log).await;
    assert!(
        matches!(publication.state(), PublicationState::Published { sequence: Some(s), .. } if s == head),
        "{:?}",
        publication.state()
    );

    let checkpoint = log.at(head).await.expect("read").expect("the checkpoint");
    let file = std::fs::read(file_name(&directory, &checkpoint)).expect("the published file");
    let deposits = server.received_requests().await.expect("recorded requests");
    assert_eq!(deposits.len(), 1);
    assert_eq!(
        deposits.first().map(|request| request.body.clone()),
        Some(file),
        "the witness receives the checkpoint exactly as it is published"
    );
    std::fs::remove_dir_all(directory).expect("clean up");
}

/// A witness that holds another checkpoint at the position fails the run as
/// a contradiction, which the health indicator reads, and the checkpoint is
/// not marked published; a later run that the witness holds publishes it.
#[tokio::test]
async fn a_contradiction_fails_the_run_until_the_witness_holds_the_checkpoint() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = &testdb.pool();
    let log = checkpoints(pool, SYSTEM, keyring(&generate_key()));
    let first = append(&log, SYSTEM).await;
    log.seal().await.expect("seal");
    let head = id_of(pool, first.last().expect("an entry")).await;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/access-log-checkpoints"))
        .respond_with(ResponseTemplate::new(409).set_body_json(Problem {
            kind: "about:blank".to_owned(),
            title: "Conflict".to_owned(),
            status: 409,
            detail: "another checkpoint is held at that position".to_owned(),
            held: Some(held(head)),
        }))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/access-log-checkpoints"))
        .respond_with(ResponseTemplate::new(200).set_body_json(held(head)))
        .mount(&server)
        .await;

    let publication = Publication::new(None, Some(witness(&server)));
    let refused = publication
        .publish(&log)
        .await
        .expect_err("a contradiction");
    assert!(
        matches!(&refused, PublishError::Witness { sequence, source } if *sequence == head && source.is_contradiction()),
        "{refused:?}"
    );

    publication.run(&log).await;
    assert!(
        matches!(publication.state(), PublicationState::Failed { ref reason, .. } if reason.contains("holds another checkpoint")),
        "{:?}",
        publication.state()
    );

    publication.run(&log).await;
    assert!(
        matches!(publication.state(), PublicationState::Published { sequence: Some(s), .. } if s == head),
        "{:?}",
        publication.state()
    );
}
