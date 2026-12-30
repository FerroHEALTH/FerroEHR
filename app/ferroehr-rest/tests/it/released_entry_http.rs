// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GENERIC_ENTRY.data` in the form of RM 1.1.0, over HTTP and a real
//! `PostgreSQL`: written under `stable`, refused under `development`, and read
//! under both.
//!
//! RM 1.1.0 types the attribute `ITEM_TREE`, RM 1.2.0 `ITEM`
//! (`docs/specs/openehr/RM/docs/integration/master00-amendment_record.adoc`,
//! SPECRM-18). No openEHR spec governs the choice of a release at run time: our
//! own design.

use axum::Router;
use ferroehr::config::profile::SpecProfile;
use http::StatusCode;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use serde_json::{Value, json};

use crate::common::{self, BASE, EXT, send_body};

/// The text the one leaf of [`released`] holds.
const LEAF: &str = "synthetic result";

/// When the context of [`with_context`] started, and the query that finds it.
const STARTED: &str = "2026-12-01T09:00:00Z";
const STARTS: &str = "SELECT c/context/start_time/value FROM EHR e CONTAINS COMPOSITION c";

/// A signature a client gave.
const SIGNED: &str = "client-signature";

/// A COMPOSITION whose `GENERIC_ENTRY` holds an `ITEM_TREE`.
fn released() -> Value {
    let text = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    let code = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
    };
    json!({
        "_type": "COMPOSITION",
        "name": text("released surface"),
        "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-COMPOSITION.encounter.v1" },
            "rm_version": "1.1.0" },
        "language": code("ISO_639-1", "en"),
        "territory": code("ISO_3166-1", "NL"),
        "category": { "_type": "DV_CODED_TEXT", "value": "event",
                      "defining_code": code("openehr", "433") },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "conformance tester" },
        "content": [{
            "_type": "GENERIC_ENTRY",
            "name": text("entry"),
            "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.msg.v1",
            "archetype_details": { "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                                  "value": "openEHR-EHR-GENERIC_ENTRY.msg.v1" },
                "rm_version": "1.1.0" },
            "data": { "_type": "ITEM_TREE", "name": text("tree"),
                "archetype_node_id": "at0000",
                "items": [{ "_type": "ELEMENT", "name": text("leaf"),
                    "archetype_node_id": "at0001", "value": text(LEAF) }] }
        }]
    })
}

/// [`released`] in the form of RM 1.2.0, a `CLUSTER`.
fn later() -> Value {
    let mut body = released();
    body["content"][0]["data"]["_type"] = json!("CLUSTER");
    body
}

