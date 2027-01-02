// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A look-up of an EHR by its subject is judged like a read of the record
//! (#6106): `GET /ehr?subject_id=` answers a caller what `GET /ehr/{ehr_id}`
//! answers them for the EHR it finds, and a refusal tells nothing of the
//! record but that it is refused.
//!
//! openEHR ITS-REST 1.1.0, `ehr_get_by_subject`, defines the `200` and the
//! `404`; its Overview has `403` for a request the service understands and
//! refuses. Whom a record is refused is our own design.

use axum::Router;
use axum::body::Body;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::service::FerroEhrService;
use http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_confidentiality_http::{marked, put_policy};
use crate::access_evaluator_http::{
    EMERGENCY, EMERGENCY_REASON, app, credential, directive, naming, put_emergency_policy,
};
use crate::common;
use crate::common::{BASE, PURPOSE_HEADER, REASON_HEADER, TEST_SUBJECTS};
use crate::controller_rules_http::{performs, role, rule, term};
use crate::other_records_http::{ehr, links, person};

/// What one request was answered.
#[derive(Debug)]
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    /// The problem, without the `instance` that names the request.
    fn problem(&self) -> Value {
        let mut problem: Value = serde_json::from_str(&self.body).expect("a problem body");
        let members = problem.as_object_mut().expect("a problem");
        members.remove("instance");
        problem
    }

    /// The `ferroehr-notices` of the answer.
    fn notices(&self) -> Option<&str> {
        let value = self.headers.get("ferroehr-notices")?;
        Some(value.to_str().expect("notices in ASCII"))
    }
}

/// `GET`s `uri` under `authorization`, with the purpose of use and the reason of `stated`.
async fn get(
    app: &Router,
    authorization: &str,
    uri: &str,
    stated: (Option<&str>, Option<&str>),
) -> Answer {
    let mut request = Request::get(uri)
        .header(header::AUTHORIZATION, authorization)
        .header(header::ACCEPT, "application/json")
        .header("Prefer", "return=representation");
    if let Some(purpose) = stated.0 {
        request = request.header(PURPOSE_HEADER, purpose);
    }
    if let Some(reason) = stated.1 {
        request = request.header(REASON_HEADER, reason);
    }
    let request = request.body(Body::empty()).expect("a request");
    let (status, headers, body) = common::send(app, request).await;
    Answer {
        status,
        headers,
        body,
    }
}

/// The look-up of `subject` in `namespace`.
fn lookup(subject: &str, namespace: &str) -> String {
    format!("{BASE}/ehr?subject_id={subject}&subject_namespace={namespace}")
}

/// No purpose of use and no reason.
const NOTHING: (Option<&str>, Option<&str>) = (None, None);

/// An EHR as its look-up names it.
struct Named<'a> {
    ehr: &'a str,
    subject: &'a str,
    namespace: &'a str,
}

impl<'a> Named<'a> {
    fn new(ehr: &'a str, subject: &'a str) -> Self {
        Self {
            ehr,
            subject,
            namespace: TEST_SUBJECTS,
        }
    }

    /// What `user` is answered by the record's id and by its subject.
    async fn asked(
        &self,
        app: &Router,
        user: &str,
        stated: (Option<&str>, Option<&str>),
    ) -> (Answer, Answer) {
        let who = credential(user);
        let by_id = format!("{BASE}/ehr/{}", self.ehr);
        let by_subject = lookup(self.subject, self.namespace);
        (
            get(app, &who, &by_id, stated).await,
            get(app, &who, &by_subject, stated).await,
        )
    }

