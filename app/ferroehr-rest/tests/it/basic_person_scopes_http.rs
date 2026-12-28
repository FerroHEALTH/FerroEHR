// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scopes a person and a representative hold on a Basic login (#8555).
//!
//! The `PERSON` of the person themself carries no marker and the one of a
//! representative the representative marker alone, so the binding answers both
//! `wrong_marker`. Of the grants of that `PERSON` its `hold_scopes` grants in
//! force count, for the `patient/` scopes they name, and nothing else does: no
//! other scope, no role, no other operation. The person stays confined to the
//! records whose subject they are and a representative to those of whom they
//! represent (EHDS Art. 3, 4(2) and 9). Driven through the assembled router
//! over a real `PostgreSQL` 18. No openEHR spec governs resolving a login to a
//! party: our own design.

use std::sync::Arc;

use ferroehr::ids::VoId;
use ferroehr::party_binding::grants::capabilities::Capabilities;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr_rest::extensions::access::authn::Principal;
use http::StatusCode;
use serde_json::{Value, json};

use crate::access_evaluator_http::directive;
use crate::access_log_reads_http::{
    BASIC_CHILD, BASIC_PARENT, BASIC_STAFF, Fixture, STAFF, entries, fixture, fixture_gated, get,
    log_of, root,
};
use crate::basic_binding_http::{capability, granted_over, named};
use crate::common::{self, BASE, EXT};
use crate::party_binding_http::{professional_of, vo};
use crate::portal_representatives_http::{
    CHILD_LOGIN, PARENT, PORTAL, child, interval, record, representation, token,
};

/// The scope a query needs, as a grant names it.
const QUERY: &str = "patient/aql-*.s";
/// The scopes a read and a query need.
const READ: &str = "patient/composition-*.r patient/aql-*.s";
/// Every resource scope of every compartment but `patient/`, as a grant from
/// before may still name them.
const OTHER: &str = "user/composition-*.cruds user/aql-*.cruds user/template-*.cruds \
                     system/composition-*.cruds system/aql-*.cruds system/template-*.cruds";
/// The `patient/` scopes of every family and permission.
const PATIENT: &str = "patient/composition-*.cruds patient/aql-*.cruds patient/template-*.cruds";
/// What the scope gate answers.
const NO_SCOPE: &str = "the credential does not permit this request";
/// What the binding answers a representative on a request that reaches no
/// record of somebody they represent.
const UNRECORDED: &str = "refused-representation-unrecorded";
/// What the evaluator answers the person on a record that is not theirs.
const NOT_SUBJECT: &str = "refused-not-subject";
/// The stored query every case below runs or tries to replace.
const STORED: &str = "org.example::every_record";
/// The query that lists the records the caller reaches.
const RECORDS: &str = "SELECT e/ehr_id/value FROM EHR e";

/// Grants the `PERSON` `person` the scopes `scopes`, over `validity` when one
/// is given; the `ROLE`'s container.
async fn hold(fx: &Fixture, person: VoId, scopes: &str, validity: Option<Value>) -> VoId {
    let scopes = scopes
        .split_whitespace()
        .map(|scope| named("scope", scope))
        .collect();
    let held = vec![capability("hold_scopes", scopes)];
    granted_over(&fx.svc, &person.to_string(), held, validity).await
}

/// Asserts that `answer`, the one to `case`, is the `403` that names `code`.
fn assert_refused((status, body): &(StatusCode, String), code: &str, case: &str) {
    assert_eq!(*status, StatusCode::FORBIDDEN, "{case}: {body}");
    assert!(body.contains(code), "{case}: {body}");
}

/// The answer to a request of `user` with `body` of the media type `media`,
/// whose `openehr-ehr-id` header names `ehr` when one is given.
async fn sent(
    fx: &Fixture,
    (method, uri): (&str, &str),
    user: &str,
    ehr: Option<&str>,
    (media, body): (&str, String),
) -> (StatusCode, String) {
    let mut request = common::req(method, uri)
        .auth(&common::basic_credential(user))
        .accept("application/json")
        .header(http::header::CONTENT_TYPE, media);
    if let Some(ehr) = ehr {
        request = request.header("openehr-ehr-id", ehr);
    }
    common::send_body(&fx.app, request.body(body).build()).await
}

