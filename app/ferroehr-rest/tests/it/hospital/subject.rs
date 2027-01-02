// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about, to the staff of the hospital (#8277): the caller
//! who may read Eva's record reads her name with ITS-REST and AQL, without the
//! ADMIN role, and what holds of the whole record in a header of the answer that
//! opens it. Which caller gets which answer is the matrix's table; the header is
//! our own design.

use std::time::{Duration, Instant};

use ferroehr::ids::EhrId;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::BASE;
use crate::hospital::build::{composition, world};
use crate::hospital::care_by_contribution::openehr;
use crate::hospital::care_relationship::put_treating;
use crate::hospital::own_record::lookup;
use crate::hospital::world::{Answer, ENCOUNTER, PERSONS, World, call};

/// The answer `caller` gets at `route`, asking to treat.
async fn read(world: &World, caller: &str, route: &str) -> Answer {
    let purpose = Some("TREAT");
    call(&world.app, caller, "GET", route, purpose, None).await
}

/// The parties the request `request_id` recorded as disclosed, once one has
/// landed or ten seconds have passed.
async fn disclosed(world: &World, request_id: &str) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let parties: Vec<String> = sqlx::query_scalar(
            "SELECT resource_id FROM audit.audit_event \
             WHERE request_id = $1 AND resource_class = 'demographic' \
               AND resource_id IS NOT NULL",
        )
        .bind(request_id)
        .fetch_all(&world.pool)
        .await
        .expect("read the audit store");
        if !parties.is_empty() || Instant::now() >= deadline {
            return parties;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The `PERSON` whose id is `person`, as `caller` asks for it in AQL.
async fn person(world: &World, caller: &str, person: &str) -> Answer {
    let aql = format!("SELECT p FROM PERSON p WHERE p/uid/value LIKE '{person}::*'");
    let body = json!({ "q": aql });
    let route = format!("{BASE}/query/aql");
    call(
        &world.app,
        caller,
        "POST",
        &route,
        Some("TREAT"),
        Some(&body),
    )
    .await
}

/// Dr. Jansen holds the role of a clinician alone: the `EHR_STATUS` of the record
/// she opens names Eva, AQL answers Eva's `PERSON` with her name, and the log
/// names the `PERSON` disclosed.
#[tokio::test]
async fn a_clinician_reads_whose_record_she_opens() {
    let world = Box::pin(world()).await;
    let route = format!("{BASE}/ehr/{}/ehr_status", world.ehr);
    let status = read(&world, "jansen", &route).await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.body);
    let subject = status.json()["subject"]["external_ref"]["id"]["value"].clone();
    assert_eq!(subject, json!(world.eva), "{}", status.body);
    let eva = person(&world, "jansen", &world.eva).await;
    assert_eq!(eva.status, StatusCode::OK, "{}", eva.body);
    assert!(eva.body.contains("Eva Visser"), "{}", eva.body);
    assert_eq!(
        disclosed(&world, &eva.request_id()).await,
        vec![world.eva.clone()],
        "the read names the PERSON it disclosed"
    );
}

/// The records of the newest page an application asks for in AQL, each with the
/// subject it names.
const PAGE: &str = "SELECT e/ehr_id/value, e/ehr_status/subject/external_ref/id/value \
     FROM EHR e ORDER BY e/time_created/value DESC LIMIT 50";

/// AQL lists each record of the hospital, Eva's and the one Gina has as a patient,
/// to the callers who may read its `EHR_STATUS` and to nobody else (#8418). A caller
/// who may not is told of a record by neither its row nor its subject.
#[tokio::test]
async fn a_page_of_records_in_aql_holds_those_the_caller_reads() {
    let world = Box::pin(world()).await;
    let body = json!({ "q": PAGE });
    let records = [&world.other_ehr, &world.ehr];
    for (caller, purpose, readable) in [
        ("jansen", "TREAT", vec![&world.ehr]),
        ("devries", "TREAT", vec![&world.ehr]),
        ("smit", "TREAT", vec![&world.ehr]),
        ("bakker", "TREAT", vec![]),
        ("gina", "TREAT", vec![]),
        ("hans", "HOPERAT", records.to_vec()),
        ("root", "HOPERAT", records.to_vec()),
    ] {
        let mut read = Vec::new();
        for ehr in records {
            let status = format!("{BASE}/ehr/{ehr}/ehr_status");
            let single = call(&world.app, caller, "GET", &status, Some(purpose), None).await;
            if single.status == StatusCode::OK {
                read.push(ehr);
            }
        }
        assert_eq!(read, readable, "{caller} reads these one by one");
        let query = format!("{BASE}/query/aql");
        let page = call(
            &world.app,
            caller,
            "POST",
            &query,
            Some(purpose),
            Some(&body),
        )
        .await;
        assert_eq!(page.status, StatusCode::OK, "{caller}: {}", page.body);
        let expected: Vec<Value> = readable
            .into_iter()
            .map(|ehr| {
                let subject = if *ehr == world.ehr {
                    &world.eva
                } else {
                    &world.people["gina"].person
                };
                json!([ehr, subject])
            })
            .collect();
        assert_eq!(
            page.json()["rows"],
            json!(expected),
            "{caller}: {}",
            page.body
        );
    }
}