    /// Asserts that `user` is refused the look-up with `code`, as the read by id refuses them,
    /// and told nothing of the record; the answer of the look-up.
    async fn refused(
        &self,
        app: &Router,
        user: &str,
        stated: (Option<&str>, Option<&str>),
        code: &str,
    ) -> Answer {
        let (by_id, found) = self.asked(app, user, stated).await;
        assert_eq!(by_id.status, StatusCode::FORBIDDEN, "{}", by_id.body);
        assert_eq!(by_id.problem()["refusal"], json!(code), "{}", by_id.body);
        assert_eq!(found.status, StatusCode::FORBIDDEN, "{}", found.body);
        assert_eq!(found.problem(), by_id.problem(), "{user}: as by id");
        let told = format!("{:?} {}", found.headers, found.body);
        assert!(
            !told.contains(self.ehr),
            "{user} learns the id of the record: {told}"
        );
        assert!(!told.contains("time_created"), "{told}");
        for member in ["etag", "last-modified", "ferroehr-notices"] {
            assert_eq!(found.headers.get(member), None, "{user} is sent {member}");
        }
        found
    }

    /// Asserts that `user` is served the EHR by its subject as by its id.
    async fn served(
        &self,
        app: &Router,
        user: &str,
        stated: (Option<&str>, Option<&str>),
    ) -> Answer {
        let (by_id, found) = self.asked(app, user, stated).await;
        assert_eq!(by_id.status, StatusCode::OK, "{user}: {}", by_id.body);
        assert_eq!(found.status, StatusCode::OK, "{user}: {}", found.body);
        assert_eq!(found.body, by_id.body, "{user}: the same EHR");
        for member in ["etag", "last-modified", "ferroehr-notices"] {
            assert_eq!(
                found.headers.get(member),
                by_id.headers.get(member),
                "{user}: {member}"
            );
        }
        found
    }

    /// Asserts that `user` finds no EHR by the subject, as for a subject no EHR names.
    async fn unknown(&self, app: &Router, user: &str, case: &str) {
        let who = credential(user);
        let found = get(app, &who, &lookup(self.subject, self.namespace), NOTHING).await;
        let none = get(app, &who, &lookup("nobody", self.namespace), NOTHING).await;
        assert_eq!(
            found.status,
            StatusCode::NOT_FOUND,
            "{case}: {}",
            found.body
        );
        assert_eq!(found.problem(), none.problem(), "{case}");
        assert_eq!(found.notices(), None, "{case}");
    }
}

/// Commits `settings` as the access settings of `ehr`.
async fn settle(svc: &FerroEhrService, ehr: &str, settings: Value) {
    common::commit_access_settings(svc, ehr.parse().expect("an EHR id"), settings).await;
}

/// The policy members that require a care relationship of every professional.
fn care() -> Value {
    json!({ "care_relationship_required": true })
}

/// A professional without a care relationship, where the policy requires one, is refused the
/// look-up as they are refused the record, and the access log has the refusal with its code
/// against the record. A system client, which the care step does not bind, is served.
#[tokio::test]
async fn a_professional_without_a_care_relationship_is_refused_the_look_up() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-care").await;
    let named = Named::new(&id, "lookup-care");
    named.served(&app, "nurse", NOTHING).await;
    put_policy(&app, &care()).await;
    let found = get(
        &app,
        &credential("nurse"),
        &lookup("lookup-care", TEST_SUBJECTS),
        NOTHING,
    )
    .await;
    assert_eq!(found.status, StatusCode::FORBIDDEN, "{}", found.body);
    let refused = crate::access_log_http::entries(&pool, 1, |stored| {
        stored.ehr_id.as_deref() == Some(id.as_str()) && stored.result.as_deref() == Some("refused")
    })
    .await;
    let entry: Value = serde_json::from_str(&refused[0].content).expect("an entry");
    assert_eq!(
        entry["outcome"]["reason"]["defining_code"]["code_string"], "refused-no-care-relationship",
        "{entry}"
    );
    named
        .refused(&app, "nurse", NOTHING, "refused-no-care-relationship")
        .await;
    named.served(&app, "client:lab", NOTHING).await;
}

