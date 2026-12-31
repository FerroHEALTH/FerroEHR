// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART scope of each member of a CONTRIBUTION: a member needs what the
//! route that makes its change alone needs, on the object and the template it is
//! of (master08 §Resource Scopes; the draft names no CONTRIBUTION, so the rule is
//! our own design), and a set commits whole or not at all (RM common master06
//! §Contributions).

use std::sync::Arc;

use axum::Router;
use ferroehr::service::FerroEhrService;
use http::{StatusCode, header};
use serde_json::{Value, json};
use stub_server::MockServer;

use crate::commit_set_rules_http::{
    FIRST, SECOND, attested, audit, creation, deletion, event, folder, modification, next, opts,
    untemplated,
};
use crate::common::{self, BASE, etag_uid, req, send};
use crate::smart_http::{config, issuer, token};

/// Creates on every template, and nothing else.
pub(crate) const CREATE: &str = "user/composition-*.c";

/// An audited server with one EHR that holds a COMPOSITION of each template and a
/// directory.
pub(crate) struct World {
    pub(crate) db: testkit::TestDb,
    pub(crate) app: Router,
    issuer: MockServer,
    pub(crate) ehr: String,
    /// The version of the COMPOSITION of [`FIRST`].
    pub(crate) first: String,
    /// The version of the COMPOSITION of [`SECOND`].
    pub(crate) second: String,
    /// The version of the directory.
    pub(crate) directory: String,
    /// Whether the bearers are bound to a professional's `PERSON`.
    bound: bool,
    _audit: ferroehr::system_log::sender::AuditHandle,
}

impl World {
    pub(crate) async fn new() -> Self {
        let issuer = issuer().await;
        let trusting = config(&issuer.uri(), false);
        let store = common::migrated_pool().await;
        Self::over(issuer, store, (trusting, false), |svc| svc).await
    }

    /// [`Self::new`], its bearers bound to a professional's `PERSON`, who alone
    /// attests (RM common master04 §Attestation).
    pub(crate) async fn attesting() -> Self {
        Self::attesting_changed(|svc| svc).await
    }

    /// [`Self::attesting`] whose service is changed by `change` before it serves.
    pub(crate) async fn attesting_changed(
        change: impl FnOnce(FerroEhrService) -> FerroEhrService,
    ) -> Self {
        let issuer = issuer().await;
        let mut binding = config(&issuer.uri(), false);
        common::bind_issuer(&mut binding, &issuer.uri());
        let (db, pool) = common::migrated_pool().await;
        common::bind_subjects(&pool, &[(issuer.uri().as_str(), "alice")]).await;
        Self::over(issuer, (db, pool), (binding, true), change).await
    }

    /// A world over the store `db`, its server configured by `config`, which
    /// binds its bearers when `bound`, and its service changed by `change`.
    async fn over(
        issuer: MockServer,
        (db, pool): (testkit::TestDb, sqlx::PgPool),
        (config, bound): (ferroehr_rest::config::AppConfig, bool),
        change: impl FnOnce(FerroEhrService) -> FerroEhrService,
    ) -> Self {
        let (sender, handle) =
            ferroehr::system_log::sender::start(common::local_audit(), None, pool.clone())
                .await
                .expect("the audit sender");
        let svc = Arc::new(
            change(common::binding_service(&pool))
                .with_audit(sender)
                .with_audit_store(ferroehr::system_log::store::AuditStore::new(pool.clone())),
        );
        for (_, opt) in opts("433") {
            svc.template_adl14_upload(&opt)
                .await
                .expect("the template uploads");
        }
        let app = common::router_with(config, svc).await;
        let mut world = Self {
            db,
            app,
            issuer,
            ehr: String::new(),
            first: String::new(),
            second: String::new(),
            directory: String::new(),
            bound,
            _audit: handle,
        };
        world.ehr = world.made("ehr", None).await;
        let of_ehr = |resource: &str| format!("ehr/{}/{resource}", world.ehr);
        let (compositions, directory) = (of_ehr("composition"), of_ehr("directory"));
        world.first = world.made(&compositions, Some(event(FIRST))).await;
        world.second = world.made(&compositions, Some(event(SECOND))).await;
        world.directory = world
            .made(&directory, Some(folder("directory", "root")))
            .await;
        world
    }

