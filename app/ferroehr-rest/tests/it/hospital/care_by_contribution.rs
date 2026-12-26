// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A care relationship written with the released
//! `POST /demographic/contribution` (ITS-REST 1.1.0, Demographic API) and
//! read with AQL, held to every rule of its own resource (#8418): who may
//! write one, that a later version keeps its subject, that a write tells no
//! one the reads hide it from that it exists, and one access record per
//! subject read (draft access control package, ITS-REST Resources, Care
//! Relationships, and decision procedure, Writing Relationships). No openEHR
//! spec governs who writes one: our own design over the draft package.

use http::StatusCode;
use serde_json::{Value, json};

use crate::common::BASE;
use crate::hospital::build::world;
use crate::hospital::care_relationship::{direct, entries_of, query_as, role_of};
use crate::hospital::world::{
    Answer, MACHINES, PERSONS, ROOT, World, call, coded_in, day, party_ref, vo_of,
};

/// The term `code` of the openEHR terminology, whose text is `rubric`.
fn openehr(code: &str, rubric: &str) -> Value {
    let mut term = coded_in("openehr", code);
    term["value"] = json!(rubric);
    term
}

/// The body of a CONTRIBUTION of one version: `data` after `preceding`, a
/// creation without one, a deletion without `data`.
fn contribution(data: Option<&Value>, preceding: Option<&str>) -> Value {
    let change = match (data, preceding) {
        (None, _) => openehr("523", "deleted"),
        (Some(_), Some(_)) => openehr("251", "modification"),
        (Some(_), None) => openehr("249", "creation"),
    };
    let audit = json!({ "change_type": change });
    let state = if data.is_some() {
        openehr("532", "complete")
    } else {
        openehr("523", "deleted")
    };
    let mut version = json!({
        "lifecycle_state": state,
        "commit_audit": audit
    });
    if let Some(data) = data {
        version["data"] = data.clone();
    }
    if let Some(preceding) = preceding {
        version["preceding_version_uid"] =
            json!({ "_type": "OBJECT_VERSION_ID", "value": preceding });
    }
    json!({ "versions": [version], "audit": audit })
}

/// `body` posted as a demographic CONTRIBUTION by `caller`, declaring
/// treatment, each audit stating the placeholder that names the caller's own
/// login (ITS-REST `UpdateAudit`).
async fn commit(world: &World, caller: &str, body: &Value) -> Answer {
    let (issuer, login) = match caller.strip_prefix("client:") {
        Some(client) => (MACHINES, client),
        None => (PERSONS, caller),
    };
    let committer = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": login }] });
    let mut body = body.clone();
    body["audit"]["committer"] = committer.clone();
    body["versions"][0]["commit_audit"]["committer"] = committer;
    call(
        &world.app,
        caller,
        "POST",
        &format!("{BASE}/demographic/contribution"),
        Some("TREAT"),
        Some(&body),
    )
    .await
}

/// The uid of the one version the CONTRIBUTION `answer` committed.
fn written(answer: &Answer) -> String {
    assert_eq!(answer.status, StatusCode::CREATED, "{}", answer.body);
    answer.json()["versions"][0]["id"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("a version: {}", answer.body))
        .to_owned()
}

/// The rows of `aql` as `caller`.
async fn rows(world: &World, caller: &str, aql: &str) -> Vec<Value> {
    let answer = query_as(world, caller, aql).await;
    assert_eq!(answer.status, StatusCode::OK, "{aql}: {}", answer.body);
    answer.json()["rows"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("rows: {}", answer.body))
}

/// The care relationships of the `PERSON` `person`, in AQL.
fn of_subject(person: &str) -> String {
    format!(
        "SELECT r/uid/value, r FROM PARTY_RELATIONSHIP r \
         WHERE r/source/id/value = '{person}' ORDER BY r/uid/value LIMIT 100"
    )
}

/// The row of the relationship whose container is `id`, among `rows`.
fn row<'r>(rows: &'r [Value], id: &str) -> Option<&'r Value> {
    rows.iter()
        .find(|row| row[0].as_str().is_some_and(|uid| vo_of(uid) == id))
}