/// A record whose own default refuses whoever it does not name is refused by its subject as by
/// its id, to a professional and to a system client.
#[tokio::test]
async fn a_record_that_is_closed_by_default_is_refused_by_its_subject() {
    let (_db, _pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-default").await;
    let named = Named::new(&id, "lookup-default");
    settle(&svc, &id, common::access_settings("consent_required", &[])).await;
    for user in ["nurse", "client:lab"] {
        named
            .refused(&app, user, NOTHING, "refused-consent-required")
            .await;
    }
    settle(&svc, &id, common::access_settings("restricted", &[])).await;
    for user in ["nurse", "client:lab"] {
        let (by_id, found) = named.asked(&app, user, NOTHING).await;
        assert_ne!(by_id.status, StatusCode::OK, "{user}: {}", by_id.body);
        assert_eq!(found.status, by_id.status, "{user}: {}", found.body);
        assert!(!found.body.contains(&id), "{user}: {}", found.body);
    }
}

/// Where the policy asks a purpose of use, the look-up states it as a read does.
#[tokio::test]
async fn a_look_up_states_the_purpose_the_policy_asks() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-purpose").await;
    let named = Named::new(&id, "lookup-purpose");
    put_policy(&app, &json!({ "purpose_required": true })).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-purpose-missing")
        .await;
    named.served(&app, "nurse", (Some("TREAT"), None)).await;
}

/// An emergency outside the care relationships is admitted to the look-up by the purpose and
/// the reason the look-up itself states, and refused without the reason.
#[tokio::test]
async fn an_emergency_look_up_states_its_purpose_and_its_reason() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-emergency").await;
    let named = Named::new(&id, "lookup-emergency");
    put_emergency_policy(&app, &care()).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-no-care-relationship")
        .await;
    named
        .refused(
            &app,
            "nurse",
            (Some(EMERGENCY), None),
            "refused-reason-missing",
        )
        .await;
    named
        .served(&app, "nurse", (Some(EMERGENCY), Some(EMERGENCY_REASON)))
        .await;
}

/// A professional the record excludes by name, and one a directive of the patient denies, are
/// refused the look-up; a colleague is served it.
#[tokio::test]
async fn whom_the_record_refuses_by_name_is_refused_the_look_up() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-named").await;
    let named = Named::new(&id, "lookup-named");
    let nurse = common::basic_person(&pool, "nurse").await;
    let about = json!({ "applies_to": naming(nurse) });
    let mut excluding = common::access_settings("open", &[]);
    excluding["exclusions"] = json!([directive("exclusion", "deny", &about)]);
    settle(&svc, &id, excluding).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-excluded")
        .await;
    named.served(&app, "psychiatrist", NOTHING).await;
    let denying = common::directive_settings(&[directive("consent", "deny", &about)]);
    settle(&svc, &id, denying).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-consent-denied")
        .await;
    named.served(&app, "psychiatrist", NOTHING).await;
}

/// A rule of the controller that denies a role the reading refuses the look-up.
#[tokio::test]
async fn whom_a_rule_of_the_controller_denies_is_refused_the_look_up() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-rule").await;
    let named = Named::new(&id, "lookup-rule");
    performs(&svc, &pool, "nurse", "NURSE").await;
    let denied = json!({ "applies_to": [role("NURSE")], "operations": [term("read")] });
    put_policy(&app, &json!({ "rules": [rule("deny", &denied)] })).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-policy-denied")
        .await;
    named.served(&app, "psychiatrist", NOTHING).await;
}

/// Who may read some data of a record and not all of it is served the EHR by its subject, as by
/// its id.
#[tokio::test]
async fn who_may_read_a_part_of_the_record_is_served_the_look_up() {
    let (_db, _pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-part").await;
    let category = json!({ "data": [{ "categories": [{ "_type": "DV_CODED_TEXT",
        "value": "Patient summaries",
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "EEHRxF" },
            "code_string": "Patient-Summaries" } }] }] });
    let partly = common::directive_settings(&[directive("restriction", "deny", &category)]);
    settle(&svc, &id, partly).await;
    Named::new(&id, "lookup-part")
        .served(&app, "nurse", NOTHING)
        .await;
}