    /// The bearer of `scope`.
    pub(crate) fn bearer(&self, scope: &str) -> String {
        token(&self.issuer.uri(), scope, &json!({}))
    }

    /// `content` as the bearer may state it: a bound professional names nobody
    /// else as the composer or the committer, so the placeholder that names the
    /// caller, which the server fills, stands for each (RM `COMPOSITION.composer`,
    /// `AUDIT_DETAILS.committer`).
    pub(crate) fn stated(&self, mut content: Value) -> Value {
        if self.bound {
            let caller = json!({ "_type": "PARTY_IDENTIFIED", "identifiers": [
                { "_type": "DV_IDENTIFIER", "issuer": self.issuer.uri(), "id": "alice" }] });
            name_caller(&mut content, &caller);
        }
        content
    }

    /// Posts `body` to `path` with every scope, and returns the uid it made.
    pub(crate) async fn made(&self, path: &str, body: Option<Value>) -> String {
        let mut request =
            req("POST", format!("{BASE}/{path}")).auth(self.bearer("user/composition-*.cruds"));
        if let Some(body) = body {
            request = request.json(self.stated(body).to_string());
        }
        let (status, headers, said) = send(&self.app, request.build()).await;
        assert_eq!(status, StatusCode::CREATED, "{path}: {said}");
        etag_uid(&headers)
    }

    /// Commits `members` in one CONTRIBUTION into the EHR `ehr` under `scope`: the
    /// status, whether the answer carries the challenge of a scope refusal, and
    /// what it says.
    pub(crate) async fn commit_into(
        &self,
        ehr: &str,
        scope: &str,
        members: &[Value],
    ) -> (StatusCode, bool, String) {
        self.commit_with(ehr, self.bearer(scope), members).await
    }

    /// [`Self::commit_into`] with the credential `bearer`.
    async fn commit_with(
        &self,
        ehr: &str,
        bearer: String,
        members: &[Value],
    ) -> (StatusCode, bool, String) {
        let set = self.stated(json!({ "_type": "CONTRIBUTION", "versions": members,
            "audit": audit("249", "creation") }));
        let request = req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
            .auth(bearer)
            .json(set.to_string())
            .build();
        let (status, headers, said) = send(&self.app, request).await;
        let challenged = common::header(&headers, header::WWW_AUTHENTICATE)
            .is_some_and(|value| value.contains(r#"error="insufficient_scope""#));
        (status, challenged, said)
    }

    /// Every version, CONTRIBUTION and attestation the store holds.
    pub(crate) async fn held(&self) -> (i64, i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM clinical.version), \
                    (SELECT count(*) FROM clinical.contribution), \
                    (SELECT count(*) FROM clinical.vo_attestation)",
        )
        .fetch_one(&self.db.pool())
        .await
        .expect("the stored rows")
    }

    /// The latest version of the EHR's one object of `kind`.
    pub(crate) async fn version_of(&self, kind: &str) -> String {
        sqlx::query_scalar(
            "SELECT v.vo_id || '::' || v.creating_system_id || '::' || v.trunk_version \
             FROM clinical.version v JOIN clinical.vo_head h \
               ON h.vo_id = v.vo_id AND h.trunk_head_sys_version = v.sys_version \
             WHERE v.ehr_id = $1::uuid AND v.kind = $2",
        )
        .bind(&self.ehr)
        .bind(kind)
        .fetch_one(&self.db.pool())
        .await
        .expect("the one object")
    }

