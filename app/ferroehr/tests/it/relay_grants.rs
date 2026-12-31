// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a relay grant may name as the professional who acted (#8589), over a
//! real PostgreSQL.
//!
//! EHDS Art. 13(4) asks the record to identify the health professional who
//! carried out a registration, so a relayed act names one of an issuer the grant
//! lists. No openEHR spec governs the grants: our own design. Every name and
//! number is invented.

use ferroehr::party_binding::grants::live::relays::{RelayGrantsHealth, UnlistedRelay};
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::versioning::notice::Notice;
use ferrohealth_health::registry::HealthIndicator as _;
use serde_json::{Value, json};

use crate::committer_binding::service;
use crate::system_callers::{commit, example, granted, party, unprocessable, vital_signs};
use crate::system_grants::{PROFESSIONALS, system};

/// The issuer under which a sender names itself.
const SENDERS: &str = "urn:example:devices";

/// The page that gives an operator the query for the issuers.
const UPGRADES: &str = include_str!("../../../../website/book/src/upgrades.md");

/// The queries the page marks as `relay-issuers`.
fn issuer_queries() -> Vec<&'static str> {
    UPGRADES
        .split("<!-- relay-issuers -->")
        .skip(1)
        .filter_map(|rest| rest.split("```").nth(1)?.trim().strip_prefix("text"))
        .collect()
}

#[tokio::test]
async fn a_sender_is_no_professional_under_a_relay_grant_alone() {
    let (db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab", &template, &["relay"]).await;
    let mut act = vital_signs(&example, party("LAB", SENDERS, "LAB"), "ward-7");
    act["composer"]["identifiers"][0]["type"] = json!("device");
    let stored = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM clinical.version WHERE ehr_id = $1")
            .bind(ehr.0)
            .fetch_one(&db.pool())
            .await
            .expect("the versions")
    };
    let before = stored().await;
    unprocessable(
        commit(&svc, ehr, Some(&lab), &act).await,
        "COMPOSITION.composer",
    );
    assert_eq!(stored().await, before, "nothing is stored");
    // The professional who performed the act makes the same document one.
    act["context"]["participations"] = json!([{ "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "performer" },
        "performer": party("Dr B", PROFESSIONALS, "hp-2") }]);
    let committed = commit(&svc, ehr, Some(&lab), &act)
        .await
        .expect("a performer of a listed issuer");
    assert_eq!(committed.notices.professional_not_judged, 0);
}

#[tokio::test]
async fn a_grant_from_before_the_list_goes_on_and_says_so() {
    let (db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    granted(&svc, "lab", &template, &["relay"]).await;
    let health = RelayGrantsHealth::new(std::sync::Arc::clone(svc.grants()));
    assert_eq!(svc.grants().unlisted_relays(jiff::Timestamp::now()), []);
    assert!(!format!("{:?}", health.check().await).contains("relay grants that list"));

    // The grant as a release before the list stored it.
    let role: uuid::Uuid = sqlx::query_scalar(
        "UPDATE party.binding_capability SET credentials = jsonb_set(credentials, '{items}', \
             (SELECT jsonb_agg(i) FROM jsonb_array_elements(credentials->'items') AS i \
              WHERE i->'name'->'defining_code'->>'code_string' \
                    IS DISTINCT FROM 'professional_identifier_issuer')) \
         WHERE operation = 'commit_composition' RETURNING role_id",
    )
    .fetch_one(&db.pool())
    .await
    .expect("one grant");
    // A server that starts on that store.
    let svc = crate::fixtures::service_on(&db);
    let lab = system(&svc, "lab").await;
    let act = vital_signs(&example, party("LAB", SENDERS, "LAB"), "ward-7");
    let committed = commit(&svc, ehr, Some(&lab), &act)
        .await
        .expect("the relay goes on");
    assert_eq!(committed.notices.professional_not_judged, 1);
    let uid = committed.version_uid().parse().expect("a version uid");
    let (notices, _) = svc
        .composition_notices(ehr, uid)
        .await
        .expect("the notices of the version");
    assert_eq!(notices, [Notice::ProfessionalNotJudged { counted: true }]);

    assert_eq!(
        svc.grants().unlisted_relays(jiff::Timestamp::now()),
        [UnlistedRelay {
            role,
            client_id: "lab".to_owned()
        }]
    );
    let health = RelayGrantsHealth::new(std::sync::Arc::clone(svc.grants()));
    let told = format!("{:?}", health.check().await);
    assert!(
        told.contains("no professional_identifier_issuer: 1;"),
        "{told}"
    );
    // Anyone may read the health document.
    assert!(!told.contains(&role.to_string()), "{told}");
}

#[tokio::test]
async fn the_page_finds_the_issuers_a_relay_stored() {
    let (_db, svc, ehr) = service().await;
    let (example, template) = example(&svc).await;
    let lab = granted(&svc, "lab-relay", &template, &["relay"]).await;
    let other = granted(&svc, "other", &template, &["device", "relay"]).await;
    let composed = vital_signs(&example, party("Dr A", PROFESSIONALS, "hp-1"), "ward-7");
    let mut performed = composed.clone();
    performed["composer"] = party("LAB", SENDERS, "LAB");
    performed["context"]["participations"] = json!([{ "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "performer" },
        "performer": party("Dr B", PROFESSIONALS, "hp-2") }]);
    for (caller, act) in [(&lab, &composed), (&lab, &performed), (&other, &composed)] {
        commit(&svc, ehr, Some(caller), act)
            .await
            .expect("a relayed act");
    }
    let queries = issuer_queries();
    let mut found = Vec::new();
    for aql in &queries {
        assert!(aql.contains("'lab-relay'"), "{aql}");
        let answer = svc
            .execute_aql(aql, None, &AqlQueryRequest::default())
            .await
            .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
            .result_set
            .to_value()
            .expect("a result set");
        let mut rows: Vec<String> = answer["rows"]
            .as_array()
            .expect("the rows")
            .iter()
            .filter_map(|row| row.get(0).and_then(Value::as_str))
            .map(str::to_owned)
            .collect();
        rows.sort();
        found.push(rows);
    }
    assert_eq!(
        found,
        [
            vec![SENDERS.to_owned(), PROFESSIONALS.to_owned()],
            vec![PROFESSIONALS.to_owned()]
        ]
    );
}
