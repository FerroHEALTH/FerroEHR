// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient who represents somebody else, signing in with a token that names
//! them as `Patient` (#8771): a mother with a portal login who acts for her
//! child.
//!
//! A natural person reaches their own record whatever else they are (EHDS
//! Art. 3), so every route answers her as it answers a patient who represents
//! nobody, and the access log names her as the subject of care. The token
//! names her own record alone: the child's is reached as a representative
//! (Art. 4(2)), never as the `Patient`. No openEHR spec governs resolving a
//! login to a party: our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferroehr::party_binding::source::BindingSource;
use ferroehr::policy_register::Register;
use ferroehr::service::demographic::precondition::Precondition;
use ferroehr::service::version_update::WriteRequest;
use ferrohealth_smart::party::source::{Lookup, PartyRecord, PartySource, Query, SourceError};
use ferrohealth_smart::party::{Markers, PartyRef, PartyState};
use http::{Request, StatusCode};
use serde_json::{Value, json};

use crate::access_evaluator_patient_http::{Answer, not_subject, status};
use crate::access_evaluator_patient_routes_http::{concrete, ehr_routes};
use crate::access_log_reads_http::{
    Fixture, PATIENT_ROLE, entries, fixture, get, log_of, root, stored,
};
use crate::basic_person_records_http::{inserted, object, prepared, summary};
use crate::common::{self, BASE, EXT};
use crate::party_binding_http::{AUDIENCE, service, token, vo};
use crate::portal_representatives_http::{
    PARENT, PORTAL, child, ehr_naming, read, representation, representative_at,
};
use crate::representation_http::{config, ehr, router};

/// The `PERSON` the login `eva-login` is bound to.
const PERSON: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
/// A second `PERSON` carrying the same login.
const TWIN: &str = "5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b";

/// A party source answering every login alike.
struct Source(Lookup);

impl BindingSource for Source {}

impl PartySource for Source {
    fn lookup<'a>(
        &'a self,
        _query: &'a Query<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Lookup, SourceError>> + Send + 'a>> {
        Box::pin(async move { Ok(self.0.clone()) })
    }
}

/// The `PERSON` `id` in `state`, carrying `markers`.
fn person(id: &str, state: PartyState, markers: Markers) -> PartyRecord {
    PartyRecord::new(PartyRef::new("demographic", "PERSON", id), state, markers)
}

/// The claims that name a token's user as the `Patient` of its launch context.
fn as_patient() -> Value {
    json!({ "fhirUser": "Patient/p-1", "patient": "p-1" })
}

/// The patient's own token of `eva-login`, launched for `ehr` when given.
fn own_token(ehr: Option<&str>) -> String {
    let mut claims = as_patient();
    if let Some(ehr) = ehr {
        claims["ehrId"] = json!(ehr);
    }
    token("eva-login", &claims)
}

/// The doors to the EHR `ehr` of the `PERSON` `subject`, each with its name,
/// method and path: every route that names the EHR, and the ones that name it
/// elsewhere.
fn doors_to(ehr: &str, subject: &str) -> Vec<(String, String, String)> {
    let query = |aql: &str| format!("/query/aql?ehr_id={ehr}&q={}", urlencoding::encode(aql));
    let mut doors: Vec<_> = ehr_routes(&config())
        .into_iter()
        .map(|(method, route)| (format!("{method} {route}"), method, concrete(&route, ehr)))
        .collect();
    for (door, path) in [
        ("the EHR", format!("/ehr/{ehr}")),
        ("the EHR_STATUS", format!("/ehr/{ehr}/ehr_status")),
        ("the directory", format!("/ehr/{ehr}/directory")),
        (
            "the lookup by subject",
            format!("/ehr?subject_id={subject}&subject_namespace=demographic"),
        ),
        (
            "a query of the record",
            query("SELECT e/ehr_id/value FROM EHR e"),
        ),
        (
            "a query of the access log",
            query("SELECT l FROM ACCESS_LOG_ENTRY l"),
        ),
        ("the PERSON", format!("/demographic/person/{subject}")),
    ] {
        doors.push((door.to_owned(), "GET".to_owned(), path));
    }
    doors
}