/// What an answer that opens a record tells of the whole of it.
fn notices(answer: &Answer) -> Option<String> {
    let value = answer.headers.get("ferroehr-notices")?;
    Some(value.to_str().expect("text").to_owned())
}

/// The two answers that open a record tell the same facts of it to each caller who
/// may read it, and a refused one learns of neither (#8224, #8421): that it is
/// archived, and that a merge of its patient was undone and waits for a person.
#[tokio::test]
async fn who_opens_the_record_is_told_what_holds_of_the_whole_of_it() {
    let world = Box::pin(world()).await;
    let ehr = [world.ehr.parse::<EhrId>().expect("the EHR's id")];
    let routes = [
        format!("{BASE}/ehr/{}", world.ehr),
        format!("{BASE}/ehr/{}/ehr_status", world.ehr),
        format!(
            "{BASE}/ehr?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
    ];
    for route in &routes {
        let opened = read(&world, "jansen", route).await;
        assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
        assert_eq!(notices(&opened), None, "{route}: nothing holds");
    }

    world.svc.archive_ehrs(&ehr).await.expect("archived");
    let undone = "undone-merge=2026-12-20T08:30:00Z";
    sqlx::query(
        "UPDATE clinical.ehr SET undone_merges = \
           jsonb_build_object($1::text, '2026-12-20T08:30:00Z', $2::text, '2026-12-21T08:30:00Z') \
         WHERE id = $3",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(ehr[0])
    .execute(&world.pool)
    .await
    .expect("two undone merges wait");
    let patient = format!("eva:{}", world.ehr);
    for route in &routes {
        let clinician = read(&world, "jansen", route).await;
        assert_eq!(clinician.status, StatusCode::OK, "{}", clinician.body);
        let told = notices(&clinician).expect("both facts are told");
        let (archived, merge) = told.split_once(", ").expect("two facts");
        let since = archived.strip_prefix("archived=").expect("the first one");
        since.parse::<jiff::Timestamp>().expect("an instant");
        assert_eq!(merge, undone, "the longest waiting one");
        let own = call(&world.app, &patient, "GET", route, None, None).await;
        assert_eq!(own.status, StatusCode::OK, "{}", own.body);
        assert_eq!(notices(&own), Some(told), "{route}");
        for caller in ["bakker", "gina"] {
            let refused = read(&world, caller, route).await;
            assert_ne!(refused.status, StatusCode::OK, "{caller}: {}", refused.body);
            assert_eq!(notices(&refused), None, "{caller} at {route}");
        }
    }

    world
        .svc
        .restore_archived_ehrs(&ehr)
        .await
        .expect("restored");
    let back = read(&world, "jansen", &routes[0]).await;
    assert_eq!(notices(&back).as_deref(), Some(undone));
}

/// Tells the clinical store that what Eva's record is to a question of the Patient
/// Identity Registry.
async fn in_doubt(world: &World, standing: &str) {
    sqlx::query(
        "INSERT INTO clinical.record_doubt (question, namespace, value, standing, since) \
         VALUES ($1, 'demographic', lower($2), $3, '2026-12-30T22:15:00Z')",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(&world.eva)
    .bind(standing)
    .execute(&world.pool)
    .await
    .expect("a question stands");
}

/// The day the question was asked, and nothing else of it.
const IN_DOUBT: &str = "record-in-doubt=2026-12-30";

/// Whoever may read the record learns that results may be missing, in an emergency as by a
/// relationship: a missing or wrong allergy does most harm there, and the word is a day and no
/// name (#8877, which replaces the rule of #8840 that left a justification out). One without a
/// relationship and one she restricts do not. The look-up by her number names her EHR to the
/// first of them all the same.
#[tokio::test]
async fn who_opens_the_record_is_told_that_another_one_is_in_doubt() {
    let world = Box::pin(world()).await;
    in_doubt(&world, "own").await;
    let patient = format!("eva:{}", world.ehr);
    for route in [
        format!("{BASE}/ehr/{}", world.ehr),
        format!("{BASE}/ehr/{}/ehr_status", world.ehr),
        lookup(&world.eva),
    ] {
        let clinician = read(&world, "jansen", &route).await;
        assert_eq!(clinician.status, StatusCode::OK, "{}", clinician.body);
        assert_eq!(notices(&clinician).as_deref(), Some(IN_DOUBT), "{route}");
        let own = call(&world.app, &patient, "GET", &route, None, None).await;
        assert_eq!(notices(&own).as_deref(), Some(IN_DOUBT), "{route}");
        for caller in ["bakker", "gina"] {
            let other = read(&world, caller, &route).await;
            assert_eq!(notices(&other), None, "{caller} at {route}");
        }
        let emergency = call(&world.app, "bakker", "GET", &route, Some("ETREAT"), None).await;
        assert_eq!(emergency.status, StatusCode::OK, "{}", emergency.body);
        assert_eq!(
            notices(&emergency).as_deref(),
            Some(IN_DOUBT),
            "{route}: an emergency"
        );
    }
}

/// A patient whose only record is the one in doubt has none that opens, and the `404`
/// says why to those who could read theirs (#8840).
#[tokio::test]
async fn who_asks_for_a_record_that_is_not_there_is_told_that_one_is_in_doubt() {
    let world = Box::pin(world()).await;
    let ehr = world.ehr.parse::<EhrId>().expect("the EHR's id");
    world.svc.admin_ehr_delete(ehr).await.expect("erased");
    let route = lookup(&world.eva);
    let nothing = read(&world, "jansen", &route).await;
    assert_eq!(nothing.status, StatusCode::NOT_FOUND, "{}", nothing.body);
    assert_eq!(notices(&nothing), None, "nothing is in doubt");

    in_doubt(&world, "own").await;
    for (caller, purpose, told) in [
        ("jansen", "TREAT", Some(IN_DOUBT)),
        ("bakker", "TREAT", None),
        ("bakker", "ETREAT", Some(IN_DOUBT)),
    ] {
        let missing = call(&world.app, caller, "GET", &route, Some(purpose), None).await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
        assert_eq!(notices(&missing).as_deref(), told, "{caller}");
    }
}

/// Whoever writes into the record is told as whoever opens it is, by a COMPOSITION route
/// as by a CONTRIBUTION (#8840).
#[tokio::test]
async fn who_writes_into_a_record_in_doubt_is_told() {
    let world = Box::pin(world()).await;
    in_doubt(&world, "kept").await;
    let route = format!("{BASE}/ehr/{}/composition", world.ehr);
    let body = composition(ENCOUNTER, "Follow-up encounter", "Dr. Anna Jansen");
    let treat = Some("TREAT");
    let created = call(&world.app, "jansen", "POST", &route, treat, Some(&body)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(notices(&created).as_deref(), Some(IN_DOUBT));

    let version = created.etag();
    let object = version.split("::").next().expect("the object's id");
    let one = format!("{route}/{object}");
    let changed = composition(ENCOUNTER, "Follow-up encounter, amended", "Dr. Anna Jansen");
    let updated = put_treating(&world, "jansen", &one, &version, &changed).await;
    assert!(updated.status.is_success(), "{}", updated.body);
    assert_eq!(notices(&updated).as_deref(), Some(IN_DOUBT));

    let audit = json!({
        "change_type": openehr("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "identifiers": [
            { "_type": "DV_IDENTIFIER", "issuer": PERSONS, "id": "jansen" }] }
    });
    let set = json!({ "audit": audit, "versions": [{
        "data": body, "commit_audit": audit,
        "lifecycle_state": openehr("532", "complete") }] });
    let route = format!("{BASE}/ehr/{}/contribution", world.ehr);
    let committed = call(&world.app, "jansen", "POST", &route, treat, Some(&set)).await;
    assert_eq!(committed.status, StatusCode::CREATED, "{}", committed.body);
    assert_eq!(notices(&committed).as_deref(), Some(IN_DOUBT));
}

#[tokio::test]
async fn a_new_document_for_a_record_that_opens_for_nobody_is_refused() {
    let world = Box::pin(world()).await;
    in_doubt(&world, "closed").await;
    let route = format!("{BASE}/ehr/{}/composition", world.ehr);
    let body = composition(ENCOUNTER, "Follow-up encounter", "Dr. Anna Jansen");
    let refused = call(
        &world.app,
        "jansen",
        "POST",
        &route,
        Some("TREAT"),
        Some(&body),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert!(
        refused
            .body
            .contains("nobody knows yet which of two patients"),
        "{}",
        refused.body
    );
}