#[tokio::test]
async fn a_contribution_writes_a_care_relationship_and_aql_reads_it_and_its_versions() {
    let world = Box::pin(world()).await;
    let created = direct(&world, "ATND");
    let first = written(&commit(&world, "client:adt", &contribution(Some(&created), None)).await);
    let id = vo_of(&first);
    assert!(first.ends_with("::1"), "the creation is the first version");

    let mut changed = direct(&world, "RESP");
    changed["time_validity"]["upper"] = json!({ "_type": "DV_DATE", "value": day(10) });
    changed["time_validity"]["upper_unbounded"] = json!(false);
    let body = contribution(Some(&changed), Some(&first));
    let second = written(&commit(&world, "client:adt", &body).await);
    assert!(second.ends_with("::2"), "the change is the second version");
    let stale = commit(&world, "client:adt", &body).await;
    assert!(
        stale.status.is_client_error(),
        "a version that is no longer the latest: {}",
        stale.body
    );

    // A professional reads the relationships of the patients whose record they
    // read, and an administrator every one.
    for caller in ["jansen", ROOT] {
        let current = rows(&world, caller, &of_subject(&world.eva)).await;
        let held = row(&current, &id).unwrap_or_else(|| panic!("{caller} reads it"));
        assert_eq!(held[0], json!(second), "{caller} reads the current version");
        assert_eq!(role_of(&held[1]), json!("RESP"), "{caller}");
        assert_eq!(held[1]["source"], party_ref("PERSON", &world.eva));
        let versions = rows(
            &world,
            caller,
            &format!(
                "SELECT v/uid/value, r, v/commit_audit/time_committed/value \
                 FROM VERSION v[ALL_VERSIONS] CONTAINS PARTY_RELATIONSHIP r \
                 WHERE r/source/id/value = '{}'",
                world.eva
            ),
        )
        .await;
        let mut ours: Vec<(Value, Value)> = versions
            .iter()
            .filter(|row| row[0].as_str().is_some_and(|uid| vo_of(uid) == id))
            .map(|row| {
                assert!(row[2].is_string(), "{caller} reads when it was committed");
                (row[0].clone(), role_of(&row[1]))
            })
            .collect();
        ours.sort_by_key(|(uid, _)| uid.to_string());
        assert_eq!(
            ours,
            vec![
                (json!(first), json!("ATND")),
                (json!(second), json!("RESP"))
            ],
            "{caller} reads every version"
        );
    }

    // The writer has no `query_system_wide` grant, so its `system/aql-*` scope
    // counts for no query: writing relationships opens no read of them all.
    let unasked = query_as(&world, "client:adt", &of_subject(&world.eva)).await;
    assert_eq!(unasked.status, StatusCode::FORBIDDEN, "{}", unasked.body);
    assert!(!unasked.body.contains(&id), "{}", unasked.body);

    let gone = written(&commit(&world, "client:adt", &contribution(None, Some(&second))).await);
    assert!(gone.ends_with("::3"), "the deletion is the third version");
    let left = rows(&world, ROOT, &of_subject(&world.eva)).await;
    assert!(row(&left, &id).is_none(), "a deleted one is in no list");
}

#[tokio::test]
async fn a_contribution_keeps_a_care_relationship_with_its_subject() {
    let world = Box::pin(world()).await;
    let first = written(
        &commit(
            &world,
            "client:adt",
            &contribution(Some(&direct(&world, "ATND")), None),
        )
        .await,
    );
    let mut elsewhere = direct(&world, "ATND");
    elsewhere["source"] = party_ref("PERSON", &world.people["frank"].person);
    let mut another = direct(&world, "ATND");
    another["name"] = coded_in("local", "at0001");
    for (what, body, path) in [
        ("another subject", &elsewhere, "/source"),
        ("another kind of relationship", &another, "/name"),
    ] {
        // An administrator is held to it as the writer is.
        for caller in ["client:adt", ROOT] {
            let refused = commit(&world, caller, &contribution(Some(body), Some(&first))).await;
            assert_eq!(
                refused.status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{what} by {caller}: {}",
                refused.body
            );
            assert!(
                refused.body.contains(path),
                "{what} by {caller} names {path}: {}",
                refused.body
            );
        }
    }
    let mut unknown_role = direct(&world, "ATND");
    unknown_role["details"]["items"][0]["value"] = coded_in("local", "at0009");
    let refused = commit(
        &world,
        "client:adt",
        &contribution(Some(&unknown_role), None),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a role outside its value set: {}",
        refused.body
    );
    let kept = rows(&world, "client:adt", &of_subject(&world.eva)).await;
    assert_eq!(
        row(&kept, &vo_of(&first)).expect("it stays")[0],
        json!(first),
        "no refused write committed a version"
    );
}

