// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An event its template asks for exactly once is held to that at a commit over
//! ITS-REST, in every form of the body, while a version stored without it, or
//! with two of it, stays readable, exportable and correctable (#8677).
//!
//! The Web Template has no node for such an event (master04 §"Conditionally
//! Collapsed Wrapper Types"), so a FLAT or STRUCTURED body never names it and
//! the server makes it.

use std::sync::Arc;

use axum::Router;
use ferroehr::service::ehr::scope::Unscoped;
use http::{StatusCode, header};
use openehr_sdt::flat::convert::{composition_to_flat, composition_to_structured};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Map, Value, json};

use crate::common::{self, BASE, req, send};

const CANONICAL: &str = "application/json";
const FLAT: &str = "application/openehr.wt.flat+json";
const STRUCTURED: &str = "application/openehr.wt.structured+json";

/// `OBSERVATION.laboratory_test_result` with one `EVENT[at0002]`, `{1..1}`.
const TEMPLATE: &str = include_str!(
    "../../../../corpus/fixtures/service/knowledge/operational_templates/Virologischer_Befund.opt"
);

fn web_template() -> WebTemplate {
    let opt = openehr_its::opt14::from_xml(TEMPLATE).expect("the template parses");
    build_web_template(&opt).expect("the Web Template builds")
}

/// The committable example of the template, with `count` copies of its event.
fn with_events(wt: &WebTemplate, count: usize) -> Value {
    let mut record = example_composition(wt, DetailLevel::Medium).expect("the example builds");
    let events = events_of(&mut record);
    let event = events.first().cloned().expect("the example holds an event");
    *events = vec![event; count];
    record
}

/// The example with a `HISTORY.summary` in the place of its event, which the
/// reference model allows (`HISTORY` invariant `Events_valid`).
fn with_a_summary(wt: &WebTemplate) -> Value {
    let mut record = with_events(wt, 1);
    let summary = events_of(&mut record)[0]["data"].clone();
    events_of(&mut record).clear();
    history_of(&mut record).insert("summary".to_owned(), summary);
    record
}

/// `record` without the `events` container of its history.
fn without_the_container(mut record: Value) -> Value {
    history_of(&mut record).remove("events").expect("events");
    record
}

/// The history of the one entry of `record` that has one.
fn history_of(record: &mut Value) -> &mut Map<String, Value> {
    record["content"]
        .as_array_mut()
        .expect("content")
        .iter_mut()
        .filter_map(|entry| entry.get_mut("data")?.as_object_mut())
        .find(|history| history.contains_key("events"))
        .expect("a history")
}

/// The events of the one entry of `record` that has a history.
fn events_of(record: &mut Value) -> &mut Vec<Value> {
    record["content"]
        .as_array_mut()
        .expect("content")
        .iter_mut()
        .find_map(|entry| entry.pointer_mut("/data/events"))
        .and_then(Value::as_array_mut)
        .expect("an entry with events")
}

/// Uploads the template and creates an EHR, whose id it returns.
async fn prepared(app: &Router) -> String {
    prepared_with(app, TEMPLATE.to_owned()).await
}