/// The answer to `GET uri` of `user`.
async fn asked(fx: &Fixture, uri: &str, user: &str) -> (StatusCode, String) {
    common::send_body(
        &fx.app,
        common::req("GET", uri)
            .auth(&common::basic_credential(user))
            .accept("application/json")
            .build(),
    )
    .await
}

/// Stores [`RECORDS`] under [`STORED`], as the administrator.
async fn store_query(fx: &Fixture) {
    let uri = format!("{BASE}/definition/query/{STORED}/1.0.0");
    let text = ("text/plain", RECORDS.to_owned());
    let (status, body) = sent(fx, ("PUT", &uri), "root", None, text).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Asserts that `user` neither reads nor writes a shared definition: a stored
/// query is refused for want of a scope, with the header that names `ehr`, and
/// a template with `template`.
async fn assert_no_definition(fx: &Fixture, user: &str, ehr: &str, template: &str) {
    let query = format!("{BASE}/definition/query/{STORED}");
    let templates = format!("{BASE}/definition/template/adl1.4");
    let version = format!("{query}/1.0.0");
    let text = || ("text/plain", RECORDS.to_owned());
    let opt = || ("application/xml", common::demo_vitals_opt_xml());
    for (method, uri, body, code) in [
        ("PUT", &query, text(), NO_SCOPE),
        ("GET", &version, text(), NO_SCOPE),
        ("POST", &templates, opt(), template),
        ("GET", &templates, opt(), template),
    ] {
        let answer = sent(fx, (method, uri), user, Some(ehr), body).await;
        assert_refused(&answer, code, &format!("{user}: {method} {uri}"));
    }
    let (status, stored) = asked(fx, &query, "root").await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    assert!(!stored.contains("1.0.1"), "no version was added: {stored}");
}

/// Asserts that the scope gate refuses `user` the log of the child's EHR.
async fn assert_no_scope(fx: &Fixture, user: &str, case: &str) {
    let credential = common::basic_credential(user);
    let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {body}");
    assert!(body.to_string().contains(NO_SCOPE), "{case}: {body}");
}

/// The principal and the capabilities a read of the child's EHR as `user` ran
/// under.
async fn ran_as(fx: &Fixture, user: &str) -> (Arc<Principal>, Arc<Capabilities>) {
    let request = common::req("GET", format!("{BASE}/ehr/{}", fx.ehr))
        .auth(&common::basic_credential(user))
        .accept("application/json")
        .build();
    let answer = tower::ServiceExt::oneshot(fx.app.clone(), request)
        .await
        .expect("a response");
    let held = answer.extensions();
    (
        Arc::clone(held.get().expect("the principal")),
        Arc::clone(held.get().expect("the capabilities")),
    )
}

/// Without a grant neither login holds a scope.
#[tokio::test]
async fn without_a_grant_neither_reads_the_log() {
    let fx = fixture().await;
    assert_no_scope(&fx, BASIC_PARENT, "the representative").await;
    assert_no_scope(&fx, BASIC_CHILD, "the person").await;
}

/// A grant whose `ROLE` has ended gives nothing.
#[tokio::test]
async fn a_grant_that_ended_gives_nothing() {
    let fx = fixture().await;
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        let ended = interval("2010-01-01", "2020-01-01");
        hold(&fx, person, QUERY, Some(ended)).await;
        assert_no_scope(&fx, user, user).await;
    }
}

/// A grant whose `ROLE` starts later gives nothing yet.
#[tokio::test]
async fn a_grant_that_starts_later_gives_nothing_yet() {
    let fx = fixture().await;
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        let later = interval("2100-01-01", "2100-12-31");
        hold(&fx, person, QUERY, Some(later)).await;
        assert_no_scope(&fx, user, user).await;
    }
}

