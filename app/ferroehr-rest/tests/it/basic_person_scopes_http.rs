// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scopes a person and a representative hold on a Basic login (#8555).
//!
//! The `PERSON` of the person themself carries no marker and the one of a
//! representative the representative marker alone, so the binding answers both
//! `wrong_marker`. Of the grants of that `PERSON` its `hold_scopes` grants in
//! force count, for the `patient/` and `user/` scopes they name, and nothing
//! else does: no role, no other operation. The person stays confined to the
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
use serde_json::json;

use crate::access_evaluator_http::directive;
use crate::access_log_reads_http::{
    BASIC_CHILD, BASIC_PARENT, Fixture, entries, fixture, get, log_of,
};
use crate::basic_binding_http::{capability, granted_until, named};
use crate::common::{self, BASE};
use crate::portal_representatives_http::{PARENT, token};

/// The scope a query needs, as a grant names it.
const QUERY: &str = "user/aql-*.s";
/// The scopes a read and a query need.
const READ: &str = "user/composition-*.r user/aql-*.s";
/// What the scope gate answers.
const NO_SCOPE: &str = "the credential does not permit this request";

/// Grants the `PERSON` `person` the scopes `scopes`; the `ROLE`'s container.
async fn hold(fx: &Fixture, person: VoId, scopes: &str, until: Option<&str>) -> VoId {
    let scopes = scopes
        .split_whitespace()
        .map(|scope| named("scope", scope))
        .collect();
    let held = vec![capability("hold_scopes", scopes)];
    granted_until(&fx.svc, &person.to_string(), held, until).await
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
        hold(&fx, person, QUERY, Some("2020-01-01")).await;
        assert_no_scope(&fx, user, user).await;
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
    hold(&fx, fx.parent, "user/composition-*.r", None).await;
    assert_no_scope(&fx, BASIC_PARENT, "a composition scope").await;
}

/// `hold_roles` gives neither a role, no other operation of their `PERSON`
/// counts, and of a scope grant the platform scope is left out.
#[tokio::test]
async fn neither_holds_a_role_an_operation_or_the_platform_scope() {
    let fx = fixture().await;
    common::allowing(&fx.svc, &[Operation::WriteAccessPolicy]);
    for (user, person) in [(BASIC_PARENT, fx.parent), (BASIC_CHILD, fx.child)] {
        let held = vec![
            capability(
                "hold_scopes",
                vec![named("scope", READ), named("scope", "__ferroehr.platform")],
            ),
            capability("hold_roles", vec![named("role", "ward_clerk")]),
            capability("write_access_policy", Vec::new()),
        ];
        granted_until(&fx.svc, &person.to_string(), held, None).await;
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
        assert!(
            body.to_string()
                .contains("refused-representation-unrecorded"),
            "{case}: {body}"
        );
    }
}

/// A `patient/` grant serves a representative too, whom the stored
/// representation gives the record a launch context would name.
#[tokio::test]
async fn a_patient_scope_serves_a_representative() {
    let fx = fixture().await;
    hold(&fx, fx.parent, "patient/aql-*.s", None).await;
    let credential = common::basic_credential(BASIC_PARENT);
    let (status, page) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let (status, body) = get(&fx.app, &log_of(&fx.elsewhere, None), &credential).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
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
    }
}

/// A `patient/` grant reaches a record through a launch context alone (SMART
/// on openEHR `master08` §Resource Scopes), which a Basic login carries none
/// of, so the person themself needs a `user/` one.
#[tokio::test]
async fn a_patient_scope_opens_nothing_for_the_person_themself() {
    let fx = fixture().await;
    hold(&fx, fx.child, "patient/aql-*.s", None).await;
    let credential = common::basic_credential(BASIC_CHILD);
    let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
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
    let (status, body) = get(&fx.app, &record, &credential).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}: {body}"
    );
}

/// A token's scopes are its own: a grant of the `PERSON` it binds adds none.
#[tokio::test]
async fn a_token_gains_no_scope_from_a_grant() {
    let fx = fixture().await;
    hold(&fx, fx.parent, QUERY, None).await;
    let scope = json!({ "scope": "patient/composition-*.r" });
    let credential = token(PARENT, &fx.ehr, &scope);
    let (status, body) = get(&fx.app, &log_of(&fx.ehr, None), &credential).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains(NO_SCOPE), "{body}");
}