/// An EHR beside the stored `template`.
async fn prepared_with(app: &Router, template: String) -> String {
    let upload = req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(template)
        .build();
    let (status, _h, text) = send(app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let create = req("POST", format!("{BASE}/ehr"))
        .prefer_representation()
        .build();
    let (status, _h, text) = send(app, create).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let ehr: Value = serde_json::from_str(&text).expect("the EHR is JSON");
    ehr["ehr_id"]["value"]
        .as_str()
        .expect("an ehr_id")
        .to_owned()
}

/// The status and body of committing `body` as `form`.
async fn commit(
    app: &Router,
    ehr: &str,
    form: &str,
    wt: &WebTemplate,
    body: &Value,
) -> (StatusCode, String) {
    let request = req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .prefer_representation()
        .header(header::CONTENT_TYPE, form)
        .header(
            header::HeaderName::from_static("openehr-template-id"),
            &wt.template_id,
        )
        .body(body.to_string())
        .build();
    let (status, _h, text) = send(app, request).await;
    (status, text)
}

/// `flat` without the keys whose last segment is `time`.
fn without_times(flat: &Map<String, Value>) -> Value {
    flat.iter()
        .filter(|(key, _)| !key.ends_with("/time"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect::<Map<_, _>>()
        .into()
}

#[tokio::test]
async fn a_commit_is_held_to_the_occurrences_of_a_single_event() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let ehr = prepared(&app).await;
    let wt = web_template();
    let (none, one, two) = (
        with_events(&wt, 0),
        with_events(&wt, 1),
        with_events(&wt, 2),
    );
    let flat = composition_to_flat(&one, &wt).expect("it flattens");
    let flat_none = composition_to_flat(&none, &wt).expect("it flattens");
    let structured = composition_to_structured(&one, &wt).expect("it structures");
    let structured_none = composition_to_structured(&none, &wt).expect("it structures");
    let rows = [
        ("canonical, one event", CANONICAL, one, StatusCode::CREATED),
        (
            "canonical, no event",
            CANONICAL,
            none,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "canonical, no container of events",
            CANONICAL,
            without_the_container(with_events(&wt, 0)),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "canonical, a summary and no container of events",
            CANONICAL,
            without_the_container(with_a_summary(&wt)),
            StatusCode::CREATED,
        ),
        (
            "canonical, a summary and an empty container of events",
            CANONICAL,
            with_a_summary(&wt),
            StatusCode::CREATED,
        ),
        (
            "canonical, two events",
            CANONICAL,
            two,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "FLAT, the event's content",
            FLAT,
            json!(flat),
            StatusCode::CREATED,
        ),
        (
            "FLAT, no time stated",
            FLAT,
            without_times(&flat),
            StatusCode::CREATED,
        ),
        (
            "FLAT, nothing of the event",
            FLAT,
            json!(flat_none),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "STRUCTURED, the event's content",
            STRUCTURED,
            json!(structured),
            StatusCode::CREATED,
        ),
        (
            "STRUCTURED, nothing of the event",
            STRUCTURED,
            json!(structured_none),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, form, body, expected) in rows {
        let (status, text) = commit(&app, &ehr, form, &wt, &body).await;
        println!("{what}: {status}");
        // An absent container is the reference model's to judge (HISTORY
        // `Events_valid`), a second event the template's.
        let named = expected != StatusCode::UNPROCESSABLE_ENTITY
            || text.contains("/events[at0002]")
            || text.contains("Events_valid");
        if status != expected || !named {
            wrong.push(format!(
                "{what}: expected {expected}, answered {status}: {text}"
            ));
        }
        if status == StatusCode::CREATED && form != CANONICAL {
            let mut read = stored(&app, &ehr, &text, form).await;
            println!("  stored events: {}", events_of(&mut read).len());
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The canonical form of the version whose `form` answer is `text`.
async fn stored(app: &Router, ehr: &str, text: &str, form: &str) -> Value {
    let answer: Value = serde_json::from_str(text).expect("the answer is JSON");
    let uid = find_uid(&answer).unwrap_or_else(|| panic!("{form} names a uid: {text}"));
    let request = req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}")).build();
    let (status, _h, text) = send(app, request).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).expect("the COMPOSITION is JSON")
}

/// The first `OBJECT_VERSION_ID` text in `value`.
fn find_uid(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if text.matches("::").count() == 2 => Some(text.clone()),
        Value::Array(members) => members.iter().find_map(find_uid),
        Value::Object(members) => members.values().find_map(find_uid),
        _ => None,
    }
}

/// A version an earlier release took is replayed by an import as it is (RM common
/// `master06-change_control_package.adoc` §Copying), which is how it stands here.
#[tokio::test]
async fn a_version_stored_with_no_or_two_events_is_read_exported_and_corrected() {
    let wt = web_template();
    let (_source_db, source) = common::test_service().await;
    let source_app = common::router_with(common::api_config(false), Arc::clone(&source)).await;
    let ehr = prepared(&source_app).await;
    let whole = with_events(&wt, 1);
    let (status, text) = commit(&source_app, &ehr, CANONICAL, &wt, &whole).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let id = ferroehr::ids::EhrId(ehr.parse().expect("an EHR id"));
    let exported = source.export_ehr(id, &Unscoped).await.expect("it exports");

    for (count, form) in [(0, CANONICAL), (0, FLAT), (2, CANONICAL), (2, FLAT)] {
        let (_db, target) = common::test_service().await;
        let app = common::router_with(common::api_config(false), Arc::clone(&target)).await;
        prepared(&app).await;
        let mut extract = exported.clone();
        set_events(&mut extract, count);
        let extract =
            openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&extract)
                .expect("an EXTRACT");
        target
            .import_ehr(None, extract, &Unscoped)
            .await
            .unwrap_or_else(|e| panic!("{count} events import: {e:?}"));

        let again = target.export_ehr(id, &Unscoped).await.expect("it exports");
        assert_eq!(event_counts(&again), vec![count], "the export keeps them");

        let uid = find_version(&again).expect("a composition version");
        let (status, text) = read(&app, &ehr, &uid, CANONICAL).await;
        assert_eq!(status, StatusCode::OK, "{count} events: {text}");
        let (status, text) = read(&app, &ehr, &uid, FLAT).await;
        assert_eq!(status, StatusCode::OK, "{count} events: {text}");
        // FLAT has no path for a second event, so its content stands beside the
        // first one's, and the body does not go back as one event.
        let held: Value = serde_json::from_str(&text).expect("the FLAT body is JSON");
        let (status, text) = correct(&app, &uid, &ehr, FLAT, &wt, &held).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{count}: {text}");

        let unchanged = with_events(&wt, count);
        let (status, text) = correct(&app, &uid, &ehr, CANONICAL, &wt, &unchanged).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{count}: {text}");
        let body = if form == FLAT {
            json!(composition_to_flat(&whole, &wt).expect("it flattens"))
        } else {
            whole.clone()
        };
        let (status, text) = correct(&app, &uid, &ehr, form, &wt, &body).await;
        assert!(
            status.is_success(),
            "{count} events, corrected as {form}: {status}: {text}"
        );
        let mut corrected = stored(&app, &ehr, &text, form).await;
        assert_eq!(events_of(&mut corrected).len(), 1, "{count}, {form}");
    }
}

/// The status and body of reading the version `uid` as `form`.
async fn read(app: &Router, ehr: &str, uid: &str, form: &str) -> (StatusCode, String) {
    let request = req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}"))
        .header(header::ACCEPT, form)
        .build();
    let (status, _h, text) = send(app, request).await;
    (status, text)
}

/// The status and body of committing `body` as `form` over the version `uid`.
async fn correct(
    app: &Router,
    uid: &str,
    ehr: &str,
    form: &str,
    wt: &WebTemplate,
    body: &Value,
) -> (StatusCode, String) {
    let container = uid.split("::").next().expect("the container id");
    let request = req("PUT", format!("{BASE}/ehr/{ehr}/composition/{container}"))
        .prefer_representation()
        .header(header::IF_MATCH, format!("\"{uid}\""))
        .header(header::CONTENT_TYPE, form)
        .header(
            header::HeaderName::from_static("openehr-template-id"),
            &wt.template_id,
        )
        .body(body.to_string())
        .build();
    let (status, _h, text) = send(app, request).await;
    (status, text)
}

/// Gives every history under `value` `count` copies of its event.
fn set_events(value: &mut Value, count: usize) {
    if let Some(events) = value.get_mut("events").and_then(Value::as_array_mut)
        && let Some(event) = events.first().cloned()
    {
        *events = vec![event; count];
    }
    match value {
        Value::Array(members) => members.iter_mut().for_each(|m| set_events(m, count)),
        Value::Object(members) => members.values_mut().for_each(|m| set_events(m, count)),
        _ => {}
    }
}

/// The number of events of each `HISTORY` under `value`.
fn event_counts(value: &Value) -> Vec<usize> {
    let own = (value.get("_type") == Some(&json!("HISTORY"))).then(|| {
        value
            .get("events")
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    });
    let below: Vec<usize> = match value {
        Value::Array(members) => members.iter().flat_map(event_counts).collect(),
        Value::Object(members) => members.values().flat_map(event_counts).collect(),
        _ => Vec::new(),
    };
    own.into_iter().chain(below).collect()
}

/// The uid of the COMPOSITION version under `value`.
fn find_version(value: &Value) -> Option<String> {
    if value.pointer("/data/_type") == Some(&json!("COMPOSITION")) {
        return value
            .pointer("/uid/value")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    match value {
        Value::Array(members) => members.iter().find_map(find_version),
        Value::Object(members) => members.values().find_map(find_version),
        _ => None,
    }
}

/// The query of the upgrade notes ("An event that changed its name")
/// answers the names of the nodes of a `class` in each version, so two versions of a
/// composition whose `node` was renamed between them stand beside each other.
async fn assert_versions_found(class: &str, node: impl Fn(&mut Value) -> &mut Value) {
    let (_db, app) = common::app(common::api_config(false)).await;
    // A node is renamed only where the template leaves its list of names open (AOM 1.4
    // `c_string.adoc`, `list_open`), so the list of the entry is.
    let closed = "<list>Befund</list>";
    assert_eq!(TEMPLATE.matches(closed).count(), 1, "the name of the entry");
    let template = TEMPLATE.replace(closed, "<list>Befund</list><list_open>true</list_open>");
    let ehr = prepared_with(&app, template.clone()).await;
    let opt = openehr_its::opt14::from_xml(&template).expect("the template parses");
    let wt = build_web_template(&opt).expect("the Web Template builds");
    let named = |name: &str| {
        let mut record = with_events(&wt, 1);
        node(&mut record)["name"] = json!({ "_type": "DV_TEXT", "value": name });
        record
    };
    let (status, text) = commit(&app, &ehr, CANONICAL, &wt, &named("Follow up")).await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    let first: Value = serde_json::from_str(&text).expect("a COMPOSITION");
    let uid = first["uid"]["value"].as_str().expect("a uid").to_owned();
    let object = uid.split("::").next().expect("a container");
    let update = req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .prefer_representation()
        .if_match(format!("\"{uid}\""))
        .header(header::CONTENT_TYPE, CANONICAL)
        .body(named("Baseline").to_string())
        .build();
    let (status, _h, text) = send(&app, update).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let second: Value = serde_json::from_str(&text).expect("a COMPOSITION");

    let id = node(&mut with_events(&wt, 1))["archetype_node_id"].clone();
    let aql = format!(
        "SELECT e/ehr_id/value, v/uid/value, n/name/value \
         FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c CONTAINS {class} n \
         WHERE c/archetype_details/template_id/value = '{}' AND n/archetype_node_id = '{}' \
         ORDER BY v/uid/value",
        wt.template_id,
        id.as_str().expect("a node id"),
    );
    let query = req("POST", format!("{BASE}/query/aql"))
        .json(json!({ "q": aql }).to_string())
        .build();
    let (status, _h, text) = send(&app, query).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let answer: Value = serde_json::from_str(&text).expect("a RESULT_SET");
    let mut rows = answer["rows"].as_array().expect("rows").clone();
    rows.sort_by_key(ToString::to_string);
    assert_eq!(
        rows,
        [
            json!([ehr, uid, "Follow up"]),
            json!([ehr, second["uid"]["value"], "Baseline"]),
        ],
        "{text}"
    );
}

#[tokio::test]
async fn the_versions_of_a_renamed_event_are_found() {
    assert_versions_found("EVENT", |record| &mut events_of(record)[0]).await;
}

#[tokio::test]
async fn the_versions_of_a_renamed_entry_are_found() {
    assert_versions_found("OBSERVATION", |record| {
        let entries = record["content"].as_array_mut().expect("content");
        let mut entries = entries.iter_mut();
        entries
            .find(|entry| entry["_type"] == "OBSERVATION")
            .expect("an OBSERVATION")
    })
    .await;
}
