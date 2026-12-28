// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A draft saved half filled by `POST` and `PUT` and finished later (#8482).
//!
//! RM common master06 §Incomplete Content: in the `incomplete` state
//! "mandatory attributes may be absent", "data may be missing, but it may not
//! be wrong", and "Transitioning from `incomplete` to `complete` states
//! requires any missing fields to be populated". ITS-REST overview
//! §"openehr-version and openehr-audit-details": `PUT` and `POST` "MUST
//! internally be executed using the 'native' way", a CONTRIBUTION.

use axum::Router;
use http::{HeaderMap, StatusCode, header};
use serde_json::{Map, Value, json};

use crate::common::{self, BASE, create_ehr, etag_uid, req, send};

const EXT: &str = "/ferroehr/rest/extensions/v1";
const FLAT: &str = "application/openehr.wt.flat+json";

/// The states a version may lack values in, and those it may not.
const DRAFT: &str = "553";
const ABANDONED: &str = "801";
const COMPLETE: &str = "532";

/// A root of the class `rm_type` and its archetype `id`.
fn root(rm_type: &str, id: &str) -> Value {
    json!({
        "_type": rm_type,
        "name": { "_type": "DV_TEXT", "value": "Form" },
        "archetype_node_id": id,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": id },
            "rm_version": "1.1.0" }
    })
}

/// A COMPOSITION without its composer, category, language and territory, whose
/// OBSERVATION has no subject and names no class for its HISTORY.
fn half_filled() -> Value {
    let mut entry = root("OBSERVATION", "openEHR-EHR-OBSERVATION.form.v1");
    entry["data"] = json!({
        "name": { "value": "History" },
        "archetype_node_id": "at0001",
        "events": [{
            "_type": "POINT_EVENT",
            "name": { "_type": "DV_TEXT", "value": "Any event" },
            "archetype_node_id": "at0002",
            "data": { "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "Tree" },
                "archetype_node_id": "at0003",
                "items": [
                    { "_type": "ELEMENT",
                        "name": { "_type": "DV_TEXT", "value": "Remark" },
                        "archetype_node_id": "at0009",
                        "value": { "_type": "DV_TEXT", "value": "half way" } },
                    { "_type": "CLUSTER",
                        "name": { "_type": "DV_TEXT", "value": "Details" },
                        "archetype_node_id": "at0010",
                        "items": [] }
                ] }
        }]
    });
    let mut form = root("COMPOSITION", "openEHR-EHR-COMPOSITION.form.v1");
    form["content"] = json!([entry]);
    form
}

/// The form of [`half_filled`] with every value a complete version demands.
fn finished() -> Value {
    let code = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
    };
    let at = json!({ "_type": "DV_DATE_TIME", "value": "2026-12-28T10:00:00Z" });
    let mut form = half_filled();
    form["language"] = code("ISO_639-1", "en");
    form["territory"] = code("ISO_3166-1", "NL");
    form["composer"] = json!({ "_type": "PARTY_IDENTIFIED", "name": "Dr Form" });
    form["category"] = category("431", "persistent");
    let entry = &mut form["content"][0];
    entry["language"] = code("ISO_639-1", "en");
    entry["encoding"] = code("IANA_character-sets", "UTF-8");
    entry["subject"] = json!({ "_type": "PARTY_SELF" });
    entry["data"]["origin"] = at.clone();
    entry["data"]["events"][0]["time"] = at;
    let items = &mut entry["data"]["events"][0]["data"]["items"];
    items[1]["items"] = json!([items[0]]);
    form
}

/// A `COMPOSITION.category` of the openEHR code `code`.
fn category(code: &str, rubric: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": rubric,
        "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
}

async fn write(
    app: &Router,
    (method, uri): (&str, &str),
    state: Option<&str>,
    preceding: Option<&str>,
    body: &Value,
) -> (StatusCode, HeaderMap, String) {
    let mut request = req(method, uri);
    if let Some(state) = state {
        let stated = format!("lifecycle_state.code_string=\"{state}\"");
        request = request.header("openehr-version", stated);
    }
    if let Some(preceding) = preceding {
        request = request.if_match(format!("\"{preceding}\""));
    }
    send(app, request.json(body.to_string()).build()).await
}