/// Whether the patient restricted the record does not show to a professional without a care
/// relationship: the look-up answers them the same with the restriction as without it. Who has
/// access but for the restriction finds no EHR, and neither does anybody who looks up a record
/// marked R or V.
#[tokio::test]
async fn a_restriction_or_a_marking_does_not_show_in_a_look_up() {
    let (_db, _pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-hidden").await;
    let named = Named::new(&id, "lookup-hidden");
    let restricted = common::directive_settings(&[common::access_directive("restriction", &[])]);
    settle(&svc, &id, restricted.clone()).await;
    named.unknown(&app, "nurse", "restricted").await;
    for level in ["R", "V"] {
        settle(&svc, &id, marked(level)).await;
        named.unknown(&app, "nurse", level).await;
    }
    settle(&svc, &id, common::access_settings("open", &[])).await;
    put_policy(&app, &care()).await;
    let code = "refused-no-care-relationship";
    let open = named.refused(&app, "nurse", NOTHING, code).await;
    settle(&svc, &id, restricted).await;
    let closed = named.refused(&app, "nurse", NOTHING, code).await;
    assert_eq!(closed.problem(), open.problem());
    let sent = |answer: &Answer| -> Vec<String> {
        answer.headers.keys().map(ToString::to_string).collect()
    };
    assert_eq!(sent(&closed), sent(&open), "the same headers");
}

/// A whole EHR under a restriction of processing is told to who may read the record, and a
/// caller who may not is refused for that alone (GDPR Art. 18(2)).
#[tokio::test]
async fn a_restriction_of_processing_is_told_to_who_may_read_the_record() {
    let (_db, _pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-processing").await;
    let named = Named::new(&id, "lookup-processing");
    let whole: EhrId = id.parse().expect("an EHR id");
    svc.restrict_processing(whole, None, "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR");
    let (by_id, found) = named.asked(&app, "nurse", NOTHING).await;
    assert_eq!(found.status, StatusCode::FORBIDDEN, "{}", found.body);
    assert_eq!(found.status, by_id.status, "{}", by_id.body);
    assert_eq!(found.problem()["type"], by_id.problem()["type"]);
    put_policy(&app, &care()).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-no-care-relationship")
        .await;
}

/// Tells the clinical store that a record of the subject is in doubt and that a merge of the
/// patient of `ehr` was undone.
async fn notice(pool: &PgPool, ehr: &str, subject: &str) {
    sqlx::query(
        "INSERT INTO clinical.record_doubt (question, namespace, value, standing, since) \
         VALUES ($1, $2, lower($3), 'own', '2026-12-30T22:15:00Z')",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(TEST_SUBJECTS)
    .bind(subject)
    .execute(pool)
    .await
    .expect("a question stands");
    sqlx::query(
        "UPDATE clinical.ehr SET undone_merges = \
           jsonb_build_object($1::text, '2026-12-20T08:30:00Z') WHERE id = $2",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(ehr.parse::<EhrId>().expect("an EHR id"))
    .execute(pool)
    .await
    .expect("an undone merge waits");
}

/// What holds of the whole record, such as an undone merge, a doubt and its archiving, is told by
/// a look-up to who may read the record and to nobody else.
#[tokio::test]
async fn a_refused_look_up_tells_no_notice_of_the_record() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-notices").await;
    let named = Named::new(&id, "lookup-notices");
    notice(&pool, &id, "lookup-notices").await;
    svc.archive_ehrs(&[id.parse().expect("an EHR id")])
        .await
        .expect("archived");
    let told = named.served(&app, "nurse", NOTHING).await;
    let notices = told.notices().expect("the notices");
    for notice in ["archived=", "undone-merge=", "record-in-doubt="] {
        assert!(notices.contains(notice), "{notice} in {notices}");
    }
    put_policy(&app, &care()).await;
    named
        .refused(&app, "nurse", NOTHING, "refused-no-care-relationship")
        .await;
}

/// A refused look-up names the other record of the person that the caller may open, and none
/// they may not. The access log has the refusal against the record that was asked for.
#[tokio::test]
async fn a_refused_look_up_names_the_other_record_the_caller_may_open() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (a, b) = (
        uuid::Uuid::now_v7().to_string(),
        uuid::Uuid::now_v7().to_string(),
    );
    person(&svc, &[&a, &b]).await;
    // The other record is the older one, so its id sorts first in what the request noted.
    let other = ehr(&app, &b).await;
    let asked = ehr(&app, &a).await;
    let named = Named::new(&asked, &a);
    settle(
        &svc,
        &asked,
        common::access_settings("consent_required", &[]),
    )
    .await;
    let code = "refused-consent-required";
    let found = named.refused(&app, "nurse", NOTHING, code).await;
    assert_eq!(
        links(&found.headers),
        [format!("<{BASE}/ehr/{other}>; rel=\"related\"")]
    );
    settle(&svc, &other, marked("V")).await;
    let found = named.refused(&app, "nurse", NOTHING, code).await;
    assert_eq!(links(&found.headers), Vec::<&str>::new());
    let logged = crate::access_log_http::entries(&pool, 4, |stored| {
        stored.result.as_deref() == Some("refused") && stored.content.contains(code)
    })
    .await;
    assert_eq!(
        logged.len(),
        4,
        "two reads by id and two look-ups: {logged:?}"
    );
    for stored in &logged {
        assert_eq!(stored.ehr_id.as_deref(), Some(asked.as_str()), "{stored:?}");
    }
}

/// A token whose scopes reach no whole record is refused the look-up as the read by id refuses
/// it, before any EHR is looked for (SMART on openEHR, Resource Scopes).
#[tokio::test]
async fn a_token_of_a_narrow_scope_is_refused_the_look_up_as_a_read() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-scope").await;
    let exp = jiff::Timestamp::now().as_second() + 3600;
    let token = |scope: &str| {
        common::bearer(&json!({
            "sub": "drb", "iss": "https://medics.example", "aud": "ferroehr", "exp": exp,
            "roles": ["USER"], "scope": scope,
        }))
    };
    let routes = [
        format!("{BASE}/ehr/{id}"),
        lookup("lookup-scope", TEST_SUBJECTS),
    ];
    for narrow in ["user/aql-*.s", "user/composition-Vital_signs.r"] {
        let token = token(narrow);
        let by_id = get(&app, &token, &routes[0], NOTHING).await;
        let found = get(&app, &token, &routes[1], NOTHING).await;
        let none = get(&app, &token, &lookup("nobody", TEST_SUBJECTS), NOTHING).await;
        assert_eq!(
            by_id.status,
            StatusCode::FORBIDDEN,
            "{narrow}: {}",
            by_id.body
        );
        for answer in [&found, &none] {
            assert_eq!(answer.status, by_id.status, "{narrow}: {}", answer.body);
            assert_eq!(answer.problem(), by_id.problem(), "{narrow}");
        }
    }
    let whole = token("user/composition-*.r");
    for route in &routes {
        let answer = get(&app, &whole, route, NOTHING).await;
        assert_eq!(answer.status, StatusCode::OK, "{route}: {}", answer.body);
    }
}

/// A read refused for a restriction of processing is in the access log against the record,
/// whether the record was named by its id or by its subject (EHDS Annex II 3.2).
#[tokio::test]
async fn a_look_up_of_a_record_under_a_restriction_of_processing_is_logged_against_it() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-processing-log").await;
    let whole: EhrId = id.parse().expect("an EHR id");
    svc.restrict_processing(whole, None, "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR");
    let named = Named::new(&id, "lookup-processing-log");
    let (by_id, found) = named.asked(&app, "nurse", NOTHING).await;
    assert_eq!(by_id.status, StatusCode::FORBIDDEN, "{}", by_id.body);
    assert_eq!(found.status, StatusCode::FORBIDDEN, "{}", found.body);
    let logged = crate::access_log_http::entries(&pool, 2, |stored| {
        stored.result.as_deref() == Some("refused") && stored.ehr_id.as_deref() == Some(id.as_str())
    })
    .await;
    assert_eq!(
        logged.len(),
        2,
        "the read by id and the look-up: {logged:?}"
    );
}