/// What each door answers a patient whose `PERSON` carries `markers`: those to
/// their own record, to another person's and the ones that name no record,
/// launched for their own EHR and with no launch context.
async fn answers(markers: Markers) -> Vec<(String, Answer)> {
    let (_db, svc) = service().await;
    let (herself, own) = child(&svc).await;
    let (somebody, other) = child(&svc).await;
    let bound = person(&herself.to_string(), PartyState::Active, markers);
    let source = Arc::new(Source(Lookup::Parties(vec![bound])));
    let app = router(Arc::clone(&svc), source).await;

    let mut asked = Vec::new();
    for (whose, ehr, subject) in [("own", &own, herself), ("other", &other, somebody)] {
        for (door, method, path) in doors_to(ehr, &subject.to_string()) {
            asked.push((format!("{whose}: {door}"), method, path));
        }
    }
    let everyone = urlencoding::encode("SELECT e/ehr_id/value FROM EHR e");
    for (door, method, path) in [
        ("an EHR create", "POST", "/ehr".to_owned()),
        (
            "a query over every EHR",
            "GET",
            format!("/query/aql?q={everyone}"),
        ),
    ] {
        asked.push((door.to_owned(), method.to_owned(), path));
    }

    let mut answers = Vec::new();
    for (launch, credential) in [
        ("launched", own_token(Some(&own))),
        ("no launch", own_token(None)),
    ] {
        for (door, method, path) in &asked {
            let body = if method == "GET" { "" } else { "{}" };
            let request = Request::builder()
                .method(method.as_str())
                .uri(common::full(path))
                .header("authorization", &credential)
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("a request");
            answers.push((format!("{launch}, {door}"), status(&app, request).await));
        }
    }
    answers
}

#[tokio::test]
async fn every_door_answers_a_patient_who_represents_somebody_as_one_who_does_not() {
    let representing = answers(Markers::REPRESENTATIVE).await;
    let plain = answers(Markers::default()).await;
    assert_eq!(representing.len(), plain.len());
    for (one, other) in representing.iter().zip(&plain) {
        assert_eq!(one, other, "the same door, the same answer");
    }
    let answer = |door: &str| {
        let found = representing.iter().find(|(name, _)| name == door);
        &found.unwrap_or_else(|| panic!("no door {door:?}")).1
    };
    for launch in ["launched", "no launch"] {
        for door in [
            "the EHR",
            "the EHR_STATUS",
            "the lookup by subject",
            "a query of the record",
        ] {
            let own = answer(&format!("{launch}, own: {door}"));
            assert_eq!(own.status, StatusCode::OK, "{launch}, own: {door}");
        }
        for door in ["the EHR", "the EHR_STATUS", "the directory"] {
            let other = answer(&format!("{launch}, other: {door}"));
            assert_eq!(other, &not_subject(), "{launch}, other: {door}");
        }
    }
}

/// The login of a patient's own token has to find one usable `PERSON` that is
/// no professional's, whomever that `PERSON` represents.
#[tokio::test]
async fn a_representative_marker_opens_no_login_the_binding_refuses() {
    let rep = Markers::REPRESENTATIVE;
    let one = |state, markers| Lookup::Parties(vec![person(PERSON, state, markers)]);
    let (_db, svc) = service().await;
    let own = ehr(&svc, Some(PERSON)).await;
    for (code, lookup) in [
        (
            "refused-wrong-marker",
            one(PartyState::Active, Markers::BOTH),
        ),
        ("refused-inactive", one(PartyState::Inactive, rep)),
        ("refused-abandoned", one(PartyState::Abandoned, rep)),
        ("refused-deprovisioned", Lookup::Deprovisioned),
        (
            "refused-ambiguous",
            Lookup::Parties(vec![
                person(PERSON, PartyState::Active, rep),
                person(TWIN, PartyState::Active, rep),
            ]),
        ),
    ] {
        let app = router(Arc::clone(&svc), Arc::new(Source(lookup))).await;
        let (answer, body) = read(&app, &own, &own_token(Some(&own))).await;
        assert_eq!(answer, StatusCode::FORBIDDEN, "{code}: {body}");
        assert!(body.contains(code), "{code}: {body}");
    }
}

/// The mother's portal token naming `ehr`, whose `fhirUser` is the `Patient`
/// of its launch context.
fn mother(ehr: &str) -> String {
    crate::portal_representatives_http::token(PARENT, ehr, &as_patient())
}

