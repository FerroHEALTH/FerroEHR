// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new EHR and an EHR Extract import, with its check, over a `wiremock`
//! CDR: each call goes to the CDR with the user's own credential, no
//! subject id reaches a request line, and a refusal comes back to the form
//! with its status.

use std::collections::BTreeMap;

use app::cdr::ehrs::{NewEhr, Subject};
use laravel::http::client::Attachment;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{body_json, body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, RECORDS, SESSION_COOKIE, Viewer, fixture};

/// The id of the invented EHR the CDR makes.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// Where the CDR creates an EHR with an id of its own.
const CREATE: &str = "/ferroehr/rest/openehr/v1/ehr";

/// Where the CDR imports an EHR Extract.
const IMPORT: &str = "/ferroehr/rest/extensions/v1/message/import";

/// The new EHR form as the page posts it, with the subject `id`.
fn new_ehr(id: &str) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("namespace", "example.mrn".to_owned()),
        ("subject", id.to_owned()),
        ("queryable", "1".to_owned()),
    ])
}

/// The representation of the created EHR, as the CDR answers it.
fn created() -> ResponseTemplate {
    ResponseTemplate::new(201).set_body_raw(
        fixture("ehr-created.json").expect("a fixture"),
        "application/json",
    )
}

#[tokio::test]
async fn the_new_ehr_form_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/patients/new")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_new_ehr_and_import_forms_are_their_pages() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for (uri, component) in [
        ("/patients/new", "Patients/NewEhr"),
        ("/patients/import", "Patients/ImportExtract"),
    ] {
        let page = viewer.app.get(uri).cookie(SESSION_COOKIE, &session).await;
        page.assert_ok();
        page.assert_inertia().component(component);
    }
}

#[tokio::test]
async fn a_new_ehr_is_created_with_its_subject_in_the_ehr_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(CREATE))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("prefer", "return=representation"))
        .and(body_json(
            NewEhr {
                ehr_id: None,
                subject: Some(Subject {
                    namespace: "example.mrn".to_owned(),
                    id: "SYN-000-4821".to_owned(),
                }),
                queryable: true,
                modifiable: false,
            }
            .ehr_status(),
        ))
        .respond_with(created())
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/new")
        .header("referer", "http://localhost/patients/new")
        .form(new_ehr("SYN-000-4821"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_redirect_to(format!("/patients/{EHR}"));
    for request in viewer.cdr.received_requests().await.unwrap_or_default() {
        assert!(
            !request.url.as_str().contains("SYN-000"),
            "a subject id reached a request line"
        );
    }
}

#[tokio::test]
async fn a_new_ehr_with_a_given_id_is_put_at_that_id() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("PUT"))
        .and(path(format!("{CREATE}/{EHR}")))
        .and(body_json(
            NewEhr {
                ehr_id: Some(EHR.parse().expect("a uuid")),
                subject: None,
                queryable: false,
                modifiable: true,
            }
            .ehr_status(),
        ))
        .respond_with(created())
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/new")
        .header("referer", "http://localhost/patients/new")
        .form(BTreeMap::from([("ehrId", EHR), ("modifiable", "1")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_redirect_to(format!("/patients/{EHR}"));
}

#[tokio::test]
async fn a_subject_without_its_namespace_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(created())
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/new")
        .header("referer", "http://localhost/patients/new")
        .form(BTreeMap::from([("subject", "SYN-000-4821")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("subject", "both")]);
}

#[tokio::test]
async fn an_ehr_id_that_is_no_uuid_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let answer = viewer
        .app
        .post("/patients/new")
        .header("referer", "http://localhost/patients/new")
        .form(BTreeMap::from([("ehrId", "not-a-uuid")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid(&["ehrId"]);
}

#[tokio::test]
async fn a_subject_the_cdr_already_holds_comes_back_as_the_subject_error() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(CREATE))
        .respond_with(ResponseTemplate::new(409))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/new")
        .header("referer", "http://localhost/patients/new")
        .form(new_ehr("SYN-000-4821"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("subject", "held")]);
}

#[tokio::test]
async fn a_refused_new_ehr_comes_back_with_the_cdrs_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(CREATE))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/new")
        .header("referer", "http://localhost/patients/new")
        .form(new_ehr("SYN-000-4821"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn an_extract_is_imported_as_its_file_with_its_format() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let extract = r#"{"_type":"EXTRACT"}"#;
    Mock::given(method("POST"))
        .and(path(IMPORT))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("content-type", "application/json"))
        .and(body_string(extract))
        .respond_with(ResponseTemplate::new(201).set_body_raw(
            fixture("extract-imported.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/import")
        .header("referer", "http://localhost/patients/import")
        .attach("extract", Attachment::from_data(extract, "extract.json"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_redirect_to(format!("/patients/{EHR}"));
}

#[tokio::test]
async fn a_file_that_is_no_extract_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/import")
        .header("referer", "http://localhost/patients/import")
        .attach("extract", Attachment::from_data("EXTRACT", "extract.txt"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("extract", "format")]);
}

#[tokio::test]
async fn an_extract_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(IMPORT))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/import")
        .header("referer", "http://localhost/patients/import")
        .attach(
            "extract",
            Attachment::from_data("<extract/>", "extract.xml"),
        )
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("cdr", "refused:400")]);
}