/// The purpose of use and the reason of an emergency.
const IN_AN_EMERGENCY: (Option<&str>, Option<&str>) = (Some(EMERGENCY), Some(EMERGENCY_REASON));

/// The EHR of each record of an opt-out that an emergency lifted, in order.
async fn overridden(pool: &PgPool) -> Vec<String> {
    let mut ehrs: Vec<String> = sqlx::query_scalar(
        "SELECT ehr_id::text FROM audit.access_trail \
         WHERE resource_id = 'access-opt-out-override:ehr-wide'",
    )
    .fetch_all(pool)
    .await
    .expect("read the trail");
    ehrs.sort();
    ehrs
}

/// Settings under which the person opted out of access by an access service.
fn opted_out() -> Value {
    common::directive_settings(&[common::access_directive("opt_out", &[])])
}

/// Writes a policy of `members` under which an access service may state an emergency.
async fn emergency_of_the_access_services(app: &Router, mut members: Value) {
    let stated = common::justification(&[EMERGENCY], true, &["access_service"]);
    members["justifications"] = json!([stated]);
    put_emergency_policy(app, &members).await;
}

/// An access service finds no record of a person who opted out. In an emergency it is served
/// the record, and each answer has one record of the override (EHDS Art. 10(2)).
#[tokio::test]
async fn an_opt_out_hides_the_record_from_a_look_up_outside_an_emergency() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-opt-out").await;
    let named = Named::new(&id, "lookup-opt-out");
    common::grant_to(&svc, &pool, "nurse", Operation::AccessService).await;
    emergency_of_the_access_services(&app, json!({})).await;
    settle(&svc, &id, opted_out()).await;
    named.unknown(&app, "nurse", "opted out").await;
    assert_eq!(overridden(&pool).await, Vec::<String>::new());
    let uri = lookup(named.subject, named.namespace);
    let found = get(&app, &credential("nurse"), &uri, IN_AN_EMERGENCY).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(overridden(&pool).await, [id.as_str()]);
    named.served(&app, "nurse", IN_AN_EMERGENCY).await;
    assert_eq!(overridden(&pool).await, [id.as_str(); 3]);
}

