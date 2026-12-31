// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a person and their representative read in the access log while a
//! composition is held from the person (EHDS Regulation (EU) 2025/327
//! Art. 3(3) with Art. 9, `docs/law/eu/ehds/text.html`).
//!
//! A record that is about a held composition waits until the hold ends, one that
//! is about another document reads the same before, during and after the hold,
//! and the controller reads every record at all times. Driven through the
//! assembled router over a real `PostgreSQL` 18. No openEHR spec governs the
//! access log: our own design.

use http::StatusCode;
use serde_json::{Value, json};

use crate::access_evaluator_http::{directive, naming};
use crate::access_log_reads_http::{BASIC_CHILD, BASIC_PARENT, Fixture, entries, get, root};
use crate::basic_person_records_http::{
    delay_register, inserted, log, object, only, prepared, summary,
};
use crate::basic_person_scopes_http::{asked, assert_refused, sent, set_access};
use crate::commit_set_rules_http::{audit, creation};
use crate::common::{self, BASE, EXT};

/// The register on, with nothing held at creation.
const BY_HAND: &str = r#"{"enabled": true, "categories": [], "max_delay": "72h"}"#;
/// The two who read the log for the person.
const READERS: [&str; 2] = [BASIC_CHILD, BASIC_PARENT];

/// A CONTRIBUTION of two compositions that the login `user` of `issuer` commits.
pub(crate) fn two_compositions(issuer: &str, user: &str) -> Value {
    let caller = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": user }] });
    let mut member = creation(&summary(None));
    member["commit_audit"]["committer"] = caller.clone();
    let mut audit = audit("249", "creation");
    audit["committer"] = caller;
    json!({ "_type": "CONTRIBUTION", "versions": [member, member], "audit": audit })
}

