// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access records of the parties a read served beside the one it
//! read from the audit store (#7240): a team's
//! `reverse_relationships` serves the source of the membership that names it
//! and reveals the subject of each care relationship under it, its
//! `relationships` shows the relationship stored beside it (#7190), and each
//! of them is recorded once, a subject without an EHR included (#7232).
//! Several are the members of the request's one access-log entry, and one
//! alone gets the record a read of it by id writes. One record per subject
//! follows IHE BALP 1.1.4 §1:52.4.1.6 and EHDS Annex
//! II 3.2 (b) and (c); the reverse relationships are ITS-REST Release-1.1.0,
//! and the care relationships the draft access control package.
//!
//! An AQL query over the demographic model serves parties too, and records
//! them the same way. No openEHR spec governs AQL over a demographic
//! repository: our own design.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ferroehr::config::profile::SpecProfile;
use ferroehr::system_log::sender::start;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{self, BASE, FHIR};
use crate::hospital::build::{audit, world};
use crate::hospital::care_relationship::entries_of;
use crate::hospital::world::{
    Answer, PATIENTS, World, call, care, day, relate, replica, router, vo_of,
};

/// The parties the request `request_id` recorded as served, sorted, once
/// `expected` many have landed or ten seconds have passed: the ones a system
/// record names and the members of the request's access-log entry, each as
/// often as it is recorded.
async fn served_parties(world: &World, request_id: &str, expected: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut parties: Vec<String> = sqlx::query_scalar(
            "SELECT resource_id FROM audit.audit_event \
             WHERE request_id = $1 AND resource_class = 'demographic' \
               AND resource_id IS NOT NULL \
             UNION ALL \
             SELECT m.party_id::text FROM audit.access_log_member m \
               JOIN audit.access_log_entry e ON e.id = m.entry_id \
             WHERE e.request_id = $1 AND m.party_id IS NOT NULL",
        )
        .bind(request_id)
        .fetch_all(&world.pool)
        .await
        .expect("read the audit store");
        if parties.len() >= expected || Instant::now() >= deadline {
            parties.sort();
            return parties;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A standard read of Cardiology lists Dr. Jansen's membership, Eva's ward
/// stay and a care relationship of Noor, who has no EHR, and shows the team's
/// own membership of the hospital. The ADT system, which writes the hospital's
/// care relationships, reads them all, and the read's one entry names the
/// version of the team the request addressed and has three members: the
/// container of the team's own membership, Dr. Jansen as the source of the
/// membership that names the team, and Noor by her `PERSON`. Eva has an EHR
/// and is recorded by it, so no member names her.
#[tokio::test]
async fn a_read_records_each_source_and_each_subject_without_an_ehr() {
    let world = Box::pin(world()).await;
    let noor = common::shipped_patient(&world.svc, (PATIENTS, "noor-login"), "Noor Bos").await;
    let team = &world.teams["Cardiology"];
    let created = relate(&world, &care("ATND", &noor, team, (&day(0), None))).await;
    let mut stable = world.config.clone();
    stable.spec_profile = SpecProfile::Stable;
    let (sender, _drain) = start(audit(), None, world.pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(replica(&stable, &world.pool, Some(sender)).await);
    let listed = call(
        &router(&stable, &svc).await,
        "client:adt",
        "GET",
        &format!("{BASE}/demographic/group/{team}"),
        Some("TREAT"),
        None,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert!(
        listed.body.contains(&vo_of(&created)),
        "Noor's care relationship is listed"
    );
    let body = listed.json();
    let shown = body["relationships"].as_array().expect("relationships");
    assert_eq!(shown.len(), 1, "one relationship starts at the team");
    assert_eq!(shown[0]["source"]["id"]["value"], json!(team));
    assert_eq!(shown[0]["target"]["type"], json!("ORGANISATION"));
    let membership = shown[0]["uid"]["value"].as_str().expect("a uid");
    let mut expected = vec![
        vo_of(membership),
        world.people["jansen"].person.clone(),
        noor,
    ];
    expected.sort();
    assert_eq!(
        served_parties(&world, &listed.request_id(), expected.len()).await,
        expected,
        "one member each for the team's own membership, the source of the membership that \
         names it and the subject without an EHR"
    );
    let entries: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT e.resource_id, count(*) FROM audit.access_log_entry e \
           JOIN audit.access_log_member m ON m.entry_id = e.id \
          WHERE e.request_id = $1 AND m.party_id IS NOT NULL GROUP BY e.id, e.resource_id",
    )
    .bind(listed.request_id())
    .fetch_all(&world.pool)
    .await
    .expect("read the access log");
    assert_eq!(
        entries,
        vec![(Some(listed.etag()), 3)],
        "one entry for the read, which names the addressed team"
    );
}

/// How many access-log entries the request `request_id` wrote, and how many
/// members that name a party they have.
async fn entries_and_members(world: &World, request_id: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(DISTINCT e.id), count(m.party_id) FROM audit.access_log_entry e \
           LEFT JOIN audit.access_log_member m ON m.entry_id = e.id \
          WHERE e.request_id = $1",
    )
    .bind(request_id)
    .fetch_one(&world.pool)
    .await
    .expect("read the access log")
}

/// What the record of the request `request_id` says of the parties or EHRs it
/// does not name, from the system log or the access log, whichever holds it,
/// once it has landed.
async fn said_of_the_unnamed(world: &World, request_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        // NOTE: a record that is no classified access renders no request id, so the search index
        // of the access log names the request.
        let said: Option<Value> = sqlx::query_scalar(
            "SELECT t.summary FROM audit.access_trail t \
               LEFT JOIN audit.access_log_search() s \
                 ON t.chain = 'access_log' AND s.chain_seq = t.chain_seq \
              WHERE coalesce(s.request_id, t.request_id) = $1 AND t.summary IS NOT NULL",
        )
        .bind(request_id)
        .fetch_optional(&world.pool)
        .await
        .expect("read both logs");
        if let Some(said) = said {
            return said;
        }
        assert!(
            Instant::now() < deadline,
            "no record of {request_id} says whom it does not name"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The answer of the AQL query `aql` to `caller`, which must be `200`.
async fn query(world: &World, caller: &str, aql: &str) -> Answer {
    let answer = call(
        &world.app,
        caller,
        "POST",
        &format!("{BASE}/query/aql"),
        Some("TREAT"),
        Some(&json!({ "q": aql })),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{aql}: {}", answer.body);
    answer
}

/// A query that answers two persons, Eva with an EHR and Frank without,
/// writes one record for each by the `PERSON`, as a read of each by id does,
/// whatever it shows of them, and so does the count of them.
#[tokio::test]
async fn a_person_query_records_each_person_it_served_once() {
    let world = Box::pin(world()).await;
    let frank = world.people["frank"].person.clone();
    let mut expected = vec![world.eva.clone(), frank.clone()];
    expected.sort();
    for shown in ["p", "p/name/value", "COUNT(p/uid/value)"] {
        let aql = format!(
            "SELECT {shown} FROM PERSON p WHERE p/uid/value LIKE '{}::*' \
             OR p/uid/value LIKE '{frank}::*'",
            world.eva
        );
        let answer = query(&world, "root", &aql).await;
        assert_eq!(
            served_parties(&world, &answer.request_id(), expected.len()).await,
            expected,
            "one record per person of `SELECT {shown}`"
        );
        assert_eq!(
            entries_and_members(&world, &answer.request_id()).await,
            (1, 2),
            "one entry for `SELECT {shown}`, which has both as its members"
        );
    }

    let read = call(
        &world.app,
        "root",
        "GET",
        &format!("{BASE}/demographic/person/{frank}"),
        Some("TREAT"),
        None,
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let by_id = served_parties(&world, &read.request_id(), 1).await;
    assert!(
        by_id.iter().any(|id| id.starts_with(&frank)),
        "the read by id names the same person: {by_id:?}"
    );

    let alone = query(
        &world,
        "root",
        &format!("SELECT p FROM PERSON p WHERE p/uid/value LIKE '{frank}::*'"),
    )
    .await;
    assert_eq!(
        served_parties(&world, &alone.request_id(), 1).await,
        vec![frank],
        "a query that served one person records them as a read by id does"
    );
    assert_eq!(
        entries_and_members(&world, &alone.request_id()).await,
        (0, 0),
        "with no entry"
    );
}

/// Noor, who has no EHR, reads in her own login which queries served her: the
/// one that served her beside Eva, in the subject view and with nothing of
/// Eva. The ITI-81 search by patient answers the same access, and each
/// `AuditEvent` names its own patient alone.
#[tokio::test]
async fn a_person_without_an_ehr_reads_who_queried_them() {
    let world = Box::pin(world()).await;
    let noor = common::shipped_patient(&world.svc, (PATIENTS, "noor-login"), "Noor Bos").await;
    let aql = format!(
        "SELECT p FROM PERSON p WHERE p/uid/value LIKE '{}::*' OR p/uid/value LIKE '{noor}::*'",
        world.eva
    );
    let answer = query(&world, "root", &aql).await;
    served_parties(&world, &answer.request_id(), 2).await;

    let own = query(&world, "noor:", "SELECT l FROM ACCESS_LOG_ENTRY l").await;
    let result = own.json();
    let rows = result["rows"].as_array().expect("the rows");
    assert_eq!(rows.len(), 1, "the one access to her data: {}", own.body);
    let entry = &rows[0][0];
    assert_eq!(entry["items"][0]["rm_type"], json!("PERSON"), "{entry}");
    assert_eq!(entry["items"][0]["object"]["id"]["value"], json!(noor));
    assert!(entry.get("channel").is_none(), "the subject view: {entry}");
    assert!(
        !own.body.contains(&world.eva),
        "the other person is not named: {}",
        own.body
    );
    // NOTE: SMART on openEHR master08 §Resource Scopes, a `patient/` grant reaches a record
    // through the launch context alone.
    let unnamed = call(
        &world.app,
        "eva:",
        "POST",
        &format!("{BASE}/query/aql"),
        Some("TREAT"),
        Some(&json!({ "q": "SELECT l FROM ACCESS_LOG_ENTRY l" })),
    )
    .await;
    assert_eq!(
        unnamed.status,
        StatusCode::FORBIDDEN,
        "Eva has a record and her app names none: {}",
        unnamed.body
    );

    for aql in ["SELECT p FROM PERSON p", "SELECT e/ehr_id/value FROM EHR e"] {
        let refused = call(
            &world.app,
            "noor:",
            "POST",
            &format!("{BASE}/query/aql"),
            Some("TREAT"),
            Some(&json!({ "q": aql })),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
        assert_eq!(
            refused.json()["refusal"],
            json!("refused-not-subject"),
            "she queries the access log alone: {}",
            refused.body
        );
    }

    for (person, other) in [(&noor, &world.eva), (&world.eva, &noor)] {
        // NOTE: a record that is no classified access renders no request id, so the entry's member
        // that names the person says which AuditEvent is the query's.
        let member: String = sqlx::query_scalar(
            "SELECT 'access-log-' || m.id FROM audit.access_log_member m \
               JOIN audit.access_log_entry e ON e.id = m.entry_id \
              WHERE e.request_id = $1 AND m.party_id::text = $2",
        )
        .bind(answer.request_id())
        .bind(person)
        .fetch_one(&world.pool)
        .await
        .expect("the one member that names the person");
        let found = call(
            &world.app,
            "root",
            "GET",
            &format!("{FHIR}/AuditEvent?date=ge2020-01-01&patient={person}"),
            None,
            None,
        )
        .await;
        assert_eq!(found.status, StatusCode::OK, "{}", found.body);
        let bundle = found.json();
        let served: Vec<&Value> = bundle["entry"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry["resource"]["id"] == json!(member))
            .collect();
        assert_eq!(
            served.len(),
            1,
            "one AuditEvent of the query: {}",
            found.body
        );
        let event = served[0].to_string();
        assert!(
            event.contains(person.as_str()),
            "it names the person: {event}"
        );
        assert!(!event.contains(other.as_str()), "and nobody else: {event}");
    }
}

/// A care relationship an AQL query serves is recorded once, by its subject:
/// by the EHR for Eva and by the `PERSON` for Noor, who has none, and never
/// a second time by the relationship's own container.
#[tokio::test]
async fn a_queried_care_relationship_is_recorded_once_by_its_subject() {
    let world = Box::pin(world()).await;
    let noor = common::shipped_patient(&world.svc, (PATIENTS, "noor-login"), "Noor Bos").await;
    let team = &world.teams["Cardiology"];
    relate(&world, &care("ATND", &noor, team, (&day(0), None))).await;
    let of = |person: &str| {
        format!("SELECT r/uid/value FROM PARTY_RELATIONSHIP r WHERE r/source/id/value = '{person}'")
    };

    let answer = query(&world, "root", &of(&noor)).await;
    let rows: Value = answer.json();
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(1), "{rows}");
    assert_eq!(
        served_parties(&world, &answer.request_id(), 1).await,
        vec![noor],
        "the subject alone, never the relationship beside it"
    );

    let answer = query(&world, "jansen", &of(&world.eva)).await;
    assert!(
        answer.json()["rows"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "Dr. Jansen reads Eva's care: {}",
        answer.body
    );
    assert_eq!(
        entries_of(&world, &answer.request_id()).await,
        vec![world.ehr.clone()],
        "one entry for Eva's EHR"
    );
    assert!(
        served_parties(&world, &answer.request_id(), 0)
            .await
            .is_empty(),
        "and no second record by the PERSON or the relationship"
    );
}

/// A stored query names the parties it served as the same text sent does, and
/// so does a `SELECT DISTINCT` of their `uid`. One that selects no id cannot, over
/// parties or EHRs: it is answered and its record says so.
#[tokio::test]
async fn a_stored_query_names_its_parties_and_a_distinct_one_says_it_cannot() {
    let world = Box::pin(world()).await;
    let frank = world.people["frank"].person.clone();
    let of_two = format!(
        "FROM PERSON p WHERE p/uid/value LIKE '{}::*' OR p/uid/value LIKE '{frank}::*'",
        world.eva
    );
    let stored = format!("{BASE}/definition/query/org.sint-example::people/1.0.0");
    let (status, _, body) = crate::hospital::world::served(
        &world.app,
        common::req("PUT", stored)
            .auth(crate::hospital::world::credential("root"))
            .header(http::header::CONTENT_TYPE, "text/plain")
            .body(format!("SELECT p/name/value AS who {of_two}"))
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the stored query: {body}");
    let answer = call(
        &world.app,
        "root",
        "POST",
        &format!("{BASE}/query/org.sint-example::people"),
        Some("TREAT"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.json()["rows"].as_array().map(Vec::len), Some(2));
    let mut expected = vec![world.eva.clone(), frank];
    expected.sort();
    assert_eq!(
        served_parties(&world, &answer.request_id(), 2).await,
        expected
    );

    let distinct = query(
        &world,
        "root",
        &format!("SELECT DISTINCT p/uid/value {of_two}"),
    )
    .await;
    assert_eq!(distinct.json()["rows"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        served_parties(&world, &distinct.request_id(), 2).await,
        expected,
        "the uid each row shows names its party"
    );

    for (caller, aql, unnamed) in [
        (
            "root",
            format!("SELECT DISTINCT p/name/value {of_two}"),
            "parties_unnamed",
        ),
        (
            "jansen",
            "SELECT DISTINCT e/ehr_status/is_queryable FROM EHR e".to_owned(),
            "ehrs_unnamed",
        ),
    ] {
        let distinct = query(&world, caller, &aql).await;
        let answered = distinct.json()["rows"].as_array().map_or(0, Vec::len);
        assert!(answered > 0, "{aql}: {}", distinct.body);
        let said = said_of_the_unnamed(&world, &distinct.request_id()).await;
        let mut expected = json!({ "count": answered, "ehr_ids": [] });
        expected[unnamed] = json!(true);
        assert_eq!(said, expected, "{aql}");
    }
}