/// A CONTRIBUTION that creates `data` whole.
fn contribution(data: &Value) -> Value {
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
    };
    let audit = json!({ "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "conformance tester" } });
    json!({ "_type": "CONTRIBUTION", "audit": audit,
        "versions": [{ "_type": "ORIGINAL_VERSION", "commit_audit": audit,
            "lifecycle_state": coded("532", "complete"), "data": data }] })
}

/// `body` posted to `to` as `media_type`, its lifecycle state `state`.
async fn post(
    app: &Router,
    to: &str,
    (media_type, state): (&str, &str),
    body: String,
) -> (StatusCode, String) {
    let request = common::req("POST", to)
        .header("content-type", media_type)
        .header(
            "openehr-version",
            format!("lifecycle_state.code_string=\"{state}\""),
        )
        .prefer_representation()
        .body(body);
    send_body(app, request.build()).await
}

/// `uri` read as `media_type`.
async fn read(app: &Router, uri: &str, media_type: &str) -> String {
    let (status, said) = send_body(app, common::req("GET", uri).accept(media_type).build()).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {said}");
    said
}

/// The leaves an AQL path through the entry's `data` finds.
async fn leaves(app: &Router) -> Value {
    let q = "SELECT g/data/items[at0001]/value/value FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS GENERIC_ENTRY g";
    rows(app, q).await
}

/// Under `stable` the form of RM 1.1.0 is stored by each door and read as it was
/// sent; a server that then runs `development` reads it still, and writes none.
#[tokio::test]
async fn the_released_generic_entry_is_written_under_stable_and_read_under_both() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let (whole, json_type) = (("application/json", "532"), "application/json");

    let (status, said) = post(&stable, &compositions, whole, released().to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let stored: Value = serde_json::from_str(&said).expect("the COMPOSITION");
    assert_eq!(stored["content"], released()["content"], "stored as sent");
    let uid = stored["uid"]["value"].as_str().expect("a uid");
    let (at, versioned) = (
        format!("{compositions}/{uid}"),
        format!(
            "{BASE}/ehr/{ehr}/versioned_composition/{}/version/{uid}",
            uid.split("::").next().expect("an object id")
        ),
    );
    for app in [&stable, &development] {
        let body: Value =
            serde_json::from_str(&read(app, &at, json_type).await).expect("a document");
        assert_eq!(body["content"], released()["content"]);
        for uri in [&at, &versioned] {
            let xml = read(app, uri, "application/xml").await;
            assert!(xml.contains(LEAF), "{uri}: {xml}");
        }
        assert_eq!(leaves(app).await, json!([[LEAF]]));
    }

    let sent_as_xml = read(&stable, &at, "application/xml").await;
    let mut draft = released();
    draft.as_object_mut().expect("an object").remove("composer");
    let member = contribution(&released()).to_string();
    for (to, how, body) in [
        (&compositions, ("application/xml", "532"), sent_as_xml),
        (
            &compositions,
            ("application/json", "553"),
            draft.to_string(),
        ),
        (&contributions, whole, member.clone()),
    ] {
        let (status, said) = post(&stable, to, how, body).await;
        assert_eq!(status, StatusCode::CREATED, "{to} {how:?}: {said}");
    }
    assert_eq!(
        leaves(&stable).await,
        json!([[LEAF], [LEAF], [LEAF], [LEAF]])
    );

    for (to, state, body) in [
        (&compositions, "532", released().to_string()),
        (&compositions, "553", draft.to_string()),
        (&contributions, "532", member),
    ] {
        let (status, said) = post(&development, to, (json_type, state), body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{to}: {said}");
        for named in ["data", "RM 1.1.0", "`development` (RM 1.2.0)"] {
            assert!(said.contains(named), "{named}: {said}");
        }
    }
    let (status, said) = post(&development, &compositions, whole, later().to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

/// RM common master06 §The Copy Operation: one version is the unit of copying
/// and "is never modified". An extract of both forms is imported whole, and the
/// answer counts the version a commit would have refused.
#[tokio::test]
async fn an_extract_of_both_forms_is_imported_and_the_refused_one_is_told() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let source = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let whole = ("application/json", "532");
    for (app, body) in [(&stable, released()), (&source, later())] {
        let (status, said) = post(app, &compositions, whole, body.to_string()).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
    }
    let exported = read(
        &source,
        &format!("{EXT}/message/export/{ehr}"),
        "application/json",
    )
    .await;

    // The same two versions in canonical XML: the typed extract writes one form alone,
    // so the class of one is named in the text.
    let typed = openehr_its::json::from_canonical_json::<Extract>(
        &exported.replace("ITEM_TREE", "CLUSTER"),
    )
    .expect("the EXTRACT");
    let xml = openehr_its::xml::runtime::to_xml(
        &typed,
        "extract",
        openehr_its::xml::runtime::Namespace::V2,
    )
    .expect("the XML");
    let [later_class, released_class] =
        ["CLUSTER", "ITEM_TREE"].map(|c| format!("xsi:type=\"{c}\""));
    assert_eq!(xml.matches(&later_class).count(), 2, "{xml}");
    let mixed = xml.replacen(&later_class, &released_class, 1);

    for (media_type, extract) in [("application/json", exported), ("application/xml", mixed)] {
        let other = common::test_db().await;
        let target = common::router_for_profile(SpecProfile::Development, &other.pool()).await;
        let request = common::req("POST", format!("{EXT}/message/import"))
            .header("content-type", media_type)
            .body(extract);
        let (status, headers, said) = common::send(&target, request.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{media_type}: {said}");
        assert_eq!(headers["ferroehr-notices"], "template-refused=1", "{said}");
        assert_eq!(
            leaves(&target).await,
            json!([[LEAF], [LEAF]]),
            "{media_type}"
        );
        let mut told = 0;
        let uids = rows(
            &target,
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
        )
        .await;
        for row in uids.as_array().expect("rows") {
            let uid = row[0].as_str().expect("a uid");
            let notices = format!("{EXT}/ehr/{ehr}/composition/{uid}/notices");
            let listed = read(&target, &notices, "application/json").await;
            told += usize::from(listed.contains("RM 1.1.0"));
        }
        assert_eq!(told, 1, "the notice of one version names the release");
    }
}

/// The rows `q` answers.
async fn rows(app: &Router, q: &str) -> Value {
    let query =
        common::req("POST", format!("{BASE}/query/aql")).json(json!({ "q": q }).to_string());
    let (status, answer) = common::send_json(app, query.build()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["rows"].clone()
}

/// [`released`] with a context.
fn with_context() -> Value {
    let mut body = released();
    body["context"] = json!({ "_type": "EVENT_CONTEXT",
        "start_time": { "_type": "DV_DATE_TIME", "value": STARTED },
        "setting": { "_type": "DV_CODED_TEXT", "value": "other care",
            "defining_code": { "_type": "CODE_PHRASE", "code_string": "238",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } } });
    body
}

/// `composition` without the `_type` of the objects whose class RM 1.1.0 declares.
fn unnamed(mut composition: Value) -> Value {
    for at in ["/context", "/content/0/data"] {
        let object = composition.pointer_mut(at).and_then(Value::as_object_mut);
        let class = object.expect("an object").remove("_type");
        assert!(class.is_some(), "{at} named its class");
    }
    composition
}

/// ITS-REST overview, Resources, JSON Format: `_type` is needed where the declared
/// class is abstract or another one. RM 1.1.0 integration, `GENERIC_ENTRY`, declares
/// `data` an `ITEM_TREE`, so a sender may leave it out, and a query finds the
/// document all the same, whichever door it came by.
#[tokio::test]
async fn a_released_entry_that_names_no_class_is_found_by_a_query() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let whole = unnamed(with_context());
    let mut draft = whole.clone();
    draft.as_object_mut().expect("an object").remove("composer");
    let mut drafted = contribution(&draft);
    drafted["versions"][0]["lifecycle_state"]["value"] = json!("incomplete");
    drafted["versions"][0]["lifecycle_state"]["defining_code"]["code_string"] = json!("553");
    let mut found = Vec::new();
    for (to, state, body) in [
        (&compositions, "532", &whole),
        (&contributions, "532", &contribution(&whole)),
        (&compositions, "553", &draft),
        (&contributions, "553", &drafted),
    ] {
        let (status, said) = post(&stable, to, ("application/json", state), body.to_string()).await;
        assert_eq!(status, StatusCode::CREATED, "{to} {state}: {said}");
        found.push(json!([LEAF]));
        assert_eq!(leaves(&stable).await, json!(found), "{to} {state}");
    }
    let started = json!(vec![json!([STARTED]); found.len()]);
    assert_eq!(rows(&stable, STARTS).await, started);

    let export = format!("{EXT}/message/export/{ehr}");
    let mut extract: Value =
        serde_json::from_str(&read(&stable, &export, "application/json").await)
            .expect("the EXTRACT");
    assert_eq!(forget_classes(&mut extract), found.len());
    for profile in [SpecProfile::Stable, SpecProfile::Development] {
        let other = common::test_db().await;
        let target = common::router_for_profile(profile, &other.pool()).await;
        let import = format!("{EXT}/message/import");
        let how = ("application/json", "532");
        let (status, said) = post(&target, &import, how, extract.to_string()).await;
        assert_eq!(status, StatusCode::CREATED, "{profile}: {said}");
        assert_eq!(leaves(&target).await, json!(found), "{profile}");
        assert_eq!(rows(&target, STARTS).await, started, "{profile}");
    }
}

/// Takes the class out of every COMPOSITION in `value`, its context and the `data`
/// of its entry, and counts them.
fn forget_classes(value: &mut Value) -> usize {
    if value["_type"] == "COMPOSITION" {
        *value = unnamed(value.take());
        value.as_object_mut().expect("an object").remove("_type");
        return 1;
    }
    match value {
        Value::Object(members) => members.values_mut().map(forget_classes).sum(),
        Value::Array(items) => items.iter_mut().map(forget_classes).sum(),
        _ => 0,
    }
}

/// The text of RM 1.1.0 (ehr, §Composition Package and §Content Package) defines
/// neither `CITATION` nor `VIEW_SECTION`; its BMM file alone names them. Neither
/// profile takes one, by any door, alone or beside an entry.
#[tokio::test]
async fn a_class_the_text_of_no_release_defines_is_refused() {
    let text = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    let reference = json!({ "_type": "LOCATABLE_REF", "namespace": "local", "type": "COMPOSITION",
        "id": { "_type": "HIER_OBJECT_ID", "value": "8849182c-82ad-4088-a07f-48ead4180515" } });
    let citation = json!({ "_type": "CITATION", "name": text("cited"),
        "archetype_node_id": "at0002", "source_ref": reference, "source_parent_ref": reference,
        "resolved": { "_type": "ELEMENT", "name": text("leaf"), "archetype_node_id": "at0003",
            "value": text(LEAF) } });
    let view = json!({ "_type": "VIEW_SECTION", "name": text("view"),
        "archetype_node_id": "at0004", "items": [citation] });
    let section = json!({ "_type": "SECTION", "name": text("section"),
        "archetype_node_id": "at0005", "items": [citation] });
    let entry = released()["content"][0].take();

    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let whole = ("application/json", "532");
    let export = format!("{EXT}/message/export/{ehr}");
    let (status, said) = post(&stable, &compositions, whole, released().to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let extract: Value = serde_json::from_str(&read(&stable, &export, "application/json").await)
        .expect("the EXTRACT");

    for content in [
        json!([citation]),
        json!([view]),
        json!([section]),
        json!([entry, citation]),
        json!([view, entry]),
    ] {
        let mut body = released();
        body["content"] = content.clone();
        let mut imported = extract.clone();
        assert_eq!(cite(&mut imported, &content), 1, "the extract holds one");
        for app in [&stable, &development] {
            for (to, state, sent) in [
                (&compositions, "532", body.to_string()),
                (&compositions, "553", body.to_string()),
                (&contributions, "532", contribution(&body).to_string()),
                (
                    &format!("{EXT}/message/import/{ehr}"),
                    "532",
                    imported.to_string(),
                ),
            ] {
                let (status, said) = post(app, to, ("application/json", state), sent).await;
                assert!(
                    status.is_client_error()
                        && ![StatusCode::NOT_FOUND, StatusCode::CONFLICT].contains(&status),
                    "{to} {state} {content}: {status} {said}"
                );
            }
        }
    }
    assert_eq!(leaves(&stable).await, json!([[LEAF]]), "nothing is stored");
}

/// Puts `content` in the place of that of each COMPOSITION in `value`, and
/// counts them.
fn cite(value: &mut Value, content: &Value) -> usize {
    if value["_type"] == "COMPOSITION" {
        value["content"] = content.clone();
        return 1;
    }
    match value {
        Value::Object(members) => members.values_mut().map(|held| cite(held, content)).sum(),
        Value::Array(items) => items.iter_mut().map(|held| cite(held, content)).sum(),
        _ => 0,
    }
}

/// RM common master06 §The Copy Operation: the signature its client gave a version
/// stays with it, as that version is read, exported and imported.
#[tokio::test]
async fn a_signed_released_entry_keeps_its_signature() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let ehr = common::create_ehr(&stable).await;
    let mut member = contribution(&released());
    member["versions"][0]["signature"] = json!(SIGNED);
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let whole = ("application/json", "532");
    let (status, said) = post(&stable, &contributions, whole, member.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");

    let uids = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let uid = rows(&stable, uids).await;
    let uid = uid[0][0].as_str().expect("a uid").to_owned();
    let version = |ehr: &str| {
        let object = uid.split("::").next().expect("an object id");
        format!("{BASE}/ehr/{ehr}/versioned_composition/{object}/version/{uid}")
    };
    for app in [&stable, &development] {
        let read_back: Value =
            serde_json::from_str(&read(app, &version(&ehr), "application/json").await)
                .expect("the VERSION");
        assert_eq!(read_back["signature"], SIGNED);
        assert_eq!(read_back["data"]["content"], released()["content"]);
    }

    let export = format!("{EXT}/message/export/{ehr}");
    let extract = read(&stable, &export, "application/json").await;
    let other = common::test_db().await;
    let target = common::router_for_profile(SpecProfile::Development, &other.pool()).await;
    let import = format!("{EXT}/message/import");
    let (status, said) = post(&target, &import, whole, extract).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let there = rows(&target, "SELECT e/ehr_id/value FROM EHR e").await;
    let there = there[0][0].as_str().expect("the EHR");
    let imported: Value =
        serde_json::from_str(&read(&target, &version(there), "application/json").await)
            .expect("the VERSION");
    let original = imported.get("item").unwrap_or(&imported);
    assert_eq!(original["signature"], SIGNED);
    assert_eq!(original["data"]["content"], released()["content"]);
}

/// RM 1.1.0 types `GENERIC_ENTRY.data` as an `ITEM_TREE`, and a template may
/// constrain it: `stable` takes such a document in FLAT and STRUCTURED by each door, both
/// profiles write one, and `development` refuses to store it.
#[tokio::test]
async fn a_released_generic_entry_of_a_template_is_written_in_the_simplified_formats() {
    let db = common::test_db().await;
    let stable = common::router_for_profile(SpecProfile::Stable, &db.pool()).await;
    let development = common::router_for_profile(SpecProfile::Development, &db.pool()).await;
    let template =
        include_str!("../../../../corpus/fixtures/service/knowledge/opt/minimal_evaluation.opt")
            .replace("EVALUATION", "GENERIC_ENTRY");
    let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header("content-type", "application/xml")
        .body(template);
    let (status, said) = send_body(&stable, upload.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let ehr = common::create_ehr(&stable).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");

    let mut body: Value = serde_json::from_str(include_str!(
        "../../../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .expect("the fixture is JSON");
    let archetype = "openEHR-EHR-GENERIC_ENTRY.minimal.v1";
    body["content"] = json!([{ "_type": "GENERIC_ENTRY",
        "name": { "_type": "DV_TEXT", "value": "Minimal" },
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } },
        "data": body["content"][0]["data"].take() }]);
    let whole = ("application/json", "532");
    let (status, said) = post(&stable, &compositions, whole, body.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let stored = |said: &str| serde_json::from_str::<Value>(said).expect("the COMPOSITION");
    let weight = "/content/0/data/items/0/value/magnitude";
    let sent = body.pointer(weight).expect("the weight");
    let first = stored(&said);
    let at = first["uid"]["value"].as_str().expect("a uid");
    let at = format!("{compositions}/{at}");
    let contributions = format!("{BASE}/ehr/{ehr}/contribution");
    let weights = "SELECT g/data/items/value/magnitude FROM EHR e CONTAINS COMPOSITION c \
                   CONTAINS GENERIC_ENTRY g";
    let mut stands = vec![json!([sent])];

    for media_type in [
        "application/openehr.wt.flat+json",
        "application/openehr.wt.structured+json",
    ] {
        let simplified = read(&stable, &at, media_type).await;
        assert_eq!(simplified, read(&development, &at, media_type).await);
        let mut again = stored(&simplified);
        forget_uid(&mut again);
        let request = |to: &str, state: &str, body: &Value| {
            common::req("POST", to)
                .header("content-type", media_type)
                .header(
                    "openehr-version",
                    format!("lifecycle_state.code_string=\"{state}\""),
                )
                .header("openehr-template-id", "minimal_evaluation.en.v1")
                .prefer_representation()
                .body(body.to_string())
                .build()
        };
        let (status, said) = send_body(&stable, request(&compositions, "532", &again)).await;
        assert_eq!(status, StatusCode::CREATED, "{media_type}: {said}");
        let built = stored(&said);
        assert_eq!(
            built["content"][0]["data"]["_type"], "ITEM_TREE",
            "{media_type}"
        );
        assert_eq!(built.pointer(weight), Some(sent), "{media_type}: {built}");
        stands.push(json!([sent]));
        for (to, state, body) in [
            (&compositions, "553", &again),
            (&contributions, "532", &contribution(&again)),
        ] {
            let (status, said) = send_body(&stable, request(to, state, body)).await;
            assert_eq!(status, StatusCode::CREATED, "{media_type} {to}: {said}");
            stands.push(json!([sent]));
            assert_eq!(
                rows(&stable, weights).await,
                json!(stands),
                "{media_type} {to}"
            );
        }
        let (status, said) = send_body(&development, request(&compositions, "532", &again)).await;
        assert!(status.is_client_error(), "{media_type}: {status} {said}");
    }
}

/// Takes the `_uid` the server gave out of a FLAT or STRUCTURED document.
fn forget_uid(document: &mut Value) {
    match document {
        Value::Object(members) => {
            members.retain(|key, _| key != "_uid" && !key.ends_with("/_uid"));
            members.values_mut().for_each(forget_uid);
        }
        Value::Array(items) => items.iter_mut().for_each(forget_uid),
        _ => {}
    }
}
