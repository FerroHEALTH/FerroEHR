// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's item tags over a `wiremock` CDR: the page reads every tag of
//! the EHR, the record's compositions and the EHR's references; a set reads
//! the object's tags and puts the whole list back with the new one; a
//! removal deletes a key (ITS-REST 1.1.0 EHR API, item tags).

use std::collections::BTreeMap;

use app::cdr::tags::COMPOSITIONS;
use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::common::UpdateItemTag;
use serde::Serialize;
use wiremock::matchers::{body_json, body_partial_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, sign_in_to};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The invented admission note's versioned object.
const NOTE: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f";

/// The part of the compositions query's body a mock matches.
#[derive(Serialize)]
struct Query<'a> {
    q: &'a str,
}

/// The CDR path of `below` the invented EHR.
fn at(below: &str) -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{EHR}{below}")
}

/// Answers `GET` at `path_` with the fixture `name`.
async fn answer(viewer: &Viewer, path_: String, name: &str) {
    Mock::given(method("GET"))
        .and(path(path_))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the record header's reads, the tags, the EHR and the
/// compositions query.
async fn serve_tags(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    answer(viewer, at("/tags"), "tags.json").await;
    answer(viewer, at(""), "ehr.json").await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Query { q: COMPOSITIONS }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("tag-compositions.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

/// A tag as a `PUT` of an object's tags carries it.
fn stored_tag(key: &str, value: Option<&str>, target_path: Option<&str>) -> UpdateItemTag {
    UpdateItemTag {
        key: key.to_owned(),
        value: value.map(str::to_owned),
        target_path: target_path.map(str::to_owned),
    }
}

/// The dialog's form: a tag on the admission note.
fn tag(key: &str, value: &str) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("on", "composition".to_owned()),
        ("uid", NOTE.to_owned()),
        ("key", key.to_owned()),
        ("value", value.to_owned()),
    ])
}

#[tokio::test]
async fn the_tags_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/tags"))
        .await
        .assert_redirect_to(sign_in_to(format!("/patients/{EHR}/tags")));
}

#[tokio::test]
async fn each_tag_names_the_object_it_is_on() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_tags(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/tags"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Tags")
        .has_count("tags.value", 5)
        .equals("tags.value.0.key", "review")
        .equals("tags.value.0.value", "pending")
        .equals("tags.value.0.on", "composition")
        .equals("tags.value.0.name", "Admission note")
        .equals("tags.value.0.number", Option::<u32>::None)
        .equals("tags.value.0.target", NOTE)
        .equals("tags.value.1.name", "Laboratory results")
        .equals("tags.value.2.on", "ehrStatus")
        .equals("tags.value.2.number", 3)
        .equals("tags.value.3.on", "composition")
        .equals("tags.value.3.number", 1)
        .equals(
            "tags.value.3.path",
            "/content[openEHR-EHR-SECTION.adhoc.v1]",
        )
        .equals("tags.value.4.on", "unknown")
        .equals("tags.value.4.value", Option::<String>::None)
        .has_count("choices.value", 3)
        .equals("choices.value.0.on", "ehrStatus")
        .equals(
            "choices.value.0.uid",
            "8849182c-82ad-4088-a07f-48ead4180515",
        )
        .equals(
            "choices.value.1.uid",
            "3b9e4f10-6c2d-4e8a-9f01-2a3b4c5d6e7f",
        )
        .equals("choices.value.2.name", "Admission note")
        .equals("choices.value.2.start", "2026-12-16T19:33:00Z");
}

#[tokio::test]
async fn tags_the_cdr_refuses_are_drawn_as_their_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(at("/tags")))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    serve_tags(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/tags"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("tags.state", "failed")
        .equals("tags.failure.kind", "forbidden")
        .equals("tags.failure.status", 403)
        .equals("choices.state", "read");
}

#[tokio::test]
async fn without_the_composition_names_no_tag_is_drawn_on_a_guessed_object() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    serve_tags(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/tags"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("tags.state", "failed")
        .equals("tags.failure.status", 503)
        .equals("choices.state", "failed");
}

#[tokio::test]
async fn a_set_puts_the_object_s_tags_back_with_the_new_one() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answer(
        &viewer,
        at(&format!("/composition/{NOTE}/tags")),
        "target-tags.json",
    )
    .await;
    Mock::given(method("PUT"))
        .and(path(at(&format!("/composition/{NOTE}/tags"))))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("prefer", "return=minimal"))
        .and(body_json(vec![
            stored_tag("episode", Some("adm-2026-12-16"), Some("/context")),
            stored_tag("review", Some("done"), None),
        ]))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(tag("review", " done "))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/tags"));
}