/// `draft` at the resource whose creates go to `creates` and whose updates go to
/// `update_of(uid)`: refused when complete, saved, saved again, abandoned and
/// taken up as a draft, and refused as `wrong` or as complete all the while.
/// The uid of its last version.
async fn lives(
    app: &Router,
    creates: &str,
    update_of: impl Fn(&str) -> String,
    draft: &Value,
    wrong: &Value,
) -> String {
    for (state, body) in [
        (None, draft),
        (Some(COMPLETE), draft),
        (Some(DRAFT), wrong),
        (Some(ABANDONED), wrong),
    ] {
        let (status, _, said) = write(app, ("POST", creates), state, None, body).await;
        assert!(status.is_client_error(), "{creates} {state:?}: {said}");
    }
    let (status, headers, said) = write(app, ("POST", creates), Some(DRAFT), None, draft).await;
    assert_eq!(status, StatusCode::CREATED, "{creates}: {said}");
    let mut uid = etag_uid(&headers);
    for state in [DRAFT, ABANDONED, DRAFT] {
        let at = update_of(&uid);
        for (state, body) in [(None, draft), (Some(COMPLETE), draft), (Some(state), wrong)] {
            let (status, _, said) = write(app, ("PUT", &at), state, Some(&uid), body).await;
            assert!(status.is_client_error(), "{at} {state:?}: {said}");
        }
        let (status, headers, said) =
            write(app, ("PUT", &at), Some(state), Some(&uid), draft).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{at} {state}: {said}");
        uid = etag_uid(&headers);
    }
    assert!(uid.ends_with("::4"), "nothing refused was stored: {uid}");
    uid
}

/// The versioned object `uid` names a version of.
fn object(uid: &str) -> &str {
    uid.split("::").next().expect("an object id")
}

#[tokio::test]
async fn a_half_filled_composition_is_saved_and_finished_later() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let mut wrong = half_filled();
    wrong["content"][0]["data"]["events"][0]["data"]["items"][0]["value"]["value"] = json!(5);
    let at = |uid: &str| format!("{compositions}/{}", object(uid));
    let uid = lives(&app, &compositions, at, &half_filled(), &wrong).await;

    let read = |accept: &str| req("GET", at(&uid)).accept(accept.to_owned()).build();
    let (status, _, said) = send(&app, read("application/json")).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    for accept in ["application/xml", FLAT] {
        let (status, _, said) = send(&app, read(accept)).await;
        assert_eq!(status, StatusCode::NOT_ACCEPTABLE, "{accept}: {said}");
    }
    let query = json!({ "q": "SELECT l/value/value FROM EHR e CONTAINS COMPOSITION c \
                              CONTAINS ELEMENT l[at0009]" });
    let found = req("POST", format!("{BASE}/query/aql")).json(query.to_string());
    let (status, _, said) = send(&app, found.build()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let answer: Value = serde_json::from_str(&said).expect("a RESULT_SET");
    assert_eq!(
        answer["rows"],
        json!([["half way"]]),
        "a query finds the draft"
    );

    // A version of another object is no version of this one, a draft's neither.
    let mut other = half_filled();
    other["uid"] = json!({ "_type": "HIER_OBJECT_ID",
        "value": "3fa85f64-5717-4562-b3fc-2c963f66afa6" });
    let (status, _, said) = write(&app, ("PUT", &at(&uid)), Some(DRAFT), Some(&uid), &other).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");

    let (status, _, said) = write(&app, ("PUT", &at(&uid)), None, Some(&uid), &finished()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "finished: {said}");
}

