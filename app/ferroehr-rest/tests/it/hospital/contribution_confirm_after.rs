// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A demographic CONTRIBUTION confirms its policy copies before it writes, as
//! a direct party write does (#7233): on a replica that hears no
//! notification, a CONTRIBUTION decided on a copy behind a policy change made
//! through another replica is refused before it writes and runs once more
//! behind the up-front confirm. The CONTRIBUTION group is ITS-REST
//! Release-1.1.0 Demographic API `POST /demographic/contribution`; no openEHR
//! spec governs the copies: our own design.

use http::StatusCode;
use serde_json::{Value, json};

use crate::common::BASE;
use crate::hospital::build::world;
use crate::hospital::confirm_after::{classify_the_encounter, recorded};
use crate::hospital::metrics::{instruments, reruns};
use crate::hospital::replicas::deaf;
use crate::hospital::world::{PERSONS, ROOT, call, text};

/// A CONTRIBUTION of one new `GROUP` named `name`, committed under the
/// placeholder naming the IT administrator's login.
fn contribution(name: &str) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-GROUP.region.v1";
    let coded = |value: &str, code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code } })
    };
    let audit = json!({
        "change_type": coded("creation", "249"),
        "committer": { "_type": "PARTY_IDENTIFIED",
            "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": PERSONS, "id": ROOT }] }
    });
    json!({
        "versions": [{
            "data": {
                "_type": "GROUP", "archetype_node_id": archetype,
                "archetype_details": { "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
                    "rm_version": "1.1.0" },
                "name": text(name),
                "identities": crate::hospital::world::identities(name)
            },
            "lifecycle_state": coded("complete", "532"),
            "commit_audit": audit.clone()
        }],
        "audit": audit
    })
}

/// A demographic CONTRIBUTION decided on a policy copy behind the store is
/// refused before it writes and runs once more behind the up-front confirm:
/// the CONTRIBUTION after the policy change lands once, with the records of
/// one commit, and the run again is counted once.
#[tokio::test]
async fn a_demographic_contribution_decided_on_a_policy_copy_behind_the_store_runs_once_more() {
    let (provider, exporter) = instruments();
    let mut world = Box::pin(world()).await;
    let (other, _drain, _elsewhere) = deaf(&world).await;
    let uri = format!("{BASE}/demographic/contribution");
    let commit = |name: &str| {
        let body = contribution(name);
        let (other, uri) = (other.clone(), uri.clone());
        async move { call(&other, ROOT, "POST", &uri, None, Some(&body)).await }
    };
    let first = commit("North").await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    let before = reruns(&provider, &exporter);
    let settled = commit("East").await;
    assert_eq!(settled.status, StatusCode::CREATED, "{}", settled.body);
    assert_eq!(
        reruns(&provider, &exporter),
        before,
        "a copy in force commits once"
    );
    let one_commit = recorded(&world, &settled.request_id()).await.len();

    world.policy = classify_the_encounter(&world).await;
    let again = commit("South").await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
    assert_eq!(
        reruns(&provider, &exporter),
        before + 1,
        "the CONTRIBUTION ran once more, and only once"
    );
    assert_eq!(
        recorded(&world, &again.request_id()).await.len(),
        one_commit,
        "the first run left no record"
    );
    let next = commit("West").await;
    assert_eq!(next.status, StatusCode::CREATED, "{}", next.body);
    assert_eq!(
        reruns(&provider, &exporter),
        before + 1,
        "the confirmed copy decides the next CONTRIBUTION at once"
    );
}