/// No scope but a `patient/` one counts, whatever a grant names.
#[tokio::test]
async fn a_scope_of_another_compartment_gives_nothing() {
    let fx = fixture().await;
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        hold(&fx, person, OTHER, None).await;
        assert_no_scope(&fx, user, user).await;
        let record = asked(&fx, &format!("{BASE}/ehr/{}", fx.ehr), user).await;
        assert_refused(&record, NO_SCOPE, user);
    }
}

/// The shared definitions hold nobody's record, so neither login reads or
/// writes one, with the role gate on and with it off.
#[tokio::test]
async fn neither_reaches_a_shared_definition() {
    for rbac in [true, false] {
        let fx = Box::pin(fixture_gated(rbac)).await;
        store_query(&fx).await;
        for (user, person, template) in [
            (BASIC_PARENT, fx.parent, UNRECORDED),
            (BASIC_CHILD, fx.child, NO_SCOPE),
        ] {
            hold(&fx, person, &format!("{OTHER} {PATIENT}"), None).await;
            assert_no_definition(&fx, user, &fx.ehr, template).await;
        }
    }
}

/// A query that names no record, or another's, serves neither login a row, and
/// one that names their record counts that record alone.
#[tokio::test]
async fn no_query_reaches_beyond_the_record() {
    let fx = fixture().await;
    store_query(&fx).await;
    let (another, _) = child(&fx.svc).await;
    let query = |aql: &str| format!("{BASE}/query/aql?q={}", urlencoding::encode(aql));
    let count = query("SELECT COUNT(*) FROM EHR e");
    let elsewhere = &fx.elsewhere;
    for (user, person, code) in [
        (BASIC_PARENT, fx.parent, UNRECORDED),
        (BASIC_CHILD, fx.child, NOT_SUBJECT),
    ] {
        hold(&fx, person, READ, None).await;
        for uri in [
            count.clone(),
            query("SELECT p/uid/value FROM PERSON p"),
            format!("{BASE}/query/{STORED}"),
            format!("{BASE}/query/{STORED}?ehr_id={elsewhere}"),
            format!("{count}&ehr_id={elsewhere}"),
        ] {
            let answer = asked(&fx, &uri, user).await;
            assert_refused(&answer, code, &format!("{user}: {uri}"));
        }
        let cohort = ("application/json", json!({ "q": RECORDS }).to_string());
        let uri = format!("{EXT}/query/cohort");
        let answer = sent(&fx, ("POST", &uri), user, None, cohort).await;
        assert_refused(&answer, code, &format!("{user}: a cohort"));

        let lookup = format!("{BASE}/ehr?subject_id={another}&subject_namespace=demographic");
        let (status, body) = asked(&fx, &lookup, user).await;
        let expected = if user == BASIC_PARENT {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::NOT_FOUND
        };
        assert_eq!(status, expected, "{user}: a lookup of another: {body}");

        let credential = common::basic_credential(user);
        let own = format!("{count}&ehr_id={}", fx.ehr);
        let (status, page) = get(&fx.app, &own, &credential).await;
        assert_eq!(status, StatusCode::OK, "{user}: {page}");
        assert_eq!(page["rows"], json!([[1]]), "{user}: {page}");
        let own = format!("{BASE}/query/{STORED}?ehr_id={}", fx.ehr);
        let (status, page) = get(&fx.app, &own, &credential).await;
        assert_eq!(status, StatusCode::OK, "{user}: {page}");
        assert_eq!(page["rows"], json!([[fx.ehr]]), "{user}: {page}");
    }
}

/// A representation that ended opens nothing, although the grant of the
/// representative stands and serves the record they still represent.
#[tokio::test]
async fn an_ended_representation_is_refused_while_the_grant_stands() {
    let fx = fixture().await;
    hold(&fx, fx.parent, READ, None).await;
    let (former, record_of_former) = child(&fx.svc).await;
    let ended = interval("2010-01-01", "2020-12-31");
    let relationship = representation(fx.parent, former, "254", Some(ended));
    record(&fx.svc, &relationship).await;
    for uri in [
        format!("{BASE}/ehr/{record_of_former}"),
        log_of(&record_of_former, None),
    ] {
        let answer = asked(&fx, &uri, BASIC_PARENT).await;
        assert_refused(&answer, UNRECORDED, &uri);
    }
    let (status, body) = asked(&fx, &log_of(&fx.ehr, None), BASIC_PARENT).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the record still represented: {body}"
    );
}

