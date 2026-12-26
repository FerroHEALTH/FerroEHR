// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads of a care relationship at the wire (#6076): with AQL, in the
//! `relationships` of its subject and by its uid, each decided per subject it
//! reveals and logged once per subject, and what the writes of
//! `/demographic/party_relationship` tell (draft access control package,
//! ITS-REST Resources, Care Relationships; GDPR Art 4(15), Art 9). No openEHR
//! spec governs who reads or writes one: our own design over the draft
//! package.

use std::time::{Duration, Instant};

use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{BASE, EXT};
use crate::hospital::build::world;
use crate::hospital::world::{
    Answer, ROOT, World, call, call_matching, capability, care, client, coded_in, day, party_ref,
    relate, vo_of,
};

/// A care relationship of Eva in the role `role`, from today, naming Dr.
/// Jansen's `PERSON` directly.
pub(super) fn direct(world: &World, role: &str) -> Value {
    let mut body = care(
        role,
        &world.eva,
        &world.teams["Cardiology"],
        (&day(0), None),
    );
    body["target"] = party_ref("PERSON", &world.people["jansen"].person);
    body
}

/// The `care_role` code of the relationship `body`.
pub(super) fn role_of(body: &Value) -> Value {
    body["details"]["items"][0]["value"]["defining_code"]["code_string"].clone()
}