/// RM ehr `VERSIONED_COMPOSITION`: `Archetype_node_id_valid` and
/// `Persistent_validity` hold `for_all v in all_versions`. A draft that lacked
/// the value binds nothing, and the first version that states it does.
#[tokio::test]
async fn a_finished_composition_keeps_its_archetype_and_persistence() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let mut draft = half_filled();
    let members = draft.as_object_mut().expect("an object");
    members.remove("archetype_node_id");
    let (status, headers, said) =
        write(&app, ("POST", &compositions), Some(DRAFT), None, &draft).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let draft = etag_uid(&headers);
    let at = format!("{compositions}/{}", object(&draft));
    let form = finished();
    let (status, headers, said) = write(&app, ("PUT", &at), None, Some(&draft), &form).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "finished: {said}");
    let uid = etag_uid(&headers);

    let mut event = form.clone();
    event["category"] = category("433", "event");
    let mut other = form.clone();
    let archetype = "openEHR-EHR-COMPOSITION.other.v1";
    other["archetype_node_id"] = json!(archetype);
    other["archetype_details"]["archetype_id"]["value"] = json!(archetype);
    for (body, invariant) in [
        (event, "Persistent_validity"),
        (other, "Archetype_node_id_valid"),
    ] {
        for state in [COMPLETE, DRAFT] {
            let (status, _, said) = write(&app, ("PUT", &at), Some(state), Some(&uid), &body).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
            assert!(said.contains(invariant), "{invariant}: {said}");
        }
    }
    let (status, _, said) = write(&app, ("PUT", &at), None, Some(&uid), &form).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{said}");
}

/// RM common master06 §Incomplete Content: "data may be missing, but it may not
/// be wrong", in one object that lacks a value and holds a wrong one too, and
/// in a list whose later member names no class.
#[tokio::test]
async fn a_draft_is_refused_for_what_is_wrong_and_told_where() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let kg =
        |magnitude: i32| json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" });
    let cell = "/content[0]/data/events[0]/data/items[0]";
    let with = |member: &str, value: Value| {
        let mut form = finished();
        form["content"][0]["data"]["events"][0]["data"]["items"][0][member] = value;
        form
    };
    let mut unnamed = finished();
    unnamed["content"]
        .as_array_mut()
        .expect("a list")
        .push(json!({ "foo": 1 }));
    for (form, place) in [
        (
            with(
                "value",
                json!({ "_type": "DV_QUANTITY", "magnitude": 5, "magnitude_status": "bogus" }),
            ),
            format!("{cell}/value"),
        ),
        (
            with(
                "value",
                json!({ "_type": "DV_INTERVAL", "lower": kg(5), "upper": kg(2) }),
            ),
            format!("{cell}/value"),
        ),
        (
            with("value", {
                let limit = |magnitude: i32| json!({ "magnitude": magnitude, "units": "kg" });
                let mut value = kg(5);
                value["normal_range"] = json!({ "lower": limit(9), "upper": limit(1) });
                value
            }),
            format!("{cell}/value/normal_range"),
        ),
        (unnamed, "/content[1]".to_owned()),
    ] {
        // A refusal names each place to a client that asks for the representation
        // (`problem.rs`, `validation-failed`).
        let request = req("POST", &compositions)
            .header(
                "openehr-version",
                format!("lifecycle_state.code_string=\"{DRAFT}\""),
            )
            .prefer_representation()
            .json(form.to_string())
            .build();
        let (status, said) = common::send_json(&app, request).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
        let errors = said["errors"].as_array().expect("the violations");
        assert!(
            errors.iter().any(|error| error["path"] == place.as_str()),
            "{place}: {said}"
        );
    }
}

/// RM common master06 §Incomplete Content: "single-valued attributes may have
/// null values and container attributes may be empty". A field nobody filled in
/// is missing, whether another value is missing too or not.
#[tokio::test]
async fn an_empty_field_is_saved_in_a_draft() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    let mut form = finished();
    let empty = json!({ "_type": "ELEMENT", "archetype_node_id": "at0011",
        "name": { "_type": "DV_TEXT", "value": "Empty" } });
    let items = &mut form["content"][0]["data"]["events"][0]["data"]["items"];
    items.as_array_mut().expect("a list").push(empty);
    let mut section = root("SECTION", "openEHR-EHR-SECTION.form.v1");
    section["items"] = json!([]);
    let content = form["content"].as_array_mut().expect("a list");
    content.push(section);
    let mut without_composer = form.clone();
    let members = without_composer.as_object_mut().expect("an object");
    members.remove("composer");
    for form in [form, without_composer] {
        for (state, expected) in [
            (DRAFT, StatusCode::CREATED),
            (COMPLETE, StatusCode::BAD_REQUEST),
        ] {
            let (status, _, said) =
                write(&app, ("POST", &compositions), Some(state), None, &form).await;
            assert_eq!(status, expected, "{state}: {said}");
        }
    }
}