/// Somebody who is a professional and a patient holds the scopes of their
/// grants as a professional, a `patient/` one not among those that count; once
/// their professional `ROLE` is gone they are the person themself, and of the
/// grants that stand only the `patient/` scopes count, on their own record.
#[tokio::test]
async fn a_former_professional_reaches_their_own_record_alone() {
    let fx = fixture().await;
    store_query(&fx).await;
    let (uid, body) = professional_of(&fx.svc, PORTAL, STAFF, "532").await;
    let person = vo(&uid);
    let own = common::person_ehr(&fx.svc, person.0).await;
    hold(&fx, person, PATIENT, None).await;
    assert_no_scope(&fx, BASIC_STAFF, "a professional's patient/ scopes").await;
    hold(&fx, person, OTHER, None).await;
    let templates = format!("{BASE}/definition/template/adl1.4");
    let (status, listed) = asked(&fx, &templates, BASIC_STAFF).await;
    assert_eq!(status, StatusCode::OK, "while a professional: {listed}");

    let role = body["roles"][0]["id"]["value"].as_str().expect("a ROLE");
    common::scopes::withdraw(&fx.pool, vo(role)).await;
    assert_no_definition(&fx, BASIC_STAFF, &own, NO_SCOPE).await;
    for uri in [
        format!("{BASE}/ehr/{}", fx.ehr),
        log_of(&fx.elsewhere, None),
    ] {
        let answer = asked(&fx, &uri, BASIC_STAFF).await;
        assert_refused(&answer, NOT_SUBJECT, &uri);
    }
    for uri in [format!("{BASE}/ehr/{own}"), log_of(&own, None)] {
        let (status, body) = asked(&fx, &uri, BASIC_STAFF).await;
        assert_eq!(status, StatusCode::OK, "their own: {body}");
    }
}

/// A withdrawn grant gives nothing from the next request on.
#[tokio::test]
async fn a_withdrawn_grant_gives_nothing() {
    let fx = fixture().await;
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        let role = hold(&fx, person, QUERY, None).await;
        let credential = common::basic_credential(user);
        let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
        assert_eq!(status, StatusCode::OK, "{user} while granted: {body}");
        common::scopes::withdraw(&fx.pool, role).await;
        assert_no_scope(&fx, user, user).await;
    }
}

/// A grant of another scope does not open the log.
#[tokio::test]
async fn a_grant_of_another_scope_does_not_open_the_log() {
    let fx = fixture().await;
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        hold(&fx, person, "patient/composition-*.r", None).await;
        assert_no_scope(&fx, user, user).await;
    }
}

/// `hold_roles` gives neither a role, no other operation of their `PERSON`
/// counts, and of a scope grant the `patient/` scopes alone are held.
#[tokio::test]
async fn neither_holds_a_role_an_operation_or_another_scope() {
    let fx = fixture().await;
    common::allowing(&fx.svc, &[Operation::WriteAccessPolicy]);
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        let held = vec![
            capability(
                "hold_scopes",
                vec![
                    named("scope", READ),
                    named("scope", OTHER),
                    named("scope", "__ferroehr.platform"),
                ],
            ),
            capability("hold_roles", vec![named("role", "ward_clerk")]),
            capability("write_access_policy", Vec::new()),
        ];
        granted_over(&fx.svc, &person.to_string(), held, None).await;
        let (principal, capabilities) = ran_as(&fx, user).await;
        assert!(principal.roles.is_empty(), "{user}: {:?}", principal.roles);
        assert_eq!(
            principal.scopes,
            READ.split_whitespace().collect::<Vec<_>>(),
            "{user}"
        );
        assert!(
            capabilities
                .grants()
                .iter()
                .all(|grant| grant.operation() == Operation::HoldScopes),
            "{user}: {capabilities:?}"
        );
        assert!(capabilities.holds(Operation::HoldScopes), "{user}");
    }
}