/// The admission note's tags as the CDR serves them under `etag`.
fn listed(etag: &str, body: impl Into<Vec<u8>>) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("etag", etag)
        .set_body_raw(body, "application/json")
}

/// Someone else sets a tag between the viewer's read and its write: the write
/// is refused, and the second one carries both tags.
#[tokio::test]
async fn a_tag_set_by_someone_else_meanwhile_is_kept() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let tags = at(&format!("/composition/{NOTE}/tags"));
    Mock::given(method("GET"))
        .and(path(&tags))
        .respond_with(listed("W/\"empty\"", "[]"))
        .up_to_n_times(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(&tags))
        .respond_with(listed(
            "W/\"theirs\"",
            fixture("target-tags.json").expect("a fixture"),
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("PUT"))
        .and(path(&tags))
        .and(header("if-match", "W/\"empty\""))
        .and(body_json(vec![stored_tag("priority", Some("high"), None)]))
        .respond_with(ResponseTemplate::new(412))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("PUT"))
        .and(path(&tags))
        .and(header("if-match", "W/\"theirs\""))
        .and(body_json(vec![
            stored_tag("review", Some("pending"), None),
            stored_tag("episode", Some("adm-2026-12-16"), Some("/context")),
            stored_tag("priority", Some("high"), None),
        ]))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(tag("priority", "high"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/tags"));
}

#[tokio::test]
async fn a_set_gives_up_when_the_tags_change_before_every_write() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let tags = at(&format!("/composition/{NOTE}/tags"));
    Mock::given(method("GET"))
        .and(path(&tags))
        .respond_with(listed("W/\"old\"", "[]"))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("PUT"))
        .and(path(&tags))
        .respond_with(ResponseTemplate::new(412))
        .expect(4)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(tag("priority", "high"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "refused:412")]);
}

#[tokio::test]
async fn a_tag_on_the_status_goes_to_the_status_tags() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let status = "8849182c-82ad-4088-a07f-48ead4180515";
    Mock::given(method("GET"))
        .and(path(at(&format!("/ehr_status/{status}/tags"))))
        .respond_with(ResponseTemplate::new(200).set_body_raw("[]", "application/json"))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("PUT"))
        .and(path(at(&format!("/ehr_status/{status}/tags"))))
        .and(body_json(vec![stored_tag("research-consent", None, None)]))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut form = tag("research-consent", "");
    form.insert("on", "ehrStatus".to_owned());
    form.insert("uid", status.to_owned());
    viewer
        .app
        .post(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/tags"));
}

#[tokio::test]
async fn a_key_outside_the_letters_digits_dot_and_hyphen_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for (key, message) in [("", "key"), ("a key", "keyText"), ("a/b", "keyText")] {
        viewer
            .app
            .post(format!("/patients/{EHR}/tags"))
            .header("referer", format!("http://localhost/patients/{EHR}/tags"))
            .form(tag(key, "x"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("key", message)]);
    }
}

#[tokio::test]
async fn a_target_that_is_no_uid_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let mut form = tag("review", "x");
    form.insert("uid", "../tags".to_owned());
    viewer
        .app
        .post(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("on", "on")]);
}

#[tokio::test]
async fn a_refused_set_carries_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answer(
        &viewer,
        at(&format!("/composition/{NOTE}/tags")),
        "target-tags.json",
    )
    .await;
    Mock::given(method("PUT"))
        .and(path(at(&format!("/composition/{NOTE}/tags"))))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(tag("review", "done"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_removal_deletes_the_key_on_the_tag_s_target() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let version = format!("{NOTE}::example.cdr::1");
    Mock::given(method("DELETE"))
        .and(path(at(&format!("/composition/{version}/tags/priority"))))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(BTreeMap::from([
            ("on", "composition".to_owned()),
            ("target", version.clone()),
            ("key", "priority".to_owned()),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/tags"));
}

#[tokio::test]
async fn a_refused_removal_carries_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path(at(&format!("/composition/{NOTE}/tags/review"))))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(BTreeMap::from([
            ("on", "composition".to_owned()),
            ("target", NOTE.to_owned()),
            ("key", "review".to_owned()),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "refused:404")]);
}

#[tokio::test]
async fn a_removal_of_a_target_that_is_no_uid_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .delete(format!("/patients/{EHR}/tags"))
        .header("referer", format!("http://localhost/patients/{EHR}/tags"))
        .form(BTreeMap::from([
            ("on", "composition".to_owned()),
            ("target", "x/../y".to_owned()),
            ("key", "review".to_owned()),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("target", "target")]);
}