/// The containers of the relationships the first column of a `RESULT_SET`
/// names, sorted.
fn containers(answer: &Answer) -> Vec<String> {
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let mut ids: Vec<String> = answer.json()["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("rows: {}", answer.body))
        .iter()
        .map(|row| vo_of(row[0].as_str().expect("a uid")))
        .collect();
    ids.sort();
    ids
}

/// The containers of Eva's three ward stays, sorted.
fn stays(world: &World) -> Vec<String> {
    let mut ids: Vec<String> = world.stays.values().map(|(id, _)| id.clone()).collect();
    ids.sort();
    ids
}

/// The access-log entries the request `request_id` wrote, by EHR id, once
/// a marker request made after it has landed.
pub(super) async fn entries_of(world: &World, request_id: &str) -> Vec<String> {
    let marker = call(
        &world.app,
        "root",
        "GET",
        &format!("{BASE}/ehr/{}", world.other_ehr),
        Some("HOPERAT"),
        None,
    )
    .await
    .request_id();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let rows: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT s.request_id, r.ehr_id::text FROM audit.access_log_record r \
             JOIN audit.access_log_search() s ON s.chain_seq = r.chain_seq \
             WHERE r.record_type = 'ACCESS_LOG_ENTRY' ORDER BY r.chain_seq",
        )
        .fetch_all(&world.pool)
        .await
        .expect("read the access log");
        if rows
            .iter()
            .any(|(id, _)| id.as_deref() == Some(marker.as_str()))
        {
            return rows
                .into_iter()
                .filter(|(id, _)| id.as_deref() == Some(request_id))
                .filter_map(|(_, ehr)| ehr)
                .collect();
        }
        assert!(Instant::now() < deadline, "the marker access never landed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `GET` of `uri` as `caller`, declaring treatment.
pub(super) async fn read(world: &World, caller: &str, uri: &str) -> Answer {
    call(&world.app, caller, "GET", uri, Some("TREAT"), None).await
}

#[tokio::test]
async fn a_relationship_is_revealed_only_to_who_may_read_the_record_and_logged_per_subject() {
    let world = Box::pin(world()).await;
    let id = vo_of(&relate(&world, &direct(&world, "ATND")).await);
    let mut all = stays(&world);
    all.push(id);
    all.sort();
    let of_eva = format!(
        "SELECT r/uid/value, r FROM PARTY_RELATIONSHIP r \
         WHERE r/source/id/value = '{}' \
         AND r/name/defining_code/code_string = 'under_care_of'",
        world.eva
    );

    // Dr. Jansen treats Eva in Cardiology and reads her record.
    let admitted = query_as(&world, "jansen", &of_eva).await;
    assert_eq!(containers(&admitted), all);
    assert_eq!(
        entries_of(&world, &admitted.request_id()).await,
        vec![world.ehr.clone()],
        "one entry for the one subject revealed"
    );

    // Dr. Bakker has no relationship to Eva and may not read her record.
    let refused = query_as(&world, "bakker", &of_eva).await;
    assert_eq!(containers(&refused), Vec::<String>::new(), "left out");
    assert_eq!(
        entries_of(&world, &refused.request_id()).await,
        Vec::<String>::new()
    );

    // The ADT system writes the hospital's relationships, so it reads them
    // without reading the record, and each read is still logged.
    let eva = format!("{BASE}/demographic/person/{}", world.eva);
    let writer = read(&world, "client:adt", &eva).await;
    assert_eq!(shown(&writer), all);
    assert!(
        entries_of(&world, &writer.request_id())
            .await
            .contains(&world.ehr),
        "the revealed subject is logged"
    );
}

/// The relationships that reach a carer are those whose target is their
/// `PERSON`, a role they perform or a team they are a member of.
#[tokio::test]
async fn aql_finds_the_relationships_that_reach_a_carer() {
    let world = Box::pin(world()).await;
    let id = vo_of(&relate(&world, &direct(&world, "ATND")).await);
    let cardiology = world.stays["Cardiology"].0.clone();
    let mut both = vec![id.clone(), cardiology.clone()];
    both.sort();
    let (jansen, team) = (&world.people["jansen"].person, &world.teams["Cardiology"]);
    for (reached, expected) in [
        (format!("matches {{'{jansen}'}}"), vec![id]),
        (format!("matches {{'{team}'}}"), vec![cardiology]),
        (format!("matches {{'{jansen}', '{team}'}}"), both),
    ] {
        let found = query_as(
            &world,
            "jansen",
            &format!(
                "SELECT r/uid/value FROM PARTY_RELATIONSHIP r \
                 WHERE r/target/id/value {reached} \
                 AND r/name/defining_code/code_string = 'under_care_of'"
            ),
        )
        .await;
        assert_eq!(containers(&found), expected, "{reached}");
        assert_eq!(
            entries_of(&world, &found.request_id()).await,
            vec![world.ehr.clone()],
            "one entry per subject, whatever the relationships revealed of it"
        );
    }
}

/// The containers of the relationships the party `answer` shows, sorted.
fn shown(answer: &Answer) -> Vec<String> {
    let mut ids: Vec<String> = answer
        .json()
        .get("relationships")
        .and_then(Value::as_array)
        .map_or_default(|list| {
            list.iter()
                .filter_map(|body| body["uid"]["value"].as_str())
                .map(vo_of)
                .collect()
        });
    ids.sort();
    ids
}

#[tokio::test]
async fn a_party_read_shows_a_care_relationship_only_to_who_may_read_it() {
    let world = Box::pin(world()).await;
    let eva = format!("{BASE}/demographic/person/{}", world.eva);

    // The ADT system writes the hospital's relationships, so Eva's PERSON
    // shows her stays to it, each logged by her record (#7190).
    let writer = read(&world, "client:adt", &eva).await;
    assert_eq!(writer.status, StatusCode::OK, "{}", writer.body);
    assert_eq!(shown(&writer), stays(&world), "{}", writer.body);
    assert!(
        entries_of(&world, &writer.request_id())
            .await
            .contains(&world.ehr),
        "the revealed subject is logged"
    );

    // A registry client reads parties but not Eva's record, so no care
    // relationship of hers reaches it through her PERSON.
    client(
        &world.app,
        ROOT,
        ("registry", None),
        &[capability("access_demographic", &[])],
    )
    .await;
    let registry = read(&world, "client:registry", &eva).await;
    assert_eq!(registry.status, StatusCode::OK, "{}", registry.body);
    let leaked: Vec<String> = shown(&registry)
        .into_iter()
        .filter(|id| stays(&world).contains(id))
        .collect();
    assert!(leaked.is_empty(), "{}", registry.body);
    assert!(
        !registry.body.contains("under_care_of"),
        "no care relationship is shown: {}",
        registry.body
    );
}

/// The `OBJECT_VERSION_ID`s of the relationships the party `answer` shows,
/// sorted.
fn shown_versions(answer: &Answer) -> Vec<String> {
    let mut ids: Vec<String> = answer
        .json()
        .get("relationships")
        .and_then(Value::as_array)
        .map_or_default(|list| {
            list.iter()
                .filter_map(|body| body["uid"]["value"].as_str())
                .map(str::to_owned)
                .collect()
        });
    ids.sort();
    ids
}

#[tokio::test]
async fn a_party_read_put_back_commits_and_versions_no_relationship() {
    let world = Box::pin(world()).await;
    let eva = format!("{BASE}/demographic/person/{}", world.eva);

    // The administrator reads Eva's PERSON, which shows her stays (#7190),
    // adds the pseudonym her record is filed under and puts it back, as the
    // hospital deployment probe does: the update commits (#7191) and no
    // relationship gets a new version.
    let before = read(&world, ROOT, &eva).await;
    assert_eq!(before.status, StatusCode::OK, "{}", before.body);
    let held = shown_versions(&before);
    assert_eq!(shown(&before), stays(&world), "{}", before.body);
    let mut body = before.json();
    let version = body["uid"]["value"]
        .as_str()
        .expect("the version uid")
        .to_owned();
    body.as_object_mut().expect("a PERSON").remove("uid");
    let pseudonym = json!({ "_type": "ELEMENT", "archetype_node_id": "id36",
        "name": coded_in("openehr_access", "record_subject"),
        "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.7.1",
                   "id": "pseudonym-eva", "type": "PI" } });
    if body.get("details").is_none() {
        body["details"] = json!({ "_type": "ITEM_TREE", "archetype_node_id": "at0009",
            "name": { "_type": "DV_TEXT", "value": "details" } });
    }
    let items = &mut body["details"]["items"];
    if !items.is_array() {
        *items = json!([]);
    }
    items
        .as_array_mut()
        .expect("the details items")
        .push(pseudonym);
    let put = call_matching(
        &world.app,
        ROOT,
        ("PUT", &format!("{BASE}/demographic/person/{version}")),
        &version,
        &body,
    )
    .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.body);
    let after = read(&world, ROOT, &eva).await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.body);
    assert_eq!(
        shown_versions(&after),
        held,
        "no relationship is versioned again: {}",
        after.body
    );
    assert!(after.body.contains("pseudonym-eva"), "{}", after.body);
}