/// [`mother`] with no launch context, holding the `user/` grants a token needs
/// to name an EHR without one.
fn mother_unlaunched() -> String {
    let mut claims = as_patient();
    claims["sub"] = json!(PARENT);
    claims["iss"] = json!(PORTAL);
    claims["aud"] = json!(AUDIENCE);
    claims["exp"] = json!(jiff::Timestamp::now().as_second() + 3600);
    claims["roles"] = json!([PATIENT_ROLE]);
    common::bearer(&claims)
}

/// Asserts that the mother's token opens `own` and never `child`, whichever of
/// the two it was launched for.
async fn opens_her_own_alone(app: &Router, own: &str, child: &str, case: &str) {
    let (answer, body) = read(app, own, &mother(own)).await;
    assert_eq!(answer, StatusCode::OK, "{case}, her own: {body}");
    for (launch, credential) in [("her own", mother(own)), ("the child's", mother(child))] {
        let (answer, body) = read(app, child, &credential).await;
        assert_eq!(
            answer,
            StatusCode::FORBIDDEN,
            "{case}, the child's under {launch} launch: {body}"
        );
    }
}

#[tokio::test]
async fn a_mother_opens_her_own_record_and_never_the_childs_as_the_patient() {
    let (_db, svc) = service().await;
    let (subject, childs) = child(&svc).await;
    let (person, recorded) = representative_at(
        &svc,
        PARENT,
        json!([representation(subject, subject, "254", None)]),
    )
    .await;
    let own = ehr_naming(&svc, person).await;
    let app = crate::portal_representatives_http::router(&svc).await;

    opens_her_own_alone(&app, &own, &childs, "while she represents").await;
    let unlaunched = mother_unlaunched();
    let (answer, body) = read(&app, &own, &unlaunched).await;
    assert_eq!(answer, StatusCode::OK, "her own with no launch: {body}");
    let (answer, body) = read(&app, &childs, &unlaunched).await;
    assert_eq!(answer, StatusCode::FORBIDDEN, "no launch: {body}");
    for (whose, id, expected) in [
        ("her own", person, StatusCode::OK),
        ("the child's", subject, StatusCode::NOT_FOUND),
    ] {
        let uri = format!("{BASE}/ehr?subject_id={id}&subject_namespace=demographic");
        let (answer, body) = get(&app, &uri, &unlaunched).await;
        assert_eq!(answer, expected, "{whose} by its subject: {body}");
    }
    let as_herself = crate::portal_representatives_http::acting(&childs, Some(PARENT));
    let (answer, body) = read(&app, &childs, &as_herself).await;
    assert_eq!(answer, StatusCode::OK, "as the representative: {body}");

    let head = recorded.first().expect("a representation");
    Box::pin(svc.party_relationship_delete(
        vo(head),
        Precondition::parse(Some(head), None).expect("an If-Match"),
        WriteRequest::new(()),
    ))
    .await
    .expect("the representation is deleted");
    opens_her_own_alone(&app, &own, &childs, "once it is deleted").await;
}

/// The access log names the mother as the subject of care, with her own
/// `PERSON` and no representation, and she reads her own log and never the
/// child's.
#[tokio::test]
async fn the_access_log_names_a_mother_as_herself() {
    let fx = fixture().await;
    let own = ehr_naming(&fx.svc, fx.parent).await;
    let mut claims = as_patient();
    claims["scope"] = json!("patient/composition-*.cruds patient/aql-*.s");
    let credential = crate::portal_representatives_http::token(PARENT, &own, &claims);

    let (answer, body) = get(&fx.app, &format!("{BASE}/ehr/{own}"), &credential).await;
    assert_eq!(answer, StatusCode::OK, "{body}");
    let of_her_own = stored(&fx.pool, 1, |entry| {
        entry["ehr_id"]["value"] == json!(own)
            && entry["accessor"]["kind"]["defining_code"]["code_string"] == json!("datasubject")
    })
    .await;
    assert_eq!(of_her_own.len(), 1, "{of_her_own:?}");
    let recorded: Vec<(Option<String>, Option<String>, bool)> = sqlx::query_as(
        "SELECT binding, party ->> 'id', representation IS NULL FROM audit.access_trail \
         WHERE ehr_id::text = $1 AND principal = $2",
    )
    .bind(&own)
    .bind(PARENT)
    .fetch_all(&fx.pool)
    .await
    .expect("read the access log");
    let herself = (Some("self".to_owned()), Some(fx.parent.to_string()), true);
    assert_eq!(recorded, [herself]);

    let (answer, log) = get(&fx.app, &log_of(&own, None), &credential).await;
    assert_eq!(answer, StatusCode::OK, "{log}");
    assert!(!entries(&log).is_empty(), "her own read is shown: {log}");
    let (answer, log) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(answer, StatusCode::FORBIDDEN, "the child's log: {log}");
}