/// Commits two compositions in one CONTRIBUTION as the administrator: its id and
/// the object id of each.
async fn two_in_one(fx: &Fixture) -> (String, [String; 2]) {
    let request = common::req("POST", format!("{BASE}/ehr/{}/contribution", fx.ehr))
        .auth(&root())
        .accept("application/json")
        .json(two_compositions(fx.svc.basic_issuer(), "root").to_string())
        .build();
    let (status, headers, body) = common::send(&fx.app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = common::etag_uid(&headers);
    let uri = format!("{BASE}/ehr/{}/contribution/{id}", fx.ehr);
    let (status, body) = get(&fx.app, &uri, &root()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let members: Vec<String> = body["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|version| version["id"]["value"].as_str())
        .map(|uid| object(uid).to_owned())
        .collect();
    (id, members.try_into().expect("two members"))
}

/// The administrator holds `vo` from the person, or releases it.
async fn mark(fx: &Fixture, vo: &str, held: bool) {
    let act = if held { "" } else { "/release" };
    let uri = format!("{EXT}/admin/access-delay{act}");
    let mut body = json!({ "ehr_id": fx.ehr, "vo_id": vo });
    if held {
        body["note"] = json!("to discuss at the visit");
    }
    let body = ("application/json", body.to_string());
    let (status, answer) = sent(fx, ("POST", &uri), "root", None, body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {answer}");
}

/// The entries of the log of the record, as `user` reads it, that name `id`.
async fn naming_it(fx: &Fixture, user: &str, id: &str) -> Vec<Value> {
    let page = log(fx, &common::basic_credential(user), None).await;
    entries(&page)
        .into_iter()
        .filter(|entry| entry.to_string().to_lowercase().contains(id))
        .cloned()
        .collect()
}

/// The entries that name `id` as the administrator reads them, once the log holds
/// `expected` of them.
async fn controllers(fx: &Fixture, id: &str, expected: usize) -> Vec<Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let found = naming_it(fx, "root", id).await;
        if found.len() >= expected {
            return found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{expected} entries of {id}: {found:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// The entries of the log of the record, as `user` reads it, that record a change.
async fn changes(fx: &Fixture, user: &str) -> Vec<Value> {
    let page = log(fx, &common::basic_credential(user), None).await;
    let change = |entry: &&Value| {
        let action = entry["action"]["value"].as_str();
        matches!(action, Some("create" | "update" | "delete"))
    };
    entries(&page).into_iter().filter(change).cloned().collect()
}

/// The entries of the log of the record, as `user` reads it, of an access not granted.
async fn ungranted(fx: &Fixture, user: &str) -> Vec<Value> {
    let page = log(fx, &common::basic_credential(user), None).await;
    let refused = |entry: &&Value| entry["outcome"]["result"]["value"] != json!("granted");
    entries(&page)
        .into_iter()
        .filter(refused)
        .cloned()
        .collect()
}

/// The entry of a CONTRIBUTION of two documents reads the same before one of them is
/// held, while it is and after it, for as long as the CONTRIBUTION itself is theirs to
/// read; with both held, neither the CONTRIBUTION nor its entry is shown.
#[tokio::test]
async fn the_entry_of_a_contribution_with_an_open_document_never_changes() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let (id, [open, held]) = two_in_one(&fx).await;
    let uri = format!("{BASE}/ehr/{}/contribution/{id}", fx.ehr);
    for user in READERS {
        let (status, body) = asked(&fx, &uri, user).await;
        assert_eq!(status, StatusCode::OK, "{user}: {body}");
    }
    controllers(&fx, &id, 4).await;
    let mut before = Vec::new();
    for user in READERS {
        let shown = naming_it(&fx, user, &id).await;
        // The commit, the read of the administrator, and one of each of the two.
        assert_eq!(shown.len(), 4, "{user}: {shown:?}");
        for entry in &shown {
            assert!(entry["items"][0].get("categories").is_none(), "{entry}");
            assert!(entry["items"][0].get("origins").is_none(), "{entry}");
            assert!(entry["outcome"].get("delivered").is_none(), "{entry}");
        }
        before.push(shown);
    }

    mark(&fx, &held, true).await;
    for (user, before) in READERS.into_iter().zip(&before) {
        assert_eq!(naming_it(&fx, user, &id).await, *before, "{user}: one held");
        assert!(naming_it(&fx, user, &held).await.is_empty(), "{user}");
    }

    mark(&fx, &open, true).await;
    for user in READERS {
        assert!(naming_it(&fx, user, &id).await.is_empty(), "{user}: both");
        let (status, body) = asked(&fx, &uri, user).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{user}: {body}");
        assert!(
            naming_it(&fx, user, &id).await.is_empty(),
            "{user}: no record of their own request names it"
        );
    }

    mark(&fx, &open, false).await;
    mark(&fx, &held, false).await;
    for (user, before) in READERS.into_iter().zip(&before) {
        assert_eq!(naming_it(&fx, user, &id).await, *before, "{user}: after");
    }
}

/// A CONTRIBUTION whose one document the child keeps from the parent and whose other is
/// held from both is read by the parent in no part, and its entry is not shown to them.
#[tokio::test]
async fn a_contribution_of_which_a_representative_reads_nothing_has_no_entry_for_them() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let (id, [kept, held]) = two_in_one(&fx).await;
    let restriction = json!({ "applies_to": naming(fx.parent.0), "data": only(&kept) });
    let settings = common::directive_settings(&[directive("restriction", "deny", &restriction)]);
    let (status, body) = set_access(&fx, BASIC_CHILD, &fx.ehr, &settings).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    mark(&fx, &held, true).await;

    let uri = format!("{BASE}/ehr/{}/contribution/{id}", fx.ehr);
    let (status, body) = asked(&fx, &uri, BASIC_PARENT).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let parent = naming_it(&fx, BASIC_PARENT, &id).await;
    assert!(parent.is_empty(), "{parent:?}");
    let child = naming_it(&fx, BASIC_CHILD, &id).await;
    assert!(!child.is_empty(), "the child reads the kept one");
}

/// Each act of a professional on a held composition names it in the log, a change of
/// its tags and a failed update among them, so it waits with the composition; a
/// second hold leaves out what the first one did.
#[tokio::test]
async fn an_act_on_a_held_composition_waits_with_it() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let uid = inserted(&fx, &fx.ehr).await;
    let vo = object(&uid).to_owned();
    mark(&fx, &vo, true).await;
    let mut quiet = Vec::new();
    for user in READERS {
        quiet.push(changes(&fx, user).await);
    }

    let target = format!("{BASE}/ehr/{}/composition/{vo}", fx.ehr);
    let encoded = format!(
        "{BASE}/ehr/{}/composition/{}/tags",
        fx.ehr,
        urlencoding::encode(&uid)
    );
    let tags = json!([{ "key": "follow-up", "value": "ward 3" }]).to_string();
    for uri in [format!("{target}/tags"), encoded] {
        let body = ("application/json", tags.clone());
        let (status, answer) = sent(&fx, ("PUT", &uri), "root", None, body).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {answer}");
    }
    let upper = format!(
        "{BASE}/ehr/{}/composition/{}/tags",
        fx.ehr,
        vo.to_uppercase()
    );
    let (status, body) = asked(&fx, &upper, "root").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let request = common::req("DELETE", format!("{target}/tags/follow-up"))
        .auth(&root())
        .build();
    let (status, answer) = common::send_body(&fx.app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let request = common::req("PUT", target.clone())
        .auth(&root())
        .if_match(format!("\"{}7\"", uid.trim_end_matches('1')))
        .json(summary(None).to_string())
        .build();
    let (status, answer) = common::send_body(&fx.app, request).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{answer}");

    // The commit, the hold, three changes of the tags and their read, and the update that
    // failed.
    let acts = controllers(&fx, &vo, 7).await;
    let failed = |entry: &&Value| entry["outcome"]["result"]["value"] != json!("granted");
    assert_eq!(acts.iter().filter(failed).count(), 1, "{acts:?}");
    for (user, quiet) in READERS.into_iter().zip(&quiet) {
        assert!(naming_it(&fx, user, &vo).await.is_empty(), "{user}");
        assert_eq!(changes(&fx, user).await, *quiet, "{user}");
    }

    let release = format!(
        "{EXT}/ehr/{}/versioned_composition/{vo}/access-delay/release",
        fx.ehr
    );
    let empty = ("application/json", String::new());
    let (status, answer) = sent(&fx, ("POST", &release), "root", None, empty).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let released = controllers(&fx, &vo, acts.len() + 2).await;
    for user in READERS {
        let shown = naming_it(&fx, user, &vo).await;
        assert_eq!(shown.len(), released.len(), "{user}: {shown:?}");
    }
    mark(&fx, &vo, true).await;
    for (user, quiet) in READERS.into_iter().zip(&quiet) {
        assert!(naming_it(&fx, user, &vo).await.is_empty(), "{user}");
        assert_eq!(changes(&fx, user).await, *quiet, "{user}: held again");
    }
}

/// A release the access evaluator refuses is recorded by the composition, so the
/// controller finds it by the id and the person does not read it while the hold lasts.
#[tokio::test]
async fn a_refused_release_is_recorded_by_the_composition() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let uid = inserted(&fx, &fx.ehr).await;
    let vo = object(&uid).to_owned();
    let professional = common::bound_person(&fx.pool, common::BASIC_LOGIN, "dr")
        .await
        .expect("the PERSON of the professional");
    let consent = json!({ "applies_to": naming(professional) });
    let settings = common::directive_settings(&[directive("consent", "deny", &consent)]);
    let (status, body) = set_access(&fx, BASIC_CHILD, &fx.ehr, &settings).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    mark(&fx, &vo, true).await;
    let mut quiet = Vec::new();
    for user in READERS {
        quiet.push(ungranted(&fx, user).await);
    }

    let release = format!(
        "{EXT}/ehr/{}/versioned_composition/{vo}/access-delay/release",
        fx.ehr
    );
    let empty = ("application/json", String::new());
    let answer = sent(&fx, ("POST", &release), "dr", None, empty).await;
    assert_refused(&answer, "refused-consent-denied", "the release");

    // The commit, the hold and the refused release.
    let acts = controllers(&fx, &vo, 3).await;
    let refused = |entry: &&Value| entry["outcome"]["result"]["value"] != json!("granted");
    assert_eq!(acts.iter().filter(refused).count(), 1, "{acts:?}");
    for (user, quiet) in READERS.into_iter().zip(&quiet) {
        assert!(naming_it(&fx, user, &vo).await.is_empty(), "{user}");
        assert_eq!(ungranted(&fx, user).await, *quiet, "{user}");
    }

    mark(&fx, &vo, false).await;
    let shown = naming_it(&fx, BASIC_CHILD, &vo).await;
    assert_eq!(shown.iter().filter(refused).count(), 1, "{shown:?}");
}

/// The person is answered alike for a held composition and for one that does not exist,
/// and the records of the two requests name neither.
#[tokio::test]
async fn a_request_of_the_person_that_failed_names_no_document() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let uid = inserted(&fx, &fx.ehr).await;
    let held = object(&uid).to_owned();
    mark(&fx, &held, true).await;
    let never = uuid::Uuid::now_v7().to_string();
    for user in READERS {
        let mut shown = Vec::new();
        for id in [&held, &never] {
            let uri = format!("{BASE}/ehr/{}/composition/{id}", fx.ehr);
            let (status, body) = asked(&fx, &uri, user).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{user}: {body}");
            assert!(naming_it(&fx, user, id).await.is_empty(), "{user}: {id}");
            let page = log(&fx, &common::basic_credential(user), None).await;
            let failed = |entry: &&Value| entry["outcome"]["result"]["value"] != json!("granted");
            shown.push(entries(&page).into_iter().filter(failed).count());
        }
        if user == BASIC_CHILD {
            assert_eq!(shown, [1, 2], "one record of each request");
        } else {
            assert_eq!(shown, [0, 0], "a representative reads no failed access");
        }
    }
}

/// A read of the register of holds is an act on the register, which the controller
/// reads in the log and the person does not, whether or not a document is held.
#[tokio::test]
async fn a_read_of_the_register_of_holds_is_the_controllers_to_read() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let uid = inserted(&fx, &fx.ehr).await;
    let register = format!("{EXT}/admin/access-delay?ehr_id={}", fx.ehr);
    let read = "access-delay:ehr-wide";
    for held in [false, true] {
        if held {
            mark(&fx, object(&uid), true).await;
        }
        let (status, body) = asked(&fx, &register, "root").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        controllers(&fx, read, if held { 2 } else { 1 }).await;
        for user in READERS {
            assert!(naming_it(&fx, user, read).await.is_empty(), "{user}");
        }
    }
}

/// With the register turned off the person reads the document that was held, and the
/// entries about it with it.
#[tokio::test]
async fn the_entries_follow_the_document_when_the_register_is_turned_off() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let uid = inserted(&fx, &fx.ehr).await;
    let vo = object(&uid).to_owned();
    mark(&fx, &vo, true).await;
    let uri = format!("{BASE}/ehr/{}/composition/{vo}", fx.ehr);
    for user in READERS {
        let (status, body) = asked(&fx, &uri, user).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{user}: {body}");
        assert!(naming_it(&fx, user, &vo).await.is_empty(), "{user}");
    }
    delay_register(&fx, 1, r#"{"enabled": false}"#).await;
    for user in READERS {
        let (status, body) = asked(&fx, &uri, user).await;
        assert_eq!(status, StatusCode::OK, "{user}: {body}");
        assert!(!naming_it(&fx, user, &vo).await.is_empty(), "{user}");
    }
}

/// The entry of an export reads the same while a composition is held and after it,
/// with no count and no category.
#[tokio::test]
async fn the_entry_of_an_export_never_changes() {
    let fx = prepared().await;
    delay_register(&fx, 0, BY_HAND).await;
    let uid = inserted(&fx, &fx.ehr).await;
    let export = format!("{EXT}/message/export/{}", fx.ehr);
    let (status, body) = asked(&fx, &export, "root").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let exports = |page: &Value| -> Vec<Value> {
        let extract = |entry: &&Value| entry["items"][0]["rm_type"] == json!("EXTRACT");
        entries(page).into_iter().filter(extract).cloned().collect()
    };
    let whole = exports(&log(&fx, &root(), None).await);
    assert_eq!(whole.len(), 1, "{whole:?}");
    for user in READERS {
        let credential = common::basic_credential(user);
        let before = exports(&log(&fx, &credential, None).await);
        assert_eq!(before.len(), 1, "{user}: {before:?}");
        assert!(before[0]["items"][0].get("categories").is_none());
        assert!(before[0]["outcome"].get("delivered").is_none());
        mark(&fx, object(&uid), true).await;
        assert_eq!(exports(&log(&fx, &credential, None).await), before);
        mark(&fx, object(&uid), false).await;
        assert_eq!(exports(&log(&fx, &credential, None).await), before);
    }
}

/// The stored query of the case below, whose name says what it looks for.
const SCREENING: &str = "org.example::hiv_screening";

/// Asserts that the log reads the name of [`SCREENING`] to `user` when `told`, and
/// else shows it on no path and finds no entry by it; the one entry of the query as
/// they read it, without the name.
async fn the_name_is_read(fx: &Fixture, user: &str, told: bool) -> Value {
    let credential = common::basic_credential(user);
    let page = log(fx, &credential, None).await;
    let query = |entry: &&Value| entry["action"]["value"] == json!("query");
    let found: Vec<Value> = entries(&page).into_iter().filter(query).cloned().collect();
    let [mut entry] = <[Value; 1]>::try_from(found).expect("the one query");
    let name = told.then_some(SCREENING);
    assert_eq!(
        entry["query"]["stored_query"].as_str(),
        name,
        "{user}: {entry}"
    );
    assert_eq!(page.to_string().contains(SCREENING), told, "{user}: {page}");
    let whole = log(fx, &root(), Some("l/action/value = 'query'")).await;
    let whole = entries(&whole)[0];
    for member in ["time_recorded", "action", "purposes"] {
        assert_eq!(entry.get(member), whole.get(member), "{user}: {member}");
    }
    assert_eq!(
        entry["accessor"]["party"], whole["accessor"]["party"],
        "{user}"
    );
    for condition in [
        format!("l/query/stored_query = '{SCREENING}'"),
        "EXISTS l/query/stored_query".to_owned(),
    ] {
        let page = log(fx, &credential, Some(&condition)).await;
        assert_eq!(
            entries(&page).len(),
            usize::from(told),
            "{user}: {condition}: {page}"
        );
    }
    let select = "SELECT l/query/stored_query, l/query FROM ACCESS_LOG_ENTRY l \
                  WHERE l/action/value = 'query'";
    let uri = format!(
        "{BASE}/query/aql?ehr_id={}&q={}",
        fx.ehr,
        urlencoding::encode(select)
    );
    let (status, page) = get(&fx.app, &uri, &credential).await;
    assert_eq!(status, StatusCode::OK, "{user}: {page}");
    assert_eq!(page["rows"][0][0].as_str(), name, "{user}: {page}");
    assert_eq!(
        page["rows"].to_string().contains(SCREENING),
        told,
        "{user}: {page}"
    );
    if let Some(query) = entry["query"].as_object_mut() {
        query.remove("stored_query");
    }
    entry
}

/// An entry of a query stands where a row of the record matched, so where the delay may
/// hold the person reads who asked, when and why and not the name of the stored query,
/// whether or not a document is held (EHDS Art. 3(3) and 9(2)); a representative never
/// reads it, and the controller always does.
#[tokio::test]
async fn the_name_of_a_stored_query_is_the_controllers_to_read() {
    let fx = prepared().await;
    let uid = inserted(&fx, &fx.ehr).await;
    let definition = format!("{BASE}/definition/query/{SCREENING}/1.0.0");
    let aql = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let text = ("text/plain", aql.to_owned());
    let (status, body) = sent(&fx, ("PUT", &definition), "root", None, text).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let run = format!("{BASE}/query/{SCREENING}?ehr_id={}", fx.ehr);
    let (status, body) = asked(&fx, &run, "root").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    the_name_is_read(&fx, BASIC_CHILD, true).await;
    the_name_is_read(&fx, BASIC_PARENT, false).await;

    delay_register(&fx, 0, BY_HAND).await;
    for user in READERS {
        let before = the_name_is_read(&fx, user, false).await;
        mark(&fx, object(&uid), true).await;
        assert_eq!(
            the_name_is_read(&fx, user, false).await,
            before,
            "{user}: held"
        );
        mark(&fx, object(&uid), false).await;
        assert_eq!(
            the_name_is_read(&fx, user, false).await,
            before,
            "{user}: after"
        );
    }
    let whole = log(
        &fx,
        &root(),
        Some(&format!("l/query/stored_query = '{SCREENING}'")),
    )
    .await;
    assert_eq!(entries(&whole).len(), 1, "the controller reads it: {whole}");
}

/// The words of a clinician in an emergency, percent-encoded, and as recorded.
const REASON: (&str, &str) = ("To%20see%20the%20new%20biopsy", "To see the new biopsy");

/// The clinician `dr` reads `uri` in an emergency, for [`REASON`].
async fn in_an_emergency(fx: &Fixture, uri: &str) {
    let request = common::req("GET", uri)
        .auth(&common::basic_credential("dr"))
        .accept("application/json")
        .header("x-purpose-of-use", "ETREAT")
        .header(common::REASON_HEADER, REASON.0)
        .build();
    let (status, body) = common::send_body(&fx.app, request).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
}

/// What `entry` is about: a query, or the class of the object it names.
fn about(entry: &Value) -> &str {
    if entry["action"]["value"] == json!("query") {
        return "query";
    }
    entry["items"][0]["rm_type"].as_str().unwrap_or_default()
}

/// The entries of the emergency accesses as the administrator reads them, once the log
/// holds one about each of `classes`.
async fn emergencies(fx: &Fixture, classes: &[&str]) -> Vec<Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let found = naming_it(fx, "root", &REASON.1.to_lowercase()).await;
        if classes
            .iter()
            .all(|class| found.iter().any(|entry| about(entry) == *class))
        {
            return found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "an entry about each of {classes:?}: {found:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// The entries `whole` as the person reads them, each with who, when and why, and with
/// its grounds and the clinician's words where it names one document or, with the
/// register off, `always`.
async fn grounds_read(fx: &Fixture, whole: &[Value], always: bool) -> Vec<Value> {
    let credential = common::basic_credential(BASIC_CHILD);
    let page = log(fx, &credential, None).await;
    let mut told = Vec::new();
    let mut shown = Vec::new();
    for full in whole {
        let same = |entry: &&Value| entry["uid"] == full["uid"];
        let entry = entries(&page).into_iter().find(same);
        let entry = entry.unwrap_or_else(|| panic!("the entry is shown: {full}"));
        let named = always || about(full) == "COMPOSITION";
        let grounds = entry.get("authorisations");
        assert_eq!(grounds.is_some(), named, "{entry}");
        assert_eq!(entry.to_string().contains(REASON.1), named, "{entry}");
        for member in ["time_recorded", "action", "purposes"] {
            assert_eq!(entry.get(member), full.get(member), "{member}");
        }
        assert_eq!(entry["accessor"]["party"], full["accessor"]["party"]);
        if named {
            told.push(full["uid"]["value"].clone());
        }
        shown.push(entry.clone());
    }
    let select = "SELECT l/uid/value, l/authorisations/reason FROM ACCESS_LOG_ENTRY l";
    let uri = format!(
        "{BASE}/query/aql?ehr_id={}&q={}",
        fx.ehr,
        urlencoding::encode(select)
    );
    let (status, page) = get(&fx.app, &uri, &credential).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let mut selected: Vec<Value> = page["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row[1] == json!(REASON.1))
        .map(|row| row[0].clone())
        .collect();
    selected.sort_by_key(Value::to_string);
    selected.dedup();
    told.sort_by_key(Value::to_string);
    assert_eq!(selected, told, "{page}");
    for condition in [
        "EXISTS l/authorisations".to_owned(),
        format!("l/authorisations/reason = '{}'", REASON.1),
    ] {
        let page = log(fx, &credential, Some(&condition)).await;
        assert_eq!(!entries(&page).is_empty(), always, "{condition}: {page}");
    }
    shown
}

/// An emergency that lifts a directive for one document of several tells of what kind
/// that document is, and the clinician's words may name it, so where the delay may hold
/// the person reads neither of an entry that names no single document: a contribution, an
/// export or a query. One that names a document they may read keeps both, whether or not
/// another is held (EHDS Art. 3(3), 9(2) and 11(5)).
#[tokio::test]
async fn the_grounds_of_an_access_are_read_of_an_entry_that_names_its_document() {
    let fx = prepared().await;
    let (contribution, [open, kept]) = two_in_one(&fx).await;
    let emergency = common::justification(&["ETREAT"], true, &["professional"]);
    common::commit_justified_policy(&fx.svc, &[emergency], &json!({})).await;
    let restriction = common::access_directive("restriction", &[&kept]);
    let settings = common::directive_settings(&[restriction]);
    let ehr = fx.ehr.parse().expect("an EHR id");
    common::commit_access_settings(&fx.svc, ehr, settings).await;

    let aql = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    for uri in [
        format!("{BASE}/ehr/{}/composition/{open}", fx.ehr),
        format!("{BASE}/ehr/{}/contribution/{contribution}", fx.ehr),
        format!("{EXT}/message/export/{}", fx.ehr),
        format!("{BASE}/query/aql?ehr_id={}&q={aql}", fx.ehr),
    ] {
        in_an_emergency(&fx, &uri).await;
    }
    let whole = emergencies(&fx, &["COMPOSITION", "CONTRIBUTION", "EXTRACT", "query"]).await;
    for entry in &whole {
        let lifted = entry["authorisations"].to_string().contains("EHR_ACCESS");
        if ["CONTRIBUTION", "EXTRACT"].contains(&about(entry)) {
            assert!(lifted, "the controller reads the directive: {entry}");
        }
    }

    grounds_read(&fx, &whole, true).await;
    delay_register(&fx, 0, BY_HAND).await;
    let before = grounds_read(&fx, &whole, false).await;
    mark(&fx, &kept, true).await;
    assert_eq!(grounds_read(&fx, &whole, false).await, before, "held");
    mark(&fx, &kept, false).await;
    assert_eq!(grounds_read(&fx, &whole, false).await, before, "after");
}
