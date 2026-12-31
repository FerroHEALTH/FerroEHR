// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose login a first login creates and what follows its end (#8831): the
//! token another system uses for a user is judged as the user's own (RFC 8693
//! §4.1), and a login whose `PERSON` was deleted binds the `PERSON` registered
//! for it next. No openEHR spec governs when a login creates a party: our own
//! design.

use ferroehr::ids::VoId;
use ferroehr::party_binding::grants::admission::ADMIT_ASSURANCE;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::precondition::Precondition;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use http::StatusCode;
use serde_json::{Value, json};

use super::jit::{NONE, admitting, assured, element, login, of_the_idp, persons_of, request, text};
use super::{CLIENT, KEY_PATH, LOGIN, NAME_PATH, PERSON, call};
use crate::common::{self, BASE};

/// Commits a `PERSON` who signs in with `key` and performs no `ROLE`; its id.
async fn registered(service: &FerroEhrService, key: &str) -> uuid::Uuid {
    let mut values = Vec::new();
    for (path, value, kind) in [(KEY_PATH, key, "guid"), (NAME_PATH, "A. Invented", "")] {
        let value = service
            .mapped_text_value(PERSON, path, value, (LOGIN, kind))
            .await
            .expect("the template draws the value");
        values.push((path.to_owned(), value));
    }
    let body = service
        .mapped_party_body(None, PERSON, &values)
        .await
        .expect("the PERSON's body");
    let created = Box::pin(service.party_create(
        PartyKind::Person,
        crate::party_binding_http::write(&body, "532", None),
    ))
    .await
    .expect("the PERSON commits");
    crate::party_binding_http::vo(&crate::party_binding_http::uid(&created)).0
}

/// The status and body of the read of the EHR `ehr` as `token`.
async fn read(app: &axum::Router, token: &str, ehr: &str) -> (StatusCode, String) {
    let request = common::req("GET", format!("{BASE}/ehr/{ehr}"))
        .auth(token)
        .accept("application/json");
    common::send_body(app, request.build()).await
}

/// A token with an actor is the user's: its `sub` and its claims are theirs.
#[tokio::test]
async fn a_first_login_through_another_system_is_judged_as_the_users_own() {
    let level = element(ADMIT_ASSURANCE, &text("substantial"));
    for (conditions, expected) in [
        (level, StatusCode::FORBIDDEN),
        (of_the_idp(), StatusCode::OK),
    ] {
        let (_db, pool, _service, app) = Box::pin(admitting(&[conditions])).await;
        let key = "6a1f6c1e-0000-4000-8000-00000000f021";
        let mut claims = assured(None);
        claims["client_id"] = json!("onward");
        claims["act"] = json!({ "sub": "gateway" });
        let (status, body) = request(&app, &login(key, &claims)).await;
        assert_eq!(status, expected, "{body}");
        let created = usize::from(expected == StatusCode::OK);
        assert_eq!(persons_of(&pool, key).await.len(), created);
    }
}

/// A deleted `PERSON` leaves its login refused until a `PERSON` is registered
/// with it. Without a professional `ROLE` that one opens their own record.
#[tokio::test]
async fn a_login_registered_after_a_deletion_opens_the_persons_own_record() {
    let (_db, pool, service, app) = Box::pin(admitting(&[of_the_idp()])).await;
    let mut claims = assured(None);
    claims["scope"] = Value::from(common::FULL_SCOPES);
    for (key, by_scim) in [
        ("6a1f6c1e-0000-4000-8000-00000000f031", true),
        ("6a1f6c1e-0000-4000-8000-00000000f032", false),
    ] {
        let token = login(key, &claims);
        let (status, body) = request(&app, &token).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let first = persons_of(&pool, key).await[0];

        if by_scim {
            let path = format!("/Users/{first}");
            let (status, _, body) = call(&app, "DELETE", &path, CLIENT, None, &[]).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        } else {
            let version = format!("{first}::local::1");
            Box::pin(
                service.party_delete(
                    PartyKind::Person,
                    VoId(first),
                    Precondition::parse(
                        None,
                        ferroehr::versioning::object_version_id::parse_uid_based_id(&version)
                            .expect("a version uid")
                            .tree(),
                    )
                    .expect("a precondition"),
                    WriteRequest::new(()),
                ),
            )
            .await
            .expect("the PERSON is deleted");
        }
        let (status, body) = request(&app, &token).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(persons_of(&pool, key).await, NONE);

        let person = registered(&service, key).await;
        assert_eq!(persons_of(&pool, key).await, [person]);
        let own = common::person_ehr(&service, person).await;
        let (status, body) = read(&app, &token, &own).await;
        assert_eq!(status, StatusCode::OK, "their own record: {body}");
        let other = common::person_ehr(&service, uuid::Uuid::from_u128(7)).await;
        let (status, body) = read(&app, &token, &other).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "another's record: {body}");
    }
}