/// A representative reads the subject view of the represented record's log,
/// and no other record, no log across records and no request that names none.
#[tokio::test]
async fn a_representative_reads_the_represented_log_and_no_other() {
    let fx = fixture().await;
    hold(&fx, fx.parent, READ, None).await;
    let credential = common::basic_credential(BASIC_PARENT);
    let (status, page) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(!entries(&page).is_empty(), "{page}");
    assert!(
        entries(&page)
            .iter()
            .all(|entry| entry.get("channel").is_none()),
        "the subject view: {page}"
    );
    let whole = urlencoding::encode("SELECT l FROM ACCESS_LOG_ENTRY l").into_owned();
    for (case, uri) in [
        ("another record's log", log_of(&fx.elsewhere, None)),
        ("another record", format!("{BASE}/ehr/{}", fx.elsewhere)),
        ("the whole log", format!("{BASE}/query/aql?q={whole}")),
        ("no record", format!("{BASE}/definition/template/adl1.4")),
    ] {
        let (status, body) = get(&fx.app, &uri, &credential).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {body}");
        assert!(body.to_string().contains(UNRECORDED), "{case}: {body}");
    }
}

/// A representative who names their own record reads it as the person
/// themself, and reaches no shared definition through it.
#[tokio::test]
async fn a_representative_reads_their_own_record() {
    let fx = fixture().await;
    store_query(&fx).await;
    let own = common::person_ehr(&fx.svc, fx.parent.0).await;
    hold(&fx, fx.parent, &format!("{OTHER} {PATIENT}"), None).await;
    assert_no_definition(&fx, BASIC_PARENT, &own, UNRECORDED).await;
    for uri in [format!("{BASE}/ehr/{own}"), log_of(&own, None)] {
        let (status, body) = asked(&fx, &uri, BASIC_PARENT).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }
}

/// The person themself reads the log of their own record and of no other.
#[tokio::test]
async fn the_person_reads_their_own_log_and_no_other() {
    let fx = fixture().await;
    hold(&fx, fx.child, READ, None).await;
    let credential = common::basic_credential(BASIC_CHILD);
    let (status, page) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(!entries(&page).is_empty(), "{page}");
    assert!(
        entries(&page)
            .iter()
            .all(|entry| entry.get("channel").is_none()),
        "the subject view: {page}"
    );
    for (case, uri) in [
        ("another record's log", log_of(&fx.elsewhere, None)),
        ("another record", format!("{BASE}/ehr/{}", fx.elsewhere)),
    ] {
        let (status, body) = get(&fx.app, &uri, &credential).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {body}");
        assert!(body.to_string().contains(NOT_SUBJECT), "{case}: {body}");
    }
}

/// A directive on the record still binds the representative who holds the
/// scope.
#[tokio::test]
async fn a_deny_on_the_record_still_holds() {
    let fx = fixture().await;
    hold(&fx, fx.parent, READ, None).await;
    let credential = common::basic_credential(BASIC_PARENT);
    let record = format!("{BASE}/ehr/{}", fx.ehr);
    let (status, body) = get(&fx.app, &record, &credential).await;
    assert_eq!(status, StatusCode::OK, "before the deny: {body}");
    let deny = directive("consent", "deny", &json!({}));
    let ehr = ferroehr::ids::EhrId(fx.ehr.parse().expect("an EHR id"));
    common::commit_access_settings(&fx.svc, ehr, common::directive_settings(&[deny])).await;
    let answer = asked(&fx, &record, BASIC_PARENT).await;
    assert_refused(&answer, "refused-consent-denied", "after the deny");
}

/// A token's scopes are its own: a grant of the `PERSON` it binds adds none.
#[tokio::test]
async fn a_token_gains_no_scope_from_a_grant() {
    let fx = fixture().await;
    for (login, person) in [(PARENT, fx.parent), (CHILD_LOGIN, fx.child)] {
        hold(&fx, person, QUERY, None).await;
        let scope = json!({ "scope": "patient/composition-*.r" });
        let credential = token(login, &fx.ehr, &scope);
        let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{login}: {body}");
        assert!(body.to_string().contains(NO_SCOPE), "{login}: {body}");
    }
}