#[tokio::test]
async fn every_path_to_a_care_relationship_is_decided_and_logged_per_subject() {
    let world = Box::pin(world()).await;
    let first = relate(&world, &direct(&world, "ATND")).await;
    let id = vo_of(&first);
    let versioned = format!("{EXT}/demographic/versioned_party_relationship/{id}");
    let later = (jiff::Timestamp::now() + jiff::SignedDuration::from_secs(3600)).to_string();
    // Each read is named by its route alone, so no assertion message carries an id.
    let reads = [
        (
            "the current version",
            format!("{EXT}/demographic/party_relationship/{id}"),
        ),
        (
            "a version by its uid",
            format!("{EXT}/demographic/party_relationship/{first}"),
        ),
        (
            "a version at a time",
            format!("{EXT}/demographic/party_relationship/{id}?version_at_time={later}"),
        ),
        ("the versioned object", versioned.clone()),
        (
            "the revision history",
            format!("{versioned}/revision_history"),
        ),
        ("one version", format!("{versioned}/version/{first}")),
    ];

    // Dr. Bakker may not read Eva's record, so no path reveals the relationship.
    for (route, uri) in &reads {
        let answer = read(&world, "bakker", uri).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{route}");
        assert!(
            !answer.body.contains("ATND") && !answer.body.contains(&world.eva),
            "{route} reveals nothing of the relationship"
        );
    }
    let queried = query_relationships(&world, "bakker").await;
    assert_eq!(queried.status, StatusCode::OK, "{}", queried.body);
    assert!(
        !queried.body.contains(&id) && !queried.body.contains(&world.eva),
        "AQL serves no care relationship of Eva: {}",
        queried.body
    );
    let reverse = format!(
        "SELECT r/uid/value, r/source/id/value FROM PARTY_RELATIONSHIP r \
         WHERE r/target/id/value = '{}'",
        world.people["jansen"].person
    );
    let listed = query_as(&world, "bakker", &reverse).await;
    assert_eq!(listed.json()["rows"], json!([]), "{}", listed.body);

    // Dr. Jansen treats Eva and reads each, with one entry for her record.
    for (route, uri) in &reads {
        let answer = read(&world, "jansen", uri).await;
        assert_eq!(answer.status, StatusCode::OK, "{route}");
        assert_eq!(
            entries_of(&world, &answer.request_id()).await,
            vec![world.ehr.clone()],
            "{route} writes one entry for the one subject revealed"
        );
    }
    let queried = query_relationships(&world, "jansen").await;
    assert_eq!(queried.status, StatusCode::OK, "{}", queried.body);
    assert!(queried.body.contains(&id), "{}", queried.body);
    assert_eq!(
        entries_of(&world, &queried.request_id()).await,
        vec![world.ehr.clone()],
        "the query writes one entry for the one subject it revealed"
    );
    let distinct = query_as(
        &world,
        "jansen",
        "SELECT DISTINCT r/uid/value FROM PARTY_RELATIONSHIP r",
    )
    .await;
    assert_eq!(distinct.status, StatusCode::OK, "{}", distinct.body);
    assert!(
        !distinct.body.contains(&id),
        "a statement that cannot name what it served serves no care relationship: {}",
        distinct.body
    );
    let listed = query_as(&world, "jansen", &reverse).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert!(listed.body.contains(&id), "{}", listed.body);
    assert_eq!(
        entries_of(&world, &listed.request_id()).await,
        vec![world.ehr.clone()]
    );
}