#[tokio::test]
async fn a_half_filled_directory_is_saved_and_finished_later() {
    let (_db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let directory = format!("{BASE}/ehr/{ehr}/directory");
    let filled = root("FOLDER", "openEHR-EHR-FOLDER.generic.v1");
    let mut draft = filled.clone();
    draft.as_object_mut().expect("an object").remove("name");
    // One FOLDER below names its class and one does not, as ITS-JSON lets it.
    draft["folders"] = json!([{ "archetype_node_id": "at0001" },
        { "_type": "FOLDER", "archetype_node_id": "at0002" }]);
    let mut wrong = draft.clone();
    wrong["name"] = json!({ "_type": "DV_COUNT", "magnitude": 1 });
    let uid = lives(&app, &directory, |_| directory.clone(), &draft, &wrong).await;
    let (status, _, said) = write(&app, ("PUT", &directory), None, Some(&uid), &filled).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "finished: {said}");
}

/// RM common master06 §Incomplete Content for an `EHR_STATUS`, by `PUT` and by
/// both creates of an EHR as by a CONTRIBUTION.
#[tokio::test]
async fn a_half_filled_ehr_status_is_saved_and_finished_later() {
    let (_db, app) = common::test_router().await;
    let mut filled = root("EHR_STATUS", "openEHR-EHR-EHR_STATUS.generic.v1");
    filled["subject"] = json!({ "_type": "PARTY_SELF" });
    filled["is_queryable"] = json!(true);
    filled["is_modifiable"] = json!(false);
    let mut draft = filled.clone();
    let members = draft.as_object_mut().expect("an object");
    members.remove("is_queryable");
    members.remove("subject");
    let mut wrong = draft.clone();
    wrong["is_modifiable"] = json!("no");

    let ehr = create_ehr(&app).await;
    let at = format!("{BASE}/ehr/{ehr}/ehr_status");
    let (_, headers, _) = send(&app, req("GET", &at).build()).await;
    let mut uid = etag_uid(&headers);
    for state in [DRAFT, ABANDONED, DRAFT] {
        for (state, body) in [
            (None, &draft),
            (Some(COMPLETE), &draft),
            (Some(state), &wrong),
        ] {
            let (status, _, said) = write(&app, ("PUT", &at), state, Some(&uid), body).await;
            assert!(status.is_client_error(), "{state:?}: {said}");
        }
        let (status, headers, said) =
            write(&app, ("PUT", &at), Some(state), Some(&uid), &draft).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{state}: {said}");
        uid = etag_uid(&headers);
    }
    assert!(uid.ends_with("::4"), "nothing refused was stored: {uid}");
    let (status, read) = common::send_json(&app, req("GET", &at).build()).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert!(read.get("is_queryable").is_none(), "nothing is made up");
    assert_eq!(read["is_modifiable"], false);
    let (status, _, said) = write(&app, ("PUT", &at), None, Some(&uid), &filled).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "finished: {said}");

    let named = format!("{BASE}/ehr/3fa85f64-5717-4562-b3fc-2c963f66afa6");
    let creates = format!("{BASE}/ehr");
    for to in [("PUT", named.as_str()), ("POST", creates.as_str())] {
        for (state, body) in [
            (None, &draft),
            (Some(COMPLETE), &draft),
            (Some(DRAFT), &wrong),
        ] {
            let (status, _, said) = write(&app, to, state, None, body).await;
            assert!(status.is_client_error(), "{to:?} {state:?}: {said}");
        }
        let (status, headers, said) = write(&app, to, Some(DRAFT), None, &draft).await;
        assert_eq!(status, StatusCode::CREATED, "{to:?}: {said}");
        let created = etag_uid(&headers);
        let at = format!("{BASE}/ehr/{created}/ehr_status");
        let (status, read) = common::send_json(&app, req("GET", &at).build()).await;
        assert_eq!(status, StatusCode::OK, "{read}");
        assert_eq!(read["is_modifiable"], false, "{read}");
        assert!(read.get("subject").is_none(), "nothing is made up: {read}");
    }
}

