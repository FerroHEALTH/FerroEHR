// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What RM 1.2.0, BASE 1.3.0 and TERM 3.1.0 add, through the whole server
//! under the default `development` profile: accepted and refused, stored, read
//! back in every format, versioned, queried and carried in an EHR Extract.
//!
//! RM ehr `master00-amendment_record.adoc` (SPECRM-121,
//! `EVALUATION.time_asserted`), RM integration (SPECRM-18,
//! `GENERIC_ENTRY.data` as an `ITEM`), RM demographic (SPECRM-124) and TERM
//! `SupportTerminology/master00-amendment_record.adoc` (SPECTERM-26,
//! SPECTERM-31, SPECTERM-36, SPECPR-274).

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common::{self, BASE, create_ehr, etag_uid, req, send};

const JSON: &str = "application/json";
const XML: &str = "application/xml";
const FLAT: &str = "application/openehr.wt.flat+json";
const STRUCTURED: &str = "application/openehr.wt.structured+json";
const TEMPLATE: &str = "minimal_evaluation.en.v1";

/// The `ARCHETYPED` of an entry of `archetype`, which its root states (RM common
/// `locatable.adoc`, `Archetyped_valid`).
fn archetyped(archetype: &str) -> Value {
    json!({ "_type": "ARCHETYPED", "rm_version": "1.2.0",
        "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } })
}

/// A COMPOSITION of the minimal evaluation template, whose EVALUATION was last
/// asserted at `time`.
fn asserted(time: &Value) -> Value {
    let mut composition: Value = serde_json::from_str(include_str!(
        "../../../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .expect("the fixture is JSON");
    let entry = &mut composition["content"][0];
    entry["archetype_details"] = archetyped("openEHR-EHR-EVALUATION.minimal.v1");
    entry["time_asserted"] = time.clone();
    composition
}

/// [`asserted`] of no template.
fn asserted_freely(time: &Value) -> Value {
    let mut composition = asserted(time);
    composition["archetype_details"]
        .as_object_mut()
        .expect("an ARCHETYPED")
        .remove("template_id");
    composition
}

/// A `DV_DATE_TIME` of `value`.
fn at(value: &str) -> Value {
    json!({ "_type": "DV_DATE_TIME", "value": value })
}

/// A COMPOSITION whose one entry is a `GENERIC_ENTRY` holding `data`, or the
/// `CLUSTER` of the fixture.
fn generic_entry(data: Option<Value>) -> Value {
    let mut composition: Value = serde_json::from_str(include_str!(
        "../../../../corpus/fixtures/composition/generic_entry_dev_surface.json"
    ))
    .expect("the fixture is JSON");
    if let Some(data) = data {
        composition["content"][0]["data"] = data;
    }
    composition
}

/// An `ELEMENT` holding `value`.
fn element(value: &Value) -> Value {
    json!({ "_type": "ELEMENT", "archetype_node_id": "at0001",
        "name": { "_type": "DV_TEXT", "value": "leaf" }, "value": value })
}

/// A coded phrase.
fn phrase(terminology: &str, code: &str) -> Value {
    json!({ "_type": "CODE_PHRASE", "code_string": code,
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
}

/// Commits `body` as a new COMPOSITION of `ehr`: the status, the version uid of
/// one that was created, and what the server said.
async fn commit(
    app: &Router,
    ehr: &str,
    media_type: &str,
    body: String,
) -> (StatusCode, String, String) {
    let mut request = req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .header(header::CONTENT_TYPE, media_type)
        .prefer_representation()
        .body(body);
    if [FLAT, STRUCTURED].contains(&media_type) {
        request = request.header("openehr-template-id", TEMPLATE);
    }
    let (status, headers, said) = send(app, request.build()).await;
    let uid = if status == StatusCode::CREATED {
        etag_uid(&headers)
    } else {
        String::new()
    };
    (status, uid, said)
}

/// [`commit`] of canonical JSON that has to be taken.
async fn committed(app: &Router, ehr: &str, body: &Value) -> String {
    let (status, uid, said) = commit(app, ehr, JSON, body.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    uid
}

/// Commits the canonical `body` as the version after `uid`.
async fn amended(app: &Router, ehr: &str, uid: &str, media_type: &str, body: String) -> String {
    let object = uid.split("::").next().expect("an object id");
    let request = req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .header(header::CONTENT_TYPE, media_type)
        .if_match(format!("\"{uid}\""))
        .body(body);
    let (status, headers, said) = send(app, request.build()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{media_type}: {said}");
    etag_uid(&headers)
}

/// The COMPOSITION version `uid` in `media_type`.
async fn read(app: &Router, ehr: &str, uid: &str, media_type: &str) -> String {
    let request = req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}")).accept(media_type);
    let (status, _, said) = send(app, request.build()).await;
    assert_eq!(status, StatusCode::OK, "{media_type} of {uid}: {said}");
    said
}

/// [`read`] in canonical JSON.
async fn read_json(app: &Router, ehr: &str, uid: &str) -> Value {
    serde_json::from_str(&read(app, ehr, uid, JSON).await).expect("a COMPOSITION")
}

/// The rows of `aql`.
async fn rows(app: &Router, aql: &str) -> Value {
    let request = req("POST", format!("{BASE}/query/aql")).json(json!({ "q": aql }).to_string());
    let (status, mut answer) = common::send_json(app, request.build()).await;
    assert_eq!(status, StatusCode::OK, "{aql}: {answer}");
    answer["rows"].take()
}

/// `document` without the `_uid` the server gave.
fn without_uid(document: Value) -> Value {
    match document {
        Value::Object(members) => members
            .into_iter()
            .filter(|(key, _)| key != "_uid" && !key.ends_with("/_uid"))
            .map(|(key, value)| (key, without_uid(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(items) => items.into_iter().map(without_uid).collect(),
        other => other,
    }
}

/// Every value under a key `name`, or a FLAT key that ends in it.
fn found<'a>(document: &'a Value, name: &str, out: &mut Vec<&'a Value>) {
    match document {
        Value::Object(members) => {
            for (key, value) in members {
                if key == name || key.ends_with(&format!("/{name}")) {
                    out.push(value);
                } else {
                    found(value, name, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| found(item, name, out)),
        _ => {}
    }
}

/// RM ehr master08 §Evaluation: "a new Version may update or re-assert only
/// some of the Evaluations". Each version keeps its own time, sent in each
/// format and read back in each.
#[tokio::test]
async fn the_time_an_evaluation_was_asserted_is_kept_in_every_format_and_version() {
    let (_db, app) = common::test_router().await;
    let template =
        include_str!("../../../../corpus/fixtures/service/knowledge/opt/minimal_evaluation.opt");
    let upload = req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, XML)
        .body(template);
    let (status, _, said) = send(&app, upload.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let ehr = create_ehr(&app).await;

    // Whole, and as precise as it was stated.
    let first = at("2026-11-03T09:15:00.120+01:00");
    let later = at("2026-12-01");
    let mut stated = first.clone();
    stated["magnitude_status"] = json!("<");
    let v1 = committed(&app, &ehr, &asserted(&stated)).await;
    let v2 = {
        let mut body = read_json(&app, &ehr, &v1).await;
        assert_eq!(body["content"][0]["time_asserted"], stated, "JSON");
        body["content"][0]["time_asserted"] = later.clone();
        amended(&app, &ehr, &v1, JSON, body.to_string()).await
    };
    let xml = read(&app, &ehr, &v2, XML).await;
    assert!(
        xml.contains("<time_asserted") && xml.contains("2026-12-01"),
        "{xml}"
    );
    let xml = xml.replace("2026-12-01", "2026-12-02T08:00:00Z");
    let v3 = amended(&app, &ehr, &v2, XML, xml).await;
    let last = at("2026-12-02T08:00:00Z");
    for (uid, time) in [(&v1, &stated), (&v2, &later), (&v3, &last)] {
        let body = read_json(&app, &ehr, uid).await;
        assert_eq!(&body["content"][0]["time_asserted"], time, "{uid}");
    }

    for (media_type, version, time, text) in [
        (FLAT, &v1, &stated, "2026-11-03T09:15:00.120+01:00"),
        (FLAT, &v3, &last, "2026-12-02T08:00:00Z"),
        (STRUCTURED, &v1, &stated, "2026-11-03T09:15:00.120+01:00"),
        (STRUCTURED, &v3, &last, "2026-12-02T08:00:00Z"),
    ] {
        let simplified = read(&app, &ehr, version, media_type).await;
        let document: Value = serde_json::from_str(&simplified).expect("a JSON document");
        let mut times = Vec::new();
        found(&document, "_time_asserted", &mut times);
        assert_eq!(times.len(), 1, "{media_type}: {simplified}");
        assert!(
            times[0].to_string().contains(text),
            "{media_type}: {simplified}"
        );
        let again = without_uid(document).to_string();
        let (status, uid, said) = commit(&app, &ehr, media_type, again).await;
        assert_eq!(status, StatusCode::CREATED, "{media_type}: {said}");
        let body = read_json(&app, &ehr, &uid).await;
        assert_eq!(&body["content"][0]["time_asserted"], time, "{media_type}");
    }
}

/// The attribute is a `DV_DATE_TIME`, and what is none is refused.
#[tokio::test]
async fn a_time_asserted_that_is_no_date_time_is_refused() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    // A value breaks an invariant of the RM; another class or a list is no such document.
    let (invalid, malformed) = (StatusCode::UNPROCESSABLE_ENTITY, StatusCode::BAD_REQUEST);
    for (wrong, answer, rule) in [
        (at("2026-13-01T00:00:00Z"), invalid, "Value_valid"),
        (at(""), invalid, "Value_valid"),
        (
            json!({ "_type": "DV_DATE", "value": "2026-12-01" }),
            malformed,
            "DV_DATE_TIME",
        ),
        (
            json!([at("2026-12-01T00:00:00Z")]),
            malformed,
            "time_asserted",
        ),
    ] {
        let body = asserted_freely(&wrong).to_string();
        let (status, _, said) = commit(&app, &ehr, JSON, body).await;
        assert_eq!(status, answer, "{wrong}: {said}");
        assert!(said.contains(rule), "{wrong}: {said}");
    }
    // The same body with a right time is taken, so the time is what was refused.
    committed(&app, &ehr, &asserted_freely(&at("2026-12-01T00:00:00Z"))).await;
}

/// AQL compares and orders the time as the instant it is (QUERY master03
/// §WHERE, §ORDER BY), and answers it whole and by its value.
#[tokio::test]
async fn aql_reads_filters_and_orders_by_the_time_asserted() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    // In time, and in the reverse order of their text.
    let times = [
        "2026-03-01T10:00:00+05:00",
        "2026-03-01T07:00:00Z",
        "2026-03-01T06:30:00-02:00",
    ];
    for time in [times[1], times[2], times[0]] {
        // The declared class needs no `_type` (ITS-JSON).
        committed(&app, &ehr, &asserted_freely(&json!({ "value": time }))).await;
    }
    let mut unstated = asserted_freely(&Value::Null);
    let entry = unstated["content"][0].as_object_mut().expect("an entry");
    entry.remove("time_asserted");
    committed(&app, &ehr, &unstated).await;

    let from = "FROM EHR e CONTAINS COMPOSITION c CONTAINS EVALUATION v";
    let time = "v/time_asserted/value";
    let ordered = |rows: &[&str]| json!(rows.iter().map(|row| json!([row])).collect::<Vec<_>>());
    for (clause, expected) in [
        (
            format!("WHERE EXISTS {time} ORDER BY {time} ASC"),
            times.to_vec(),
        ),
        (
            format!("WHERE EXISTS {time} ORDER BY {time} DESC"),
            vec![times[2], times[1], times[0]],
        ),
        (
            format!("WHERE {time} > '2026-03-01T06:00:00Z' ORDER BY {time} ASC"),
            vec![times[1], times[2]],
        ),
        (
            format!("WHERE {time} = '2026-03-01T05:00:00Z'"),
            vec![times[0]],
        ),
    ] {
        let found = rows(&app, &format!("SELECT {time} {from} {clause}")).await;
        assert_eq!(found, ordered(&expected), "{clause}");
    }
    let whole = format!("SELECT v/time_asserted {from} WHERE {time} < '2026-03-01T06:00:00Z'");
    assert_eq!(rows(&app, &whole).await, json!([[at(times[0])]]));
    let none = format!("SELECT v/archetype_node_id {from} WHERE NOT EXISTS v/time_asserted");
    assert_eq!(
        rows(&app, &none).await,
        json!([["openEHR-EHR-EVALUATION.minimal.v1"]])
    );
}

/// RM ehr `action.adoc` (SPECRM-100): an unknown time is the last known moment
/// with a `magnitude_status` of `<`, which is kept and can be asked for.
#[tokio::test]
async fn an_action_at_an_unknown_time_stays_one() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let mut body = asserted_freely(&at("2026-12-01"));
    let entry = &mut body["content"][0];
    entry["_type"] = json!("ACTION");
    entry["archetype_node_id"] = json!("openEHR-EHR-ACTION.minimal.v1");
    entry["archetype_details"] = archetyped("openEHR-EHR-ACTION.minimal.v1");
    let members = entry.as_object_mut().expect("an entry");
    members.remove("time_asserted");
    let data = members.remove("data").expect("the data");
    members.insert("description".to_owned(), data);
    members.insert(
        "ism_transition".to_owned(),
        json!({ "_type": "ISM_TRANSITION", "current_state": { "_type": "DV_CODED_TEXT",
            "value": "completed", "defining_code": phrase("openehr", "532") } }),
    );
    let known = at("2026-12-01T10:00:00Z");
    let mut unknown = known.clone();
    unknown["magnitude_status"] = json!("<");
    for time in [&known, &unknown] {
        body["content"][0]["time"] = time.clone();
        let uid = committed(&app, &ehr, &body).await;
        let stored = read_json(&app, &ehr, &uid).await;
        assert_eq!(&stored["content"][0]["time"], time);
    }
    let aql = "SELECT a/time FROM EHR e CONTAINS COMPOSITION c CONTAINS ACTION a \
               WHERE a/time/magnitude_status = '<'";
    assert_eq!(rows(&app, aql).await, json!([[unknown]]));
}

/// RM integration: the `data` of a `GENERIC_ENTRY` is an `ITEM`, so a `CLUSTER` or an
/// `ELEMENT` and none of the item structures RM 1.1.0 had there.
#[tokio::test]
async fn a_generic_entry_holds_a_cluster_or_an_element() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let leaf = element(&json!({ "_type": "DV_TEXT", "value": "alone" }));
    for (data, path, value) in [
        (None, "g/data/items[at0001]/value/value", "x"),
        (Some(leaf), "g/data/value/value", "alone"),
    ] {
        let body = generic_entry(data);
        let uid = committed(&app, &ehr, &body).await;
        let entry = &body["content"][0];
        assert_eq!(&read_json(&app, &ehr, &uid).await["content"][0], entry);
        let xml = read(&app, &ehr, &uid, XML).await;
        let next = amended(&app, &ehr, &uid, XML, xml).await;
        assert_eq!(&read_json(&app, &ehr, &next).await["content"][0], entry);
        let aql = format!(
            "SELECT {path} FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS GENERIC_ENTRY g[openEHR-EHR-GENERIC_ENTRY.msg.v1] WHERE {path} = '{value}'"
        );
        assert_eq!(rows(&app, &aql).await, json!([[value]]), "{path}");
    }

    let tree = json!({ "_type": "ITEM_TREE", "archetype_node_id": "at0000",
        "name": { "_type": "DV_TEXT", "value": "tree" } });
    let mut entry_like = generic_entry(None);
    entry_like["content"][0]["subject"] = json!({ "_type": "PARTY_SELF" });
    let mut view = generic_entry(None);
    view["content"] = json!([{ "_type": "VIEW_SECTION", "archetype_node_id": "at0009",
        "name": { "_type": "DV_TEXT", "value": "a class RM 1.2.0 does not have" } }]);
    // The class RM 1.1.0 took is well-formed by the published ITS-JSON schema, and the RM
    // refuses it; an unknown member or class is no canonical JSON.
    let (invalid, malformed) = (StatusCode::UNPROCESSABLE_ENTITY, StatusCode::BAD_REQUEST);
    for (refused, answer, rule) in [
        (generic_entry(Some(tree)), invalid, "ITEM_TREE"),
        (
            entry_like,
            malformed,
            "unknown field `subject` on `GENERIC_ENTRY`",
        ),
        (view, malformed, "VIEW_SECTION"),
    ] {
        let (status, _, said) = commit(&app, &ehr, JSON, refused.to_string()).await;
        assert_eq!(status, answer, "{rule}: {said}");
        assert!(said.contains(rule), "{rule}: {said}");
    }
}

/// A `GENERIC_ENTRY` of a template is written and read in FLAT and STRUCTURED
/// (Simplified Formats master04 §Field Identifiers), and has no attribute of an
/// ENTRY there or in the canonical COMPOSITION (RM integration master02).
#[tokio::test]
async fn a_generic_entry_of_a_template_is_written_in_the_simplified_formats() {
    let (_db, app) = common::test_router().await;
    let template =
        include_str!("../../../../corpus/fixtures/service/knowledge/opt/minimal_evaluation.opt")
            .replace("EVALUATION", "GENERIC_ENTRY")
            .replace("ITEM_TREE", "CLUSTER");
    // `CLUSTER.items` is 1..1 where `ITEM_TREE.items` is 0..1.
    let name = "<rm_attribute_name>items</rm_attribute_name>";
    let (before, items) = template.split_once(name).expect("the items");
    let items = items.replacen("<lower>0</lower>", "<lower>1</lower>", 1);
    let upload = req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, XML)
        .body(format!("{before}{name}{items}"));
    let (status, _, said) = send(&app, upload.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let ehr = create_ehr(&app).await;

    let mut body = asserted(&Value::Null);
    let mut data = body["content"][0]["data"].take();
    data["_type"] = json!("CLUSTER");
    body["content"] = json!([{ "_type": "GENERIC_ENTRY",
        "name": { "_type": "DV_TEXT", "value": "Minimal" },
        "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.minimal.v1",
        "archetype_details": archetyped("openEHR-EHR-GENERIC_ENTRY.minimal.v1"),
        "data": data }]);
    let uid = committed(&app, &ehr, &body).await;
    for media_type in [FLAT, STRUCTURED] {
        let simplified = read(&app, &ehr, &uid, media_type).await;
        let document = serde_json::from_str(&simplified).expect("a JSON document");
        let again = without_uid(document).to_string();
        let (status, built, said) = commit(&app, &ehr, media_type, again).await;
        assert_eq!(status, StatusCode::CREATED, "{media_type}: {said}");
        let stored = read_json(&app, &ehr, &built).await;
        let entry = &stored["content"][0];
        assert_eq!(entry["_type"], "GENERIC_ENTRY", "{media_type}");
        for absent in ["subject", "language", "encoding"] {
            assert!(entry.get(absent).is_none(), "{media_type}: {entry}");
        }
        assert_eq!(
            entry["data"]["items"][0]["value"], body["content"][0]["data"]["items"][0]["value"],
            "{media_type}"
        );
    }
}

/// RM 1.2.0 takes `reverse_relationships` from the PARTY (SPECRM-124): the
/// server computes them, so a party that states them is refused.
#[tokio::test]
async fn a_party_states_no_reverse_relationships() {
    let (_db, app) = common::test_router().await;
    let mut person: Value = serde_json::from_str(include_str!(
        "../../../../corpus/fixtures/demographic/person.archetyped_full.json"
    ))
    .expect("the fixture is JSON");
    let create = |body: &Value| {
        req("POST", format!("{BASE}/demographic/person"))
            .json(body.to_string())
            .build()
    };
    person["reverse_relationships"] = json!([{ "_type": "LOCATABLE_REF", "namespace": "demographic",
        "type": "PARTY_RELATIONSHIP", "id": { "_type": "OBJECT_VERSION_ID",
            "value": "3fa85f64-5717-4562-b3fc-2c963f66afa6::example.org::1" } }]);
    let (status, _, said) = send(&app, create(&person)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
    assert!(said.contains("reverse_relationships"), "{said}");
    let members = person.as_object_mut().expect("a PERSON");
    members.remove("reverse_relationships");
    let (status, _, said) = send(&app, create(&person)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

/// The codes TERM 3.1.0 adds are taken where the RM reads their group, and the
/// next code is not.
#[tokio::test]
async fn the_codes_of_the_support_terminology_are_taken() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let mapped = |code: &str| {
        json!({ "_type": "DV_TEXT", "value": "(not available)", "mappings": [{
            "_type": "TERM_MAPPING", "match": "=",
            "purpose": { "_type": "DV_CODED_TEXT", "value": "purpose",
                "defining_code": phrase("openehr", code) },
            "target": phrase("ICD10", "I10") }] })
    };
    let image = |media_type: &str| {
        json!({ "_type": "DV_MULTIMEDIA", "size": 1,
            "media_type": phrase("IANA_media-types", media_type),
            "uri": { "_type": "DV_URI", "value": "https://example.org/image" } })
    };
    let of_language = |code: &str| {
        let mut body = generic_entry(None);
        body["language"] = phrase("ISO_639-1", code);
        body
    };
    let holding = |value: &Value| generic_entry(Some(element(value)));
    for body in [
        holding(&mapped("672")),
        holding(&mapped("673")),
        holding(&image("application/dicom")),
        holding(&image("application/dicom+json")),
        of_language("pt-pt"),
        of_language("ro-md"),
        // SPECTERM-36 deprecates these and keeps them in the set.
        of_language("ji"),
        of_language("ro-mo"),
    ] {
        let uid = committed(&app, &ehr, &body).await;
        let stored = read_json(&app, &ehr, &uid).await;
        assert_eq!(stored["content"], body["content"]);
        assert_eq!(stored["language"], body["language"]);
    }
    for body in [
        holding(&mapped("674")),
        holding(&image("application/no-such-type")),
        of_language("xx-yy"),
    ] {
        let (status, _, said) = commit(&app, &ehr, JSON, body.to_string()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    }
}

/// An EHR Extract carries what RM 1.2.0 adds to another CDR, and changes
/// nothing but the namespace of its references (RM common master06 §Copying).
#[tokio::test]
async fn an_extract_carries_the_additions() {
    let (_source_db, source) = common::test_router().await;
    let ehr = create_ehr(&source).await;
    let mut kept = Vec::new();
    for body in [
        asserted_freely(&at("2026-11-03T09:15:00+01:00")),
        generic_entry(None),
    ] {
        let uid = committed(&source, &ehr, &body).await;
        kept.push((read_json(&source, &ehr, &uid).await, uid));
    }
    let export = common::get(&common::full(&format!("/message/export/{ehr}")));
    let (status, _, extract) = send(&source, export).await;
    assert_eq!(status, StatusCode::OK, "{extract}");

    let (_target_db, target) = common::test_router().await;
    let import = req("POST", common::full("/message/import")).json(extract);
    let (status, _, said) = send(&target, import.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    for (mut body, uid) in kept {
        // RM ehr_extract master09 §Creation Semantics: a reference of the content is
        // rewritten to the namespace "local".
        if let Some(namespace) = body.pointer_mut("/composer/external_ref/namespace") {
            *namespace = json!("local");
        }
        assert_eq!(read_json(&target, &ehr, &uid).await, body, "{uid}");
    }
}

/// The minimal evaluation template as `id`, whose COMPOSITION is written in the
/// language `tag`.
fn template_in(id: &str, tag: &str) -> String {
    let interval = "<lower_included>true</lower_included><upper_included>true</upper_included>\
        <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
        <lower>1</lower><upper>1</upper>";
    let language = format!(
        "<attributes xsi:type=\"C_SINGLE_ATTRIBUTE\"><rm_attribute_name>language</rm_attribute_name>\
         <existence>{interval}</existence><children xsi:type=\"C_CODE_PHRASE\">\
         <rm_type_name>CODE_PHRASE</rm_type_name><occurrences>{interval}</occurrences><node_id/>\
         <terminology_id><value>ISO_639-1</value></terminology_id><code_list>{tag}</code_list>\
         </children></attributes>"
    );
    let root = "<node_id>at0000</node_id>";
    include_str!("../../../../corpus/fixtures/service/knowledge/opt/minimal_evaluation.opt")
        .replace(TEMPLATE, id)
        .replacen(root, &format!("{root}{language}"), 1)
}

/// A template that lists a language takes it in any case and no other one: "Tags
/// are case-insensitive" (TERM `languages`), and AOM 1.4 `c_coded_text.adoc`
/// lists the codes that are allowed. What was sent is what is stored, and AQL
/// compares the text of it.
#[tokio::test]
async fn a_template_that_lists_a_language_takes_it_in_any_case() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    for (id, listed) in [
        ("minimal_language.upper.v1", "pt-PT"),
        ("minimal_language.lower.v1", "pt-pt"),
    ] {
        let upload = req("POST", format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, XML)
            .body(template_in(id, listed));
        let (status, _, said) = send(&app, upload.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let written = |tag: &str| {
            let mut body = asserted(&at("2026-12-01T00:00:00Z"));
            body["archetype_details"]["template_id"]["value"] = json!(id);
            body["language"] = phrase("ISO_639-1", tag);
            body
        };
        for tag in ["pt-PT", "pt-pt"] {
            let uid = committed(&app, &ehr, &written(tag)).await;
            let stored = read_json(&app, &ehr, &uid).await;
            assert_eq!(stored["language"], phrase("ISO_639-1", tag), "{id}");
        }
        let (status, _, said) = commit(&app, &ehr, JSON, written("pt-br").to_string()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{id}: {said}");
        assert!(said.contains("'pt-br' is not in the constrained"), "{said}");
    }
    let found = rows(
        &app,
        "SELECT c/language/code_string FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/language/code_string = 'pt-PT'",
    );
    assert_eq!(found.await, json!([["pt-PT"], ["pt-PT"]]));
}

/// RM data structures `history.adoc`, `Events_valid`: a HISTORY beside a
/// `summary` needs no event. An empty list is taken and read back as no member
/// (ITS-REST overview, `Resources.md`: an empty list SHOULD be absent).
#[tokio::test]
async fn a_history_with_a_summary_and_no_event_is_taken() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let named = |class: &str, node: &str| {
        json!({ "_type": class, "archetype_node_id": node,
            "name": { "_type": "DV_TEXT", "value": "part" } })
    };
    let mut history = named("HISTORY", "at0001");
    history["origin"] = at("2026-12-01T00:00:00Z");
    history["events"] = json!([]);
    let mut body = asserted_freely(&at("2026-12-01T00:00:00Z"));
    let entry = &mut body["content"][0];
    entry["_type"] = json!("OBSERVATION");
    entry["archetype_node_id"] = json!("openEHR-EHR-OBSERVATION.minimal.v1");
    entry["archetype_details"] = archetyped("openEHR-EHR-OBSERVATION.minimal.v1");
    entry["data"] = history;
    entry
        .as_object_mut()
        .expect("an OBSERVATION")
        .remove("time_asserted");

    let (status, _, said) = commit(&app, &ehr, JSON, body.to_string()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    assert!(said.contains("Events_valid"), "{said}");

    body["content"][0]["data"]["summary"] = named("ITEM_TREE", "at0002");
    let uid = committed(&app, &ehr, &body).await;
    let stored = read_json(&app, &ehr, &uid).await;
    let history = &stored["content"][0]["data"];
    assert_eq!(history["summary"], named("ITEM_TREE", "at0002"));
    assert!(history.get("events").is_none(), "{history}");
    let xml = read(&app, &ehr, &uid, XML).await;
    assert!(
        xml.contains("<summary") && !xml.contains("<events"),
        "{xml}"
    );
}