/// The server with the mother's own EHR, and her tokens for it: one launched
/// for it and one with no launch context.
async fn with_her_own_record() -> (Fixture, String, [String; 2]) {
    let fx = prepared().await;
    let own = ehr_naming(&fx.svc, fx.parent).await;
    let mut claims = as_patient();
    claims["roles"] = json!([PATIENT_ROLE]);
    claims["scope"] = json!("patient/composition-*.cruds patient/aql-*.s");
    let launched = crate::portal_representatives_http::token(PARENT, &own, &claims);
    (fx, own, [launched, mother_unlaunched()])
}

/// A result held from the person is held from a mother who represents her
/// child: absent by id and in a query until a professional releases it.
#[tokio::test]
async fn a_held_result_is_held_from_a_mother_until_its_release() {
    let (fx, own, credentials) = with_her_own_record().await;
    fx.svc
        .put_policy_register(
            Register::AccessDelay,
            0,
            r#"{"enabled": true, "categories": ["Patient-Summaries"], "max_delay": "72h"}"#,
        )
        .await
        .expect("turn the access delay on");
    fx.svc
        .mirror_category_map()
        .await
        .expect("mirror the category map");
    let uid = inserted(&fx, &own).await;
    let result = format!("{BASE}/ehr/{own}/composition/{}", object(&uid));
    let aql = urlencoding::encode("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
    let query = format!("{BASE}/query/aql?ehr_id={own}&q={aql}");

    for credential in &credentials {
        let (answer, body) = get(&fx.app, &result, credential).await;
        assert_eq!(answer, StatusCode::NOT_FOUND, "held: {body}");
        let (answer, page) = get(&fx.app, &query, credential).await;
        assert_eq!(answer, StatusCode::OK, "{page}");
        assert_eq!(page["rows"], json!([]), "a query tells of no held result");
    }

    let release = common::req(
        "POST",
        format!(
            "{EXT}/ehr/{own}/versioned_composition/{}/access-delay/release",
            object(&uid)
        ),
    )
    .auth(&root())
    .build();
    let (answer, body) = common::send_body(&fx.app, release).await;
    assert_eq!(answer, StatusCode::NO_CONTENT, "the release: {body}");
    for credential in &credentials {
        let (answer, body) = get(&fx.app, &result, credential).await;
        assert_eq!(answer, StatusCode::OK, "released: {body}");
        let (answer, page) = get(&fx.app, &query, credential).await;
        assert_eq!(answer, StatusCode::OK, "{page}");
        assert_eq!(page["rows"], json!([[uid]]), "a query lists it");
    }
}

/// What a mother writes in her own record is committed as the subject of
/// care's, and she writes nothing in the child's.
#[tokio::test]
async fn a_mother_writes_in_her_own_record_as_herself() {
    let (fx, own, credentials) = with_her_own_record().await;
    let entry = summary(Some(json!({ "_type": "PARTY_SELF" })));
    for credential in &credentials {
        let write = |ehr: &str| {
            common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
                .auth(credential)
                .accept("application/json")
                .json(entry.to_string())
                .build()
        };
        let (answer, body) = common::send_body(&fx.app, write(&fx.ehr)).await;
        assert_eq!(answer, StatusCode::FORBIDDEN, "the child's: {body}");
        let (answer, headers, body) = common::send(&fx.app, write(&own)).await;
        assert_eq!(answer, StatusCode::CREATED, "her own: {body}");
        let uid = common::etag_uid(&headers);
        let version = format!(
            "{BASE}/ehr/{own}/versioned_composition/{}/version/{uid}",
            object(&uid)
        );
        let (answer, version) = get(&fx.app, &version, credential).await;
        assert_eq!(answer, StatusCode::OK, "{version}");
        let committer = &version["commit_audit"]["committer"];
        assert_eq!(committer["_type"], json!("PARTY_SELF"), "{committer}");
    }
}