#[tokio::test]
async fn a_contribution_of_a_care_relationship_needs_its_writer() {
    let world = Box::pin(world()).await;
    let body = direct(&world, "ATND");
    let first = written(&commit(&world, "client:adt", &contribution(Some(&body), None)).await);

    // Dr. Jansen reads Eva's record and holds no write_care_relationship grant.
    let mut ended = body.clone();
    ended["time_validity"]["upper"] = json!({ "_type": "DV_DATE", "value": day(1) });
    ended["time_validity"]["upper_unbounded"] = json!(false);
    for (what, sent) in [
        ("a new one", contribution(Some(&body), None)),
        ("its end", contribution(Some(&ended), Some(&first))),
        (
            "an unchanged version",
            contribution(Some(&body), Some(&first)),
        ),
        ("its deletion", contribution(None, Some(&first))),
    ] {
        let refused = commit(&world, "jansen", &sent).await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{what}: {}",
            refused.body
        );
    }
    let kept = rows(&world, "client:adt", &of_subject(&world.eva)).await;
    assert_eq!(
        row(&kept, &vo_of(&first)).expect("it stays")[0],
        json!(first),
        "no refused write committed a version"
    );
}

#[tokio::test]
async fn a_contribution_tells_no_one_the_reads_hide_a_relationship_from_that_it_exists() {
    let world = Box::pin(world()).await;
    let body = direct(&world, "ATND");
    let stale = written(&commit(&world, "client:adt", &contribution(Some(&body), None)).await);
    let changed = direct(&world, "RESP");
    let current = written(
        &commit(
            &world,
            "client:adt",
            &contribution(Some(&changed), Some(&stale)),
        )
        .await,
    );
    let id = vo_of(&current);
    let missing = uuid::Uuid::now_v7().to_string();

    // Dr. Bakker may not read Eva's record, so a change and a deletion answer
    // word for word as those of a relationship that does not exist.
    for version in [&stale, &current] {
        for data in [Some(&changed), None] {
            let held = commit(&world, "bakker", &contribution(data, Some(version))).await;
            let absent = commit(
                &world,
                "bakker",
                &contribution(data, Some(&version.replacen(&id, &missing, 1))),
            )
            .await;
            assert_eq!(held.status, StatusCode::BAD_REQUEST, "a hidden one");
            assert_eq!(held.status, absent.status, "as a missing one");
            assert_eq!(
                held.json()["detail"].to_string().replace(&id, &missing),
                absent.json()["detail"].to_string(),
                "in the same words"
            );
            assert!(
                crate::common::header(&held.headers, http::header::ETAG).is_none(),
                "it names no version"
            );
        }
    }
    let read = query_as(&world, "bakker", &of_subject(&world.eva)).await;
    assert_eq!(read.json()["rows"], json!([]), "AQL shows none of them");
    assert_eq!(
        entries_of(&world, &read.request_id()).await,
        Vec::<String>::new(),
        "and nothing was read"
    );
    let shown = query_as(&world, "jansen", &of_subject(&world.eva)).await;
    assert!(shown.body.contains(&id), "{}", shown.body);
    assert_eq!(
        entries_of(&world, &shown.request_id()).await,
        vec![world.ehr.clone()],
        "a read is one entry for the one subject revealed"
    );
}
