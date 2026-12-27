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
