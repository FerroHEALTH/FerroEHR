// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The care relationship resources at the wire (#6076): written and read by
//! party and by subject reference, versioned with their `AUDIT_DETAILS`
//! under `If-Match` and `ETag` (ITS-REST overview `Requests_and_responses.md`
//! §"If-Match and accidental overwrites"), each read decided per subject it
//! reveals and logged once per subject (draft access control package,
//! ITS-REST Resources, Care Relationships; GDPR Art 4(15), Art 9). No openEHR
//! spec defines these resources: our own design over the draft package.

use std::time::{Duration, Instant};

use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{BASE, EXT};
use crate::hospital::build::world;
use crate::hospital::world::{
    Answer, ROOT, World, addressed, call, call_matching, capability, care, client, coded_in, day,
    party_ref, vo_of,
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

/// The containers of the relationships a list answered, sorted.
fn containers(answer: &Answer) -> Vec<String> {
    let mut ids: Vec<String> = answer
        .json()
        .as_array()
        .unwrap_or_else(|| panic!("a list: {}", answer.body))
        .iter()
        .map(|body| vo_of(body["uid"]["value"].as_str().expect("a uid")))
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
async fn a_care_relationship_is_written_read_and_versioned_by_party_and_by_subject() {
    let world = Box::pin(world()).await;
    let by_party = format!(
        "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
        world.eva
    );
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &by_party,
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let first = created.etag();
    let id = vo_of(&first);
    assert!(first.ends_with("::1"), "the creation is the first version");
    assert_eq!(
        crate::common::header(&created.headers, "location"),
        Some(format!("{EXT}/care_relationship/{first}").as_str())
    );
    let one = format!("{EXT}/care_relationship/{id}");
    let got = read(&world, "client:adt", &one).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.etag(), first);
    assert_eq!(role_of(&got.json()), json!("ATND"));

    let second = updates(&world, &one, &first).await;
    refuses(&world, (&by_party, &one), &second).await;
    lists(&world, &by_party, &id).await;
    versions(&world, &id, &first).await;
    deletes(&world, (&by_party, &one), (&id, &second)).await;
}

/// The create route of Eva.
fn creates(world: &World) -> String {
    format!(
        "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
        world.eva
    )
}

#[tokio::test]
async fn a_create_takes_its_source_from_its_address() {
    let world = Box::pin(world()).await;
    let uri = creates(&world);
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &uri,
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(
        created.status,
        StatusCode::CREATED,
        "{uri}: {}",
        created.body
    );
    let one = format!("{EXT}/care_relationship/{}", vo_of(&created.etag()));
    let got = read(&world, "client:adt", &one).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(
        got.json()["source"],
        party_ref("PERSON", &world.eva),
        "{uri}: the source is the PERSON the address names"
    );
}

#[tokio::test]
async fn a_create_whose_body_names_a_source_is_refused() {
    let world = Box::pin(world()).await;
    let uri = creates(&world);
    let refused = call(
        &world.app,
        "client:adt",
        "POST",
        &uri,
        None,
        Some(&direct(&world, "ATND")),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::BAD_REQUEST,
        "{uri}: {}",
        refused.body
    );
    assert!(
        refused.body.contains("/source"),
        "{uri}: the refusal names the source: {}",
        refused.body
    );
}

/// Changes the relationship `one` over `first` with `If-Match` alone, and
/// refuses a stale one; the second version.
async fn updates(world: &World, one: &str, first: &str) -> String {
    let mut changed = direct(world, "RESP");
    changed["time_validity"]["upper"] = json!({ "_type": "DV_DATE", "value": day(10) });
    changed["time_validity"]["upper_unbounded"] = json!(false);
    let unconditional = call(&world.app, "client:adt", "PUT", one, None, Some(&changed)).await;
    assert_eq!(
        unconditional.status,
        StatusCode::BAD_REQUEST,
        "If-Match is required: {}",
        unconditional.body
    );
    let updated = call_matching(&world.app, "client:adt", ("PUT", one), first, &changed).await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    let second = updated.etag();
    assert!(second.ends_with("::2"), "the change is the second version");
    assert_eq!(role_of(&updated.json()), json!("RESP"));
    let stale = call_matching(&world.app, "client:adt", ("PUT", one), first, &changed).await;
    assert_eq!(
        stale.status,
        StatusCode::PRECONDITION_FAILED,
        "{}",
        stale.body
    );
    assert_eq!(
        stale.etag(),
        second,
        "the refusal names the current version"
    );

    second
}

/// The relationship over `second` moved to another subject, and a body that
/// is no care relationship, are refused `422`.
async fn refuses(world: &World, (by_party, one): (&str, &str), second: &str) {
    let changed = direct(world, "RESP");
    let mut elsewhere = changed.clone();
    elsewhere["source"] = party_ref("PERSON", &world.people["frank"].person);
    let moved = call_matching(&world.app, "client:adt", ("PUT", one), second, &elsewhere).await;
    assert_eq!(
        moved.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        moved.body
    );
    let mut not_care = changed.clone();
    not_care["name"] = coded_in("local", "at0001");
    let wrong = call(
        &world.app,
        "client:adt",
        "POST",
        by_party,
        None,
        Some(&addressed(not_care)),
    )
    .await;
    assert_eq!(
        wrong.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        wrong.body
    );
}

/// The list by party and by subject reference holds `id` beside the stays.
async fn lists(world: &World, by_party: &str, id: &str) {
    let mut expected = stays(world);
    expected.push(id.to_owned());
    expected.sort();
    let listed = read(world, "client:adt", by_party).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert_eq!(containers(&listed), expected);
    let by_subject = format!(
        "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
        world.eva
    );
    assert_eq!(
        containers(&read(world, "client:adt", &by_subject).await),
        expected
    );
}

/// The versioned object, its history with an `AUDIT_DETAILS` per version,
/// and the first version of `id`.
async fn versions(world: &World, id: &str, first: &str) {
    let versioned = format!("{EXT}/versioned_care_relationship/{id}");
    let container = read(world, "client:adt", &versioned).await;
    assert_eq!(container.status, StatusCode::OK, "{}", container.body);
    let history = read(
        world,
        "client:adt",
        &format!("{versioned}/revision_history"),
    )
    .await;
    assert_eq!(history.status, StatusCode::OK, "{}", history.body);
    let items = history.json()["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(items.len(), 2, "{}", history.body);
    assert!(
        items
            .iter()
            .all(|item| item["audits"][0]["_type"] == "AUDIT_DETAILS"),
        "each version carries its AUDIT_DETAILS: {}",
        history.body
    );
    let version = read(world, "client:adt", &format!("{versioned}/version/{first}")).await;
    assert_eq!(version.status, StatusCode::OK, "{}", version.body);
    assert_eq!(role_of(&version.json()["data"]), json!("ATND"));
}

/// The deletion of `id` over `second` needs `If-Match`, leaves the list and
/// keeps its earlier versions.
async fn deletes(world: &World, (by_party, one): (&str, &str), (id, second): (&str, &str)) {
    let versioned = format!("{EXT}/versioned_care_relationship/{id}");
    let unconditional = call(&world.app, "client:adt", "DELETE", one, None, None).await;
    assert_eq!(
        unconditional.status,
        StatusCode::BAD_REQUEST,
        "{}",
        unconditional.body
    );
    let deleted = crate::hospital::world::served(
        &world.app,
        crate::common::req("DELETE", one)
            .auth(crate::hospital::world::credential("client:adt"))
            .if_match(format!("\"{second}\""))
            .build(),
    )
    .await;
    assert_eq!(deleted.0, StatusCode::NO_CONTENT, "{}", deleted.2);
    assert_eq!(
        containers(&read(world, "client:adt", by_party).await),
        stays(world)
    );
    let gone = read(world, "client:adt", one).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.body);
    let kept = read(
        world,
        "client:adt",
        &format!("{versioned}/version/{second}"),
    )
    .await;
    assert_eq!(
        kept.status,
        StatusCode::OK,
        "its earlier versions keep it: {}",
        kept.body
    );
}

#[tokio::test]
async fn a_relationship_is_revealed_only_to_who_may_read_the_record_and_logged_per_subject() {
    let world = Box::pin(world()).await;
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &format!(
            "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let id = vo_of(&created.etag());
    let by_party = format!(
        "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
        world.eva
    );
    let mut all = stays(&world);
    all.push(id.clone());
    all.sort();

    // Dr. Jansen treats Eva in Cardiology and reads her record.
    let admitted = read(&world, "jansen", &by_party).await;
    assert_eq!(admitted.status, StatusCode::OK, "{}", admitted.body);
    assert_eq!(containers(&admitted), all);
    assert_eq!(
        entries_of(&world, &admitted.request_id()).await,
        vec![world.ehr.clone()],
        "one entry for the one subject revealed"
    );

    // Dr. Bakker has no relationship to Eva and may not read her record.
    let refused = read(&world, "bakker", &by_party).await;
    assert_eq!(refused.status, StatusCode::OK, "{}", refused.body);
    assert_eq!(refused.json(), json!([]), "left out of the list");
    assert_eq!(
        entries_of(&world, &refused.request_id()).await,
        Vec::<String>::new()
    );
    for uri in [
        format!("{EXT}/care_relationship/{id}"),
        format!("{EXT}/versioned_care_relationship/{id}"),
        format!("{EXT}/versioned_care_relationship/{id}/revision_history"),
    ] {
        let answer = read(&world, "bakker", &uri).await;
        assert_eq!(
            answer.status,
            StatusCode::NOT_FOUND,
            "{uri}: {}",
            answer.body
        );
        assert!(
            !answer.body.contains("ATND") && !answer.body.contains("HL7_ParticipationType"),
            "no role reaches a caller who may not read the record: {}",
            answer.body
        );
    }
    let reverse = format!(
        "{EXT}/care_relationship?carer={}",
        world.people["jansen"].person
    );
    assert_eq!(read(&world, "bakker", &reverse).await.json(), json!([]));

    // The ADT system writes the hospital's relationships, so it reads them
    // without reading the record, and each read is still logged.
    let writer = read(&world, "client:adt", &by_party).await;
    assert_eq!(containers(&writer), all);
    assert_eq!(
        entries_of(&world, &writer.request_id()).await,
        vec![world.ehr.clone()]
    );
}

#[tokio::test]
async fn the_reverse_reading_finds_the_relationships_that_reach_a_carer() {
    let world = Box::pin(world()).await;
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &format!(
            "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let id = vo_of(&created.etag());
    let jansen = &world.people["jansen"].person;
    let reverse = |query: &str| format!("{EXT}/care_relationship?carer={jansen}{query}");
    assert_eq!(
        containers(&read(&world, "client:adt", &reverse("&path=direct")).await),
        vec![id.clone()]
    );
    let cardiology = world.stays["Cardiology"].0.clone();
    assert_eq!(
        containers(&read(&world, "client:adt", &reverse("&path=team")).await),
        vec![cardiology.clone()]
    );
    let mut both = vec![id.clone(), cardiology];
    both.sort();
    let all = read(&world, "client:adt", &reverse("")).await;
    assert_eq!(containers(&all), both);
    assert_eq!(
        entries_of(&world, &all.request_id()).await,
        vec![world.ehr.clone()],
        "one entry per subject, whatever the relationships revealed of it"
    );
    assert_eq!(
        containers(
            &read(
                &world,
                "client:adt",
                &reverse("&role=HL7_ParticipationType%7CATND")
            )
            .await
        ),
        vec![id]
    );
    let page = read(&world, "client:adt", &reverse("&offset=1&fetch=1")).await;
    assert_eq!(containers(&page).len(), 1, "{}", page.body);
    let ended = read(&world, "client:adt", &reverse(&format!("&at={}", day(-30)))).await;
    assert_eq!(ended.json(), json!([]), "nothing held thirty days ago");
    let bad = read(&world, "client:adt", &reverse("&path=household")).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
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
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &format!(
            "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let first = created.etag();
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
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &format!(
            "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let stale = created.etag();
    let id = vo_of(&stale);
    let generic = format!("{EXT}/demographic/party_relationship/{id}");
    let care = format!("{EXT}/care_relationship/{id}");
    let changed = direct(&world, "RESP");
    let updated = call_matching(&world.app, "client:adt", ("PUT", &care), &stale, &changed).await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.body);
    let current = updated.etag();
    let missing = uuid::Uuid::now_v7();

    // Dr. Bakker may not read Eva's record: every write answers as one to a
    // relationship that does not exist, whether its If-Match is stale or not.
    // The generic delete addresses a version, the care delete its container.
    let generic_delete = format!("{EXT}/demographic/party_relationship/{current}");
    for (route, uri, delete) in [
        ("the generic route", &generic, &generic_delete),
        ("the care route", &care, &care),
    ] {
        for (precondition, version) in [
            ("a stale If-Match", &stale),
            ("the current If-Match", &current),
        ] {
            let answer = put_treating(&world, "bakker", uri, version, &changed).await;
            hidden(&answer, &format!("a PUT on {route} with {precondition}"));
        }
        let deleted = delete_matching(&world, "bakker", delete, &current).await;
        hidden(&deleted, &format!("a DELETE on {route}"));
    }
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
    let refused = put_treating(&world, "jansen", &generic, &stale, &changed).await;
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
    let unwritten = put_treating(&world, "jansen", &generic, &current, &other_role).await;
    assert_eq!(
        unwritten.status,
        StatusCode::FORBIDDEN,
        "a reader who writes no care relationship is refused"
    );

    // The writer's own writes keep their order and succeed.
    let kept = read(&world, "client:adt", &care).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert_eq!(kept.etag(), current, "no refused write changed it");
}

#[tokio::test]
async fn every_write_of_a_care_relationship_needs_its_writer_whatever_it_changes() {
    let world = Box::pin(world()).await;
    let created = call(
        &world.app,
        "client:adt",
        "POST",
        &format!(
            "{EXT}/care_relationship?subject_id={}&subject_namespace=demographic",
            world.eva
        ),
        None,
        Some(&addressed(direct(&world, "ATND"))),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let current = created.etag();
    let id = vo_of(&current);
    let generic = format!("{EXT}/demographic/party_relationship/{id}");
    let care = format!("{EXT}/care_relationship/{id}");
    let unchanged = direct(&world, "ATND");
    let mut renamed = unchanged.clone();
    renamed["details"]["name"]["value"] = json!("stay details");

    // Dr. Jansen reads Eva's record and holds no write_care_relationship
    // grant: a version that changes no care fact, or none at all, is still a
    // write of the relationship, and so is a delete.
    let generic_delete = format!("{EXT}/demographic/party_relationship/{current}");
    for (route, uri, delete) in [
        ("the generic route", &generic, &generic_delete),
        ("the care route", &care, &care),
    ] {
        for (what, body) in [
            ("an unchanged body", &unchanged),
            ("a changed field that states no care fact", &renamed),
        ] {
            let answer = put_treating(&world, "jansen", uri, &current, body).await;
            assert_eq!(
                answer.status,
                StatusCode::FORBIDDEN,
                "a PUT of {what} on {route}: {}",
                answer.body
            );
        }
        let deleted = delete_matching(&world, "jansen", delete, &current).await;
        assert_eq!(
            deleted.status,
            StatusCode::FORBIDDEN,
            "a DELETE on {route}: {}",
            deleted.body
        );
    }
    let kept = read(&world, "client:adt", &care).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    assert_eq!(kept.etag(), current, "no refused write committed a version");

    // The writer commits the same unchanged body.
    let written = call_matching(
        &world.app,
        "client:adt",
        ("PUT", &care),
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
/// is, the relationships that reach them, and of each patient the record and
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

    let mine = read(
        &world,
        "jansen",
        &format!("{EXT}/care_relationship?carer={me}"),
    )
    .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.body);
    assert_eq!(
        containers(&mine),
        vec![world.stays["Cardiology"].0.clone()],
        "the stay in the ward they work on, and no other"
    );
    assert_eq!(
        entries_of(&world, &mine.request_id()).await,
        vec![world.ehr.clone()],
        "the list is an access to each record it names"
    );
    let listed = mine.json();
    let patient = &listed[0]["source"]["id"]["value"];
    assert_eq!(patient, &json!(world.eva));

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
