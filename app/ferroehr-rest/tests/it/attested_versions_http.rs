// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An attestation is added to one version (RM common master06 §Attestation), and
//! a change or a deletion follows one, so a rule of the access policy judges each
//! by what that version states and by the latest one, as it judges a read of the
//! version. No openEHR spec governs the rule: our own design.

use std::sync::Arc;

use axum::Router;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_evaluator_http::{app, credential, send};
use crate::commit_set_rules_http::{
    FIRST, SECOND, attested, audit, deletion, event, modification, next, opts,
};
use crate::common::{self, BASE, etag_uid, req};
use crate::controller_rules_http::{performs, put_policy, role, rule};
use crate::smart_contribution_http::name_caller;
use crate::smart_extract_http::{extract, item, received, unheld};

/// The user no rule refuses anything.
const DOCTOR: &str = "psychiatrist";
/// The user whom [`World::refuse_the_nurse`] refuses the template [`FIRST`].
const NURSE: &str = "nurse";

/// The server with an EHR and the templates [`FIRST`] and [`SECOND`].
struct World {
    _db: testkit::TestDb,
    pool: PgPool,
    svc: Arc<FerroEhrService>,
    app: Router,
    ehr: String,
}

impl World {
    async fn new() -> Self {
        let (db, pool, svc, app) = Box::pin(app()).await;
        for (_, opt) in opts("433") {
            svc.template_adl14_upload(&opt)
                .await
                .expect("the template uploads");
        }
        let request = req("POST", format!("{BASE}/ehr")).auth(credential(DOCTOR));
        let (status, headers, said) = common::send(&app, request.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let ehr = etag_uid(&headers);
        Self {
            _db: db,
            pool,
            svc,
            app,
            ehr,
        }
    }

    /// Commits a composition of [`FIRST`] and changes it to one of [`SECOND`]; the
    /// two versions.
    async fn two_versions(&self) -> (String, String) {
        let posted = |method: &str, path: String, body: &Value| {
            req(method, format!("{BASE}/ehr/{}/{path}", self.ehr))
                .auth(credential(DOCTOR))
                .json(body.to_string())
        };
        let made = async |request: common::Req| {
            let (status, headers, said) = common::send(&self.app, request.build()).await;
            assert!(status.is_success(), "{status}: {said}");
            etag_uid(&headers)
        };
        let first = made(posted("POST", "composition".to_owned(), &event(FIRST))).await;
        let object = first.split("::").next().expect("an object id");
        let changed = posted("PUT", format!("composition/{object}"), &event(SECOND))
            .if_match(format!("\"{first}\""));
        let second = made(changed).await;
        (first, second)
    }

    /// Lands `template` as the version `uid` another system made.
    async fn import(&self, uid: &str, template: &str) {
        let versions = [received(uid, 9, Some(&event(template)))];
        let body = extract(&[item("X_VERSIONED_COMPOSITION", &versions)]);
        let body = openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&body)
            .expect("an EXTRACT");
        let ehr = self.ehr.parse().expect("an EHR id");
        Box::pin(self.svc.import_ehr_extract(ehr, body, &Unscoped))
            .await
            .unwrap_or_else(|error| panic!("the import of {uid}: {error:?}"));
    }

    /// A composition with a line of our own, whose versions and first one state
    /// [`SECOND`], and the first version of another system's line, which states
    /// [`FIRST`]; the object and that version.
    async fn two_lines(&self) -> (String, String) {
        let copy = unheld();
        self.import(&copy, SECOND).await;
        let (status, said) = self.commit(DOCTOR, &copy, &[change(&copy)]).await;
        assert_eq!(status, StatusCode::CREATED, "a line of our own: {said}");
        let object = copy.split("::").next().expect("an object id").to_owned();
        let there = format!("{object}::z.example::1.1.1");
        self.import(&there, FIRST).await;
        let here = self.here(&object).await;
        let (status, said) = self.commit(DOCTOR, &here, &[change(&here)]).await;
        assert_eq!(status, StatusCode::CREATED, "the latest version: {said}");
        (object, there)
    }

    /// The last version of our own line of `object`.
    async fn here(&self, object: &str) -> String {
        sqlx::query_scalar(
            "SELECT vo_id::text || '::' || creating_system_id || '::1.1.' || branch_version \
             FROM clinical.version WHERE vo_id = $1::uuid AND branch_number = 1 \
             AND creating_system_id <> 'z.example' ORDER BY branch_version DESC LIMIT 1",
        )
        .bind(object)
        .fetch_one(&self.pool)
        .await
        .expect("the last version of our own line")
    }

    /// Refuses the nurse the versions of [`FIRST`].
    async fn refuse_the_nurse(&self) {
        performs(&self.svc, &self.pool, NURSE, "NURSE").await;
        let refusing = rule(
            "deny",
            &json!({ "applies_to": [role("NURSE")],
                "data": [{ "_type": "ACCESS_DATA_SCOPE", "templates": [FIRST] }] }),
        );
        put_policy(&self.app, &json!({ "rules": [refusing] })).await;
    }