    /// The modification of the EHR's `EHR_STATUS` that states it as it is.
    async fn status_again(&self) -> Value {
        let request = req("GET", format!("{BASE}/ehr/{}/ehr_status", self.ehr))
            .auth(self.bearer("user/composition-*.r"))
            .accept("application/json")
            .build();
        let (status, mut body) = common::send_json(&self.app, request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body.as_object_mut().expect("an EHR_STATUS").remove("uid");
        modification(&self.version_of("EHR_STATUS").await, &body)
    }

    /// The modification of the EHR's settings.
    async fn settings(&self) -> Value {
        let settings =
            crate::ehr_access_write_http::ehr_access(&common::access_settings("open", &[]));
        modification(&self.version_of("EHR_ACCESS").await, &settings)
    }

    /// Asserts that `scope` is refused the set `members` as a route refuses a
    /// scope, and that nothing of it is stored.
    async fn assert_refused(&self, scope: &str, members: &[Value], what: &str) {
        let before = self.held().await;
        let (status, challenged, said) = self.commit_into(&self.ehr, scope, members).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {said}");
        assert!(challenged, "{what}: the scope's refusal: {said}");
        assert_eq!(self.held().await, before, "{what}: nothing is stored");
    }

    /// Asserts that `scope` commits the set `members`.
    async fn assert_committed(&self, scope: &str, members: &[Value], what: &str) {
        let (status, _, said) = self.commit_into(&self.ehr, scope, members).await;
        assert_eq!(status, StatusCode::CREATED, "{what}: {said}");
    }
}

/// Puts `caller` for every composer and committer in `content`.
pub(crate) fn name_caller(content: &mut Value, caller: &Value) {
    match content {
        Value::Object(attributes) => {
            for (name, value) in attributes {
                if name == "composer" || name == "committer" {
                    value.clone_from(caller);
                } else {
                    name_caller(value, caller);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                name_caller(item, caller);
            }
        }
        _ => {}
    }
}

/// A grant to create alone changes and deletes nothing, whatever the member is of,
/// alone and between members it covers, and each refusal is in the access log.
#[tokio::test]
async fn a_grant_to_create_changes_deletes_and_attests_nothing() {
    let world = World::attesting().await;
    let members = [
        (
            "a COMPOSITION changed",
            modification(&world.first, &event(FIRST)),
        ),
        ("a COMPOSITION deleted", deletion(&world.first)),
        ("a COMPOSITION attested", attested(&world.first)),
        ("the EHR_STATUS changed", world.status_again().await),
        (
            "the directory changed",
            modification(&world.directory, &folder("directory", "other")),
        ),
        ("the directory deleted", deletion(&world.directory)),
        ("the settings changed", world.settings().await),
    ];
    let mut refused = 0;
    for (what, member) in &members {
        let among = [
            creation(&event(FIRST)),
            member.clone(),
            creation(&event(SECOND)),
        ];
        world
            .assert_refused(CREATE, std::slice::from_ref(member), what)
            .await;
        world.assert_refused(CREATE, &among, what).await;
        refused += 2;
    }
    let recorded = crate::access_log_http::entries(&world.db.pool(), refused, |stored| {
        stored.result.as_deref() == Some("refused")
    })
    .await;
    assert_eq!(recorded.len(), refused, "one refused entry per set");
}

/// A grant to create and to update deletes nothing.
#[tokio::test]
async fn a_grant_to_create_and_update_deletes_nothing() {
    let world = World::new().await;
    let scope = "user/composition-*.cu";
    for (what, deleted) in [
        ("a COMPOSITION", deletion(&world.first)),
        ("the directory", deletion(&world.directory)),
    ] {
        let among = [modification(&world.second, &event(SECOND)), deleted.clone()];
        world.assert_refused(scope, &[deleted], what).await;
        world.assert_refused(scope, &among, what).await;
    }
}

/// A grant to update or delete for one template covers no COMPOSITION of another,
/// none that is changed into another, and none of the EHR's data without one.
#[tokio::test]
async fn a_grant_for_one_template_covers_no_member_of_another() {
    let world = World::attesting().await;
    let scope = format!("{CREATE} user/composition-{FIRST}.ud");
    let members = [
        (
            "another changed",
            modification(&world.second, &event(SECOND)),
        ),
        (
            "another changed into it",
            modification(&world.second, &event(FIRST)),
        ),
        (
            "it changed into another",
            modification(&world.first, &event(SECOND)),
        ),
        (
            "it changed into one of none",
            modification(&world.first, &untemplated()),
        ),
        ("another deleted", deletion(&world.second)),
        ("another attested", attested(&world.second)),
        ("the EHR_STATUS changed", world.status_again().await),
        ("the directory deleted", deletion(&world.directory)),
        ("the settings changed", world.settings().await),
    ];
    let covered = modification(&world.first, &event(FIRST));
    for (what, member) in &members {
        world
            .assert_refused(&scope, std::slice::from_ref(member), what)
            .await;
        // Two members may not name one object, so a covered one stands beside another's.
        if !what.starts_with("it ") {
            let among = [covered.clone(), member.clone()];
            world.assert_refused(&scope, &among, what).await;
        }
    }
}

/// A grant to read and update without `c` writes no settings, a person's own
/// app in the context of their record included: the CONTRIBUTION asks for `c`
/// before it asks each member for its own.
#[tokio::test]
async fn a_grant_to_update_alone_writes_no_settings() {
    let world = World::new().await;
    let set = [world.settings().await];
    world
        .assert_refused("user/composition-*.ru", &set, "a user's grant")
        .await;
    let before = world.held().await;
    let own = token(
        &world.issuer.uri(),
        "patient/composition-*.ru",
        &json!({ "ehrId": world.ehr }),
    );
    let (status, challenged, said) = world.commit_with(&world.ehr, own, &set).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    assert!(challenged, "the scope's refusal: {said}");
    assert_eq!(world.held().await, before, "nothing is stored");
}

/// A grant to create and to update opens the settings to nobody: the gate-keeper
/// rule decides behind the scope, as it does for any credential.
#[tokio::test]
async fn a_grant_that_covers_the_settings_leaves_them_to_their_keepers() {
    let world = World::new().await;
    let before = world.held().await;
    let set = [world.settings().await];
    let (status, challenged, said) = world
        .commit_into(&world.ehr, "user/composition-*.cu", &set)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    assert!(!challenged, "the scope covers the member: {said}");
    assert!(said.contains("gate-keeper"), "{said}");
    assert_eq!(world.held().await, before, "nothing is stored");
}

/// A refusal is the same for an object this server does not hold, one of another
/// EHR and one the scope does not cover, and for an EHR it does not hold.
#[tokio::test]
async fn a_refusal_tells_nothing_of_what_exists() {
    let world = World::new().await;
    let other = world.made("ehr", None).await;
    let elsewhere = world
        .made(&format!("ehr/{other}/composition"), Some(event(FIRST)))
        .await;
    let object = world.first.split("::").next().expect("an object id");
    let unknown = world
        .first
        .replace(object, "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f90");
    let scope = format!("{CREATE} user/composition-{FIRST}.ud");
    let mut answers = Vec::new();
    for uid in [&unknown, &elsewhere, &world.second, &next(&world.first)] {
        for member in [modification(uid, &event(FIRST)), deletion(uid)] {
            answers.push(world.commit_into(&world.ehr, &scope, &[member]).await);
        }
    }
    let nowhere = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f91";
    let set = [deletion(&world.first)];
    answers.push(world.commit_into(nowhere, CREATE, &set).await);
    answers.push(world.commit_into(&world.ehr, CREATE, &set).await);
    let told =
        |said: &str| serde_json::from_str::<Value>(said).expect("an error body")["detail"].clone();
    let first = told(&answers[0].2);
    assert!(first.is_string(), "{first}");
    for (status, challenged, said) in &answers {
        assert_eq!(*status, StatusCode::FORBIDDEN, "{said}");
        assert!(challenged, "{said}");
        assert_eq!(told(said), first, "each refusal says the same");
        assert!(!said.contains(object), "no id is named: {said}");
    }
}

/// A set whose every member the scopes cover commits, by one statement and member
/// by member alike.
#[tokio::test]
async fn a_set_the_scopes_cover_commits() {
    let world = World::attesting().await;
    let created = [
        creation(&event(FIRST)),
        creation(&event(SECOND)),
        creation(&folder("directory", "beside")),
    ];
    world.assert_committed(CREATE, &created, "creations").await;

    let narrow = format!("{CREATE} user/composition-{FIRST}.ud");
    let changed = [
        creation(&event(SECOND)),
        modification(&world.first, &event(FIRST)),
    ];
    world
        .assert_committed(&narrow, &changed, "one template changed")
        .await;
    let earlier = [attested(&world.first)];
    world
        .assert_committed(&narrow, &earlier, "its earlier version attested")
        .await;
    let gone = [deletion(&next(&world.first))];
    world
        .assert_committed(&narrow, &gone, "one template deleted")
        .await;

    let every = [
        modification(&world.second, &event(FIRST)),
        world.status_again().await,
        modification(&world.directory, &folder("directory", "other")),
    ];
    world
        .assert_committed("user/composition-*.cu", &every, "every kind changed")
        .await;
    let deleted = [
        deletion(&next(&world.second)),
        deletion(&next(&world.directory)),
    ];
    world
        .assert_committed("user/composition-*.cd", &deleted, "deletions")
        .await;
}