/// Every `PARTY_RELATIONSHIP` the demographic query of `caller` serves.
async fn query_relationships(world: &World, caller: &str) -> Answer {
    query_as(
        world,
        caller,
        "SELECT r/uid/value, r/source/id/value FROM PARTY_RELATIONSHIP r",
    )
    .await
}

/// The AQL query `aql` as `caller`, declaring treatment.
pub(super) async fn query_as(world: &World, caller: &str, aql: &str) -> Answer {
    let body = json!({ "q": aql });
    call(
        &world.app,
        caller,
        "POST",
        &format!("{BASE}/query/aql"),
        Some("TREAT"),
        Some(&body),
    )
    .await
}

#[tokio::test]
async fn a_write_tells_no_one_the_reads_hide_a_relationship_from_that_it_exists() {
    let world = Box::pin(world()).await;
    let stale = relate(&world, &direct(&world, "ATND")).await;
    let id = vo_of(&stale);
    let one = format!("{EXT}/demographic/party_relationship/{id}");
    let changed = direct(&world, "RESP");
    let updated = call_matching(&world.app, "client:adt", ("PUT", &one), &stale, &changed).await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    let current = updated.etag();
    let missing = uuid::Uuid::now_v7();

    // Dr. Bakker may not read Eva's record: every write answers as one to a
    // relationship that does not exist, whether its If-Match is stale or not.
    // The delete addresses a version.
    let version = format!("{EXT}/demographic/party_relationship/{current}");
    for (precondition, named) in [
        ("a stale If-Match", &stale),
        ("the current If-Match", &current),
    ] {
        let answer = put_treating(&world, "bakker", &one, named, &changed).await;
        hidden(&answer, &format!("a PUT with {precondition}"));
    }
    let deleted = delete_matching(&world, "bakker", &version, &current).await;
    hidden(&deleted, "a DELETE");
    let absent = call_matching(
        &world.app,
        "client:adt",
        (
            "PUT",
            &format!("{EXT}/demographic/party_relationship/{missing}"),
        ),
        &stale.replacen(&id, &missing.to_string(), 1),
        &changed,
    )
    .await;
    hidden(&absent, "a PUT on a relationship that does not exist");

    // Dr. Jansen reads it and writes no care relationship: the precondition
    // is judged first, then the writer.
    let refused = put_treating(&world, "jansen", &one, &stale, &changed).await;
    assert_eq!(
        refused.status,
        StatusCode::PRECONDITION_FAILED,
        "a reader's stale If-Match is judged"
    );
    assert_eq!(
        refused.etag(),
        current,
        "the refusal names the current version"
    );
    // A change of the role is a change of what the relationship says, which
    // only a writer of care relationships makes.
    let other_role = direct(&world, "ATND");
    let unwritten = put_treating(&world, "jansen", &one, &current, &other_role).await;
    assert_eq!(
        unwritten.status,
        StatusCode::FORBIDDEN,
        "a reader who writes no care relationship is refused"
    );

    // The writer's own writes keep their order and succeed.
    let kept = read(&world, "client:adt", &one).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert_eq!(kept.etag(), current, "no refused write changed it");
}