/// An emergency that lifts the opt-out and no rule of the controller reaches no record: the
/// look-up is refused as the read by id, and no override is recorded.
#[tokio::test]
async fn a_look_up_a_rule_refuses_in_an_emergency_records_no_override() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let id = ehr(&app, "lookup-opt-out-rule").await;
    let named = Named::new(&id, "lookup-opt-out-rule");
    common::grant_to(&svc, &pool, "nurse", Operation::AccessService).await;
    let services = json!({ "_type": "ACCESS_ACTOR_SCOPE", "caller_kind": term("access_service") });
    let denied = json!({ "applies_to": [services], "operations": [term("read")] });
    emergency_of_the_access_services(&app, json!({ "rules": [rule("deny", &denied)] })).await;
    settle(&svc, &id, opted_out()).await;
    named
        .refused(&app, "nurse", IN_AN_EMERGENCY, "refused-policy-denied")
        .await;
    assert_eq!(overridden(&pool).await, Vec::<String>::new());
}

/// Another record of the person that a look-up names in an emergency was reached over its
/// opt-out too, and has its own record of the override.
#[tokio::test]
async fn a_look_up_records_the_override_of_the_other_record_it_names() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (a, b) = (
        uuid::Uuid::now_v7().to_string(),
        uuid::Uuid::now_v7().to_string(),
    );
    person(&svc, &[&a, &b]).await;
    let other = ehr(&app, &b).await;
    let asked = ehr(&app, &a).await;
    common::grant_to(&svc, &pool, "nurse", Operation::AccessService).await;
    emergency_of_the_access_services(&app, json!({})).await;
    for id in [&asked, &other] {
        settle(&svc, id, opted_out()).await;
    }
    let (who, uri) = (credential("nurse"), lookup(&a, TEST_SUBJECTS));
    let hidden = get(&app, &who, &uri, NOTHING).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND, "{}", hidden.body);
    assert_eq!(links(&hidden.headers), Vec::<&str>::new());
    assert_eq!(overridden(&pool).await, Vec::<String>::new());
    let found = get(&app, &who, &uri, IN_AN_EMERGENCY).await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(
        links(&found.headers),
        [format!("<{BASE}/ehr/{other}>; rel=\"related\"")]
    );
    let mut both = [asked, other];
    both.sort();
    assert_eq!(overridden(&pool).await, both);
}