/// Where the CDR serves the EHR the invented extract is of.
const EXTRACTED: &str = "/ferroehr/rest/openehr/v1/ehr/3e8b1f60-7c24-4d95-a1b3-6f0d2c5e9a47";

/// The check of `content` as the viewer answers it.
async fn checked(viewer: &Viewer, session: &str, content: String) -> TestResponse {
    viewer
        .app
        .post("/patients/import/check")
        .header("referer", "http://localhost/patients/import")
        .attach("extract", Attachment::from_data(content, "extract.json"))
        .cookie(SESSION_COOKIE, session)
        .await
}

/// Mounts the CDR's answer `status` to the read of the extract's EHR, and its
/// template lists.
async fn serve_holdings(viewer: &Viewer, status: u16) {
    let read = |body: &str| fixture(body).expect("a fixture");
    for (at, answer) in [
        (
            EXTRACTED,
            ResponseTemplate::new(status).set_body_raw(read("ehr.json"), "application/json"),
        ),
        (
            "/ferroehr/rest/openehr/v1/definition/template/adl1.4",
            ResponseTemplate::new(200)
                .set_body_raw(read("templates-adl1.4.json"), "application/json"),
        ),
        (
            "/ferroehr/rest/openehr/v1/definition/template/adl2",
            ResponseTemplate::new(200)
                .set_body_raw(read("templates-adl2.json"), "application/json"),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(answer)
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
    }
}

/// Mounts the import, which no check may call.
async fn serve_no_import(viewer: &Viewer) {
    Mock::given(method("POST"))
        .and(path(IMPORT))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn a_check_names_the_templates_the_cdr_lacks_and_imports_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_holdings(&viewer, 404).await;
    serve_no_import(&viewer).await;
    let extract = fixture("extract.json").expect("a fixture");

    let page = checked(&viewer, &session, extract.clone()).await;
    page.assert_inertia()
        .component("Patients/ImportExtract")
        .equals("check.compositions", 3)
        .has_count("check.missingTemplates", 0);

    let lacking = extract.replace("Example laboratory report.v2", "Invented.Absent.v1");
    let page = checked(&viewer, &session, lacking).await;
    page.assert_dont_see("Invented vital signs");
    page.assert_inertia()
        .equals("check.compositions", 3)
        .has_count("check.missingTemplates", 1)
        .equals("check.missingTemplates.0", "Invented.Absent.v1");
}

#[tokio::test]
async fn a_check_says_that_the_cdr_holds_the_ehr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_holdings(&viewer, 200).await;
    let extract = fixture("extract.json").expect("a fixture");
    let page = checked(&viewer, &session, extract).await;
    page.assert_inertia().equals("check.refusal", "held");
}

/// The subject is held when an EHR has its id in the same namespace, and its id
/// reaches neither the page nor an address of the CDR.
#[tokio::test]
async fn a_check_finds_the_subject_in_its_own_namespace_alone() {
    const SUBJECT: &str = "SYN-000-4821";
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_holdings(&viewer, 404).await;
    viewer
        .serve_queried(
            &[RECORDS, "id/value = $subject", SUBJECT],
            fixture("record.json").expect("a fixture"),
        )
        .await;
    let of = |namespace: &str| {
        let named = format!(
            r#""PARTY_SELF", "external_ref": {{ "_type": "PARTY_REF", "namespace": "{namespace}",
                "type": "PERSON", "id": {{ "_type": "GENERIC_ID", "value": "{SUBJECT}",
                "scheme": "id" }} }}"#
        );
        fixture("extract.json")
            .expect("a fixture")
            .replace(r#""PARTY_SELF""#, &named)
    };

    let page = checked(&viewer, &session, of("example.mrn")).await;
    page.assert_dont_see(SUBJECT);
    page.assert_inertia().equals("check.refusal", "held");
    let page = checked(&viewer, &session, of("another.issuer")).await;
    page.assert_inertia()
        .equals("check.compositions", 3)
        .equals("check.refusal", None::<&str>);

    let asked = viewer.cdr.received_requests().await.expect("requests");
    assert!(asked.iter().all(|one| !one.url.as_str().contains(SUBJECT)));
}

#[tokio::test]
async fn a_file_that_reads_as_no_extract_is_malformed() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_no_import(&viewer).await;
    let page = checked(&viewer, &session, r#"{"_type":"NO_EXTRACT"}"#.to_owned()).await;
    page.assert_inertia()
        .equals("check.compositions", 0)
        .equals("check.refusal", "malformed");
}

#[tokio::test]
async fn a_check_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_holdings(&viewer, 403).await;
    let extract = fixture("extract.json").expect("a fixture");
    let answer = checked(&viewer, &session, extract).await;
    answer.assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_file_that_is_no_extract_is_not_checked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/patients/import/check")
        .header("referer", "http://localhost/patients/import")
        .attach("extract", Attachment::from_data("EXTRACT", "extract.txt"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("extract", "format")]);
}