#[tokio::test]
async fn every_write_of_a_care_relationship_needs_its_writer_whatever_it_changes() {
    let world = Box::pin(world()).await;
    let current = relate(&world, &direct(&world, "ATND")).await;
    let id = vo_of(&current);
    let one = format!("{EXT}/demographic/party_relationship/{id}");
    let unchanged = direct(&world, "ATND");
    let mut renamed = unchanged.clone();
    renamed["details"]["name"]["value"] = json!("stay details");

    // Dr. Jansen reads Eva's record and holds no write_care_relationship
    // grant: a version that changes no care fact, or none at all, is still a
    // write of the relationship, and so is a delete.
    for (what, body) in [
        ("an unchanged body", &unchanged),
        ("a changed field that states no care fact", &renamed),
    ] {
        let answer = put_treating(&world, "jansen", &one, &current, body).await;
        assert_eq!(
            answer.status,
            StatusCode::FORBIDDEN,
            "a PUT of {what}: {}",
            answer.body
        );
    }
    let version = format!("{EXT}/demographic/party_relationship/{current}");
    let deleted = delete_matching(&world, "jansen", &version, &current).await;
    assert_eq!(
        deleted.status,
        StatusCode::FORBIDDEN,
        "a DELETE: {}",
        deleted.body
    );
    let kept = read(&world, "client:adt", &one).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert_eq!(kept.etag(), current, "no refused write committed a version");

    // The writer commits the same unchanged body.
    let written = call_matching(
        &world.app,
        "client:adt",
        ("PUT", &one),
        &current,
        &unchanged,
    )
    .await;
    assert_eq!(written.status, StatusCode::OK, "{}", written.body);
    assert!(
        written.etag().ends_with("::2"),
        "the writer's version is the second"
    );
}

/// `answer` is the `404` of a relationship that does not exist, with no
/// version named in an `ETag`; `what` names the request.
fn hidden(answer: &Answer, what: &str) {
    assert_eq!(answer.status, StatusCode::NOT_FOUND, "{what}");
    assert!(
        crate::common::header(&answer.headers, http::header::ETAG).is_none(),
        "{what} names no version"
    );
}

/// `PUT uri` of `body` as `caller` declaring treatment, with `If-Match`
/// naming `version`: a care relationship is read for a care purpose.
async fn put_treating(
    world: &World,
    caller: &str,
    uri: &str,
    version: &str,
    body: &Value,
) -> Answer {
    let (status, headers, body) = crate::hospital::world::served(
        &world.app,
        crate::common::req("PUT", uri)
            .auth(crate::hospital::world::credential(caller))
            .accept("application/json")
            .header(crate::hospital::world::PURPOSE, "TREAT")
            .if_match(format!("\"{version}\""))
            .json(body.to_string())
            .build(),
    )
    .await;
    Answer {
        status,
        headers,
        body,
    }
}

/// `DELETE uri` as `caller` declaring treatment, with `If-Match` naming
/// `version`.
async fn delete_matching(world: &World, caller: &str, uri: &str, version: &str) -> Answer {
    let (status, headers, body) = crate::hospital::world::served(
        &world.app,
        crate::common::req("DELETE", uri)
            .auth(crate::hospital::world::credential(caller))
            .header(crate::hospital::world::PURPOSE, "TREAT")
            .if_match(format!("\"{version}\""))
            .build(),
    )
    .await;
    Answer {
        status,
        headers,
        body,
    }
}

/// A professional who holds no administrator's role finds their own patients
/// over the API alone (#8281), as an application for them does: who the caller
/// is, their caseload, and of each patient the record and
/// whom it is about. A patient outside their care is in none of it.
#[tokio::test]
async fn a_professional_finds_their_own_patients_over_the_api() {
    let world = Box::pin(world()).await;
    let caller = read(&world, "jansen", &format!("{EXT}/access/caller")).await;
    assert_eq!(caller.status, StatusCode::OK, "{}", caller.body);
    let known = caller.json();
    let me = known["party"]["external_ref"]["id"]["value"]
        .as_str()
        .expect("the professional's PERSON");
    assert_eq!(me, world.people["jansen"].person);

    let mine = call(
        &world.app,
        "jansen",
        "POST",
        &format!("{BASE}/query/aql"),
        Some("TREAT"),
        Some(&json!({ "q": "SELECT e/ehr_id/value FROM EHR e", "caseload": "all" })),
    )
    .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.body);
    assert_eq!(
        mine.json()["rows"],
        json!([[world.ehr]]),
        "the record of the patient in the ward they work on, and no other"
    );
    assert_eq!(
        entries_of(&world, &mine.request_id()).await,
        vec![world.ehr.clone()],
        "the list is an access to each record it names"
    );

    let found = read(
        &world,
        "jansen",
        &format!(
            "{BASE}/ehr?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(found.json()["ehr_id"]["value"], json!(world.ehr));
    let about = read(
        &world,
        "jansen",
        &format!("{EXT}/ehr/{}/subject", world.ehr),
    )
    .await;
    assert_eq!(about.status, StatusCode::OK, "{}", about.body);
    assert_eq!(about.json()["ehr_id"], json!(world.ehr));
}