#[tokio::test]
async fn a_half_filled_party_and_relationship_are_saved_and_finished_later() {
    let (_db, app) = common::app(common::api_config(false)).await;
    let relationship = crate::demographic_http::held_relationship(&app).await;
    for (path, filled, lacks) in [
        (
            format!("{BASE}/demographic/person"),
            crate::demographic_http::person_body(),
            "identities",
        ),
        (
            format!("{EXT}/demographic/party_relationship"),
            relationship,
            "target",
        ),
    ] {
        let mut draft = filled.clone();
        draft.as_object_mut().expect("an object").remove(lacks);
        let mut wrong = draft.clone();
        wrong["name"] = json!({ "_type": "DV_COUNT", "magnitude": 1 });
        let at = |uid: &str| format!("{path}/{}", object(uid));
        let uid = lives(&app, &path, at, &draft, &wrong).await;
        let (status, _, said) = write(&app, ("PUT", &at(&uid)), None, Some(&uid), &filled).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{path} finished: {said}");
    }
}

/// An application that writes FLAT saves its form without a composer, which the
/// Simplified Formats build no RM object of.
#[tokio::test]
async fn a_half_filled_flat_form_is_saved_and_a_complete_one_is_judged_whole() {
    let (_db, app) = common::test_router().await;
    let template = req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(header::CONTENT_TYPE, "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (status, _, said) = send(&app, template).await;
    assert_eq!(status, StatusCode::CREATED, "the template: {said}");
    let ehr = create_ehr(&app).await;
    let opt = openehr_its::opt14::from_xml(&common::ips_opt_xml()).expect("the OPT reads");
    let wt = openehr_sdt::flat::webtemplate::builder::build_web_template(&opt)
        .expect("the web template builds");
    let mut canonical = common::ips_canonical_composition();
    canonical.as_object_mut().expect("an object").remove("uid");
    let form: Map<String, Value> = openehr_sdt::flat::convert::composition_to_flat(&canonical, &wt)
        .expect("the FLAT form")
        .into_iter()
        .filter(|(key, _)| !key.contains("composer"))
        .collect();
    let post = |state: Option<&str>| {
        let mut request = req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::CONTENT_TYPE, FLAT)
            .header("openehr-template-id", "International Patient Summary");
        if let Some(state) = state {
            let stated = format!("lifecycle_state.code_string=\"{state}\"");
            request = request.header("openehr-version", stated);
        }
        let form = serde_json::to_string(&form).expect("the form is JSON");
        request.body(form).build()
    };
    for state in [None, Some(COMPLETE)] {
        let (status, _, said) = send(&app, post(state)).await;
        assert!(status.is_client_error(), "{state:?}: {said}");
    }
    let (status, headers, said) = send(&app, post(Some(DRAFT))).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = etag_uid(&headers);
    let read = req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}")).accept(FLAT);
    let (status, _, said) = send(&app, read.build()).await;
    assert_eq!(status, StatusCode::OK, "the form reads back: {said}");
}

/// SMART on openEHR master08 §Resource Scopes: the scope of a write is judged on
/// the template its body names, and a draft names one as a complete one does.
#[tokio::test]
async fn the_scope_of_a_draft_is_judged_on_the_template_it_names() {
    use crate::smart_http::{config, issuer, token};
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (_db, app) = common::app(config(&uri, false)).await;
    let mut draft = half_filled();
    draft["archetype_details"]["template_id"] =
        json!({ "_type": "TEMPLATE_ID", "value": "form.v1" });
    let ehr = "3fa85f64-5717-4562-b3fc-2c963f66afa6";
    for (template, covered) in [("form.v1", true), ("another.v1", false)] {
        let scope = format!("user/composition-{template}.c");
        let request = req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .auth(token(&uri, &scope, &json!({})))
            .header("openehr-version", "lifecycle_state.code_string=\"553\"")
            .json(draft.to_string())
            .build();
        let (status, headers, said) = send(&app, request).await;
        let refused = headers
            .get(header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("insufficient_scope"));
        assert_eq!(!refused, covered, "{template}: {status} {said}");
    }
}