    /// `user`'s commit of `members`, the one judged naming the version `uid`: the
    /// status and what the answer says, without that uid and the name of the
    /// request.
    async fn commit(&self, user: &str, uid: &str, members: &[Value]) -> (StatusCode, Value) {
        let mut set = json!({ "_type": "CONTRIBUTION", "versions": members,
            "audit": audit("249", "creation") });
        let issuer = self.svc.basic_issuer();
        let caller = json!({ "_type": "PARTY_IDENTIFIED",
            "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": user }] });
        name_caller(&mut set, &caller);
        let uri = format!("{BASE}/ehr/{}/contribution", self.ehr);
        let body = ("application/json", set.to_string());
        let (status, said) = send(&self.app, "POST", &uri, user, None, Some(body)).await;
        let (object, _) = uid.split_once("::").expect("a version uid");
        let tree = uid.rsplit("::").next().expect("a version tree id");
        let told = said
            .replace(&format!("{object}::{tree}"), "VERSION")
            .replace(uid, "VERSION")
            .replace(&format!("version {tree},"), "VERSION,");
        if told.is_empty() {
            return (status, Value::Null);
        }
        let mut told: Value = serde_json::from_str(&told).expect("a JSON answer");
        told.as_object_mut().expect("an object").remove("instance");
        (status, told)
    }

    /// The stored versions and attestations.
    async fn stored(&self) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM clinical.version), \
                    (SELECT count(*) FROM clinical.vo_attestation)",
        )
        .fetch_one(&self.pool)
        .await
        .expect("what is stored")
    }

    /// Asserts that the nurse's set `before` with the member `named` makes of the
    /// version `hidden` answers as the one with `absent`, and stores nothing.
    async fn assert_hidden(
        &self,
        before: &[Value],
        named: fn(&str) -> Value,
        (hidden, absent): (&str, &str),
    ) {
        let kept = self.stored().await;
        let of = |uid: &str| [before, &[named(uid)]].concat();
        let told = self.commit(NURSE, hidden, &of(hidden)).await;
        let unknown = self.commit(NURSE, absent, &of(absent)).await;
        assert!(unknown.0.is_client_error(), "{}", unknown.1);
        assert_eq!(told, unknown, "hidden and unknown read alike");
        assert_eq!(self.stored().await, kept, "nothing is stored");
    }
}

/// A change and a deletion, each of the version it names.
const WAYS: [fn(&str) -> Value; 2] = [change, deletion];

/// The change of the version `uid` to a composition of [`SECOND`].
fn change(uid: &str) -> Value {
    modification(uid, &event(SECOND))
}

/// A caller whom a rule refuses the first version and admits to the latest attests
/// the latest alone, and the first answers as a version that is not there.
#[tokio::test]
async fn an_attestation_is_judged_by_the_version_it_is_added_to() {
    let world = World::new().await;
    let (first, second) = world.two_versions().await;
    world.refuse_the_nurse().await;
    world
        .assert_hidden(&[], attested, (&first, &next(&second)))
        .await;
    for (user, uid) in [(NURSE, &second), (DOCTOR, &first)] {
        let (status, said) = world.commit(user, uid, &[attested(uid)]).await;
        assert_eq!(status, StatusCode::CREATED, "{user}: {said}");
    }
    assert_eq!(world.stored().await.1, 2, "each is stored");
}

/// A set that changes the latest version attests no version its caller may not
/// read.
#[tokio::test]
async fn a_change_beside_it_opens_no_version_to_an_attestation() {
    let world = World::new().await;
    let (first, second) = world.two_versions().await;
    world.refuse_the_nurse().await;
    let absent = next(&next(&next(&second)));
    world
        .assert_hidden(&[change(&second)], attested, (&first, &absent))
        .await;
}

/// A set attests the version it makes itself, under a rule that reads the object.
#[tokio::test]
async fn a_set_attests_the_version_it_makes() {
    let world = World::new().await;
    let (_, second) = world.two_versions().await;
    world.refuse_the_nurse().await;
    let (versions, attestations) = world.stored().await;
    let made = next(&second);
    let set = [change(&second), attested(&made)];
    let (status, said) = world.commit(NURSE, &made, &set).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(world.stored().await, (versions + 1, attestations + 1));
}

/// A caller whom a rule refuses one line of an object and admits to the latest
/// version changes and deletes the latest alone, and the version of the other line
/// answers as one that is not there.
#[tokio::test]
async fn a_change_and_a_deletion_are_judged_by_the_version_they_follow() {
    let world = World::new().await;
    let (object, there) = world.two_lines().await;
    world.refuse_the_nurse().await;
    let absent = format!("{object}::z.example::1.7.1");
    for named in WAYS {
        world.assert_hidden(&[], named, (&there, &absent)).await;
    }
    let (versions, _) = world.stored().await;
    let here = world.here(&object).await;
    for (user, uid, member) in [
        (NURSE, &here, change(&here)),
        (DOCTOR, &there, deletion(&there)),
    ] {
        let (status, said) = world.commit(user, uid, &[member]).await;
        assert_eq!(status, StatusCode::CREATED, "{user}: {said}");
    }
    assert_eq!(world.stored().await.0, versions + 2, "each is stored");
}

/// A set that changes the latest version changes and deletes no line its caller may
/// not read.
#[tokio::test]
async fn a_change_beside_it_opens_no_line_to_a_change_or_a_deletion() {
    let world = World::new().await;
    let (object, there) = world.two_lines().await;
    world.refuse_the_nurse().await;
    let absent = format!("{object}::z.example::1.7.1");
    let beside = [change(&world.here(&object).await)];
    for named in WAYS {
        world.assert_hidden(&beside, named, (&there, &absent)).await;
    }
}
