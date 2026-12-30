// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR_ACCESS` write at the wire: a one-version CONTRIBUTION
//! (`POST /ehr/{ehr_id}/contribution`), since ITS-REST 1.1.0 publishes no
//! `EHR_ACCESS` write. One case per answer: the write, a stale or absent
//! preceding version, an absent EHR, a caller who is no gate-keeper, and a body
//! that is no `EHR_ACCESS` or breaks the settings' rules. The writer gate and
//! its refusals are our own design.

use axum::Router;
use ferroehr::service::DEFAULT_SYSTEM_ID;
use http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};

use crate::access_evaluator_http::{app_with, credential, directive, naming, send};
use crate::common;
use crate::common::{BASE, EXT};

/// The server over the binding mapping whose administrator role is `ADMIN`,
/// so `root` is the controller and `nurse` is not.
async fn app() -> (
    testkit::TestDb,
    sqlx::PgPool,
    std::sync::Arc<ferroehr::service::FerroEhrService>,
    Router,
) {
    Box::pin(app_with(
        crate::party_binding_http::mapping().with_admin_role("ADMIN"),
    ))
    .await
}

/// A UUID no EHR or party of the store carries.
const NOBODY: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f98";

/// An EHR created by the administrator, its `EHR_ACCESS` versioned object id.
async fn new_ehr(app: &Router) -> (String, String) {
    let (status, body) = send(app, "POST", &format!("{BASE}/ehr"), "root", None, None).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let ehr: Value = serde_json::from_str(&body).expect("EHR json");
    (
        ehr["ehr_id"]["value"].as_str().expect("ehr_id").to_owned(),
        ehr["ehr_access"]["id"]["value"]
            .as_str()
            .expect("ehr_access id")
            .to_owned(),
    )
}

/// The `EHR_ACCESS` whose settings are `settings`.
pub(crate) fn ehr_access(settings: &Value) -> Value {
    json!({
        "_type": "EHR_ACCESS",
        "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_ACCESS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Access" },
        "settings": settings
    })
}

/// The CONTRIBUTION by which `committer` commits `access` over the version
/// `preceding`.
pub(crate) fn contribution_of(access: &Value, preceding: &str, committer: &Value) -> Value {
    let ehr = json!({ "ehr_access": { "id": { "value": "" } } });
    let mut set = crate::ehr_access_gate::access_contribution_over(&ehr, &Value::Null, 1, "root");
    set["audit"]["committer"] = committer.clone();
    let version = &mut set["versions"][0];
    version["commit_audit"]["committer"] = committer.clone();
    version["preceding_version_uid"]["value"] = json!(preceding);
    version["data"] = access.clone();
    set
}

/// `user`'s CONTRIBUTION of `body`, sent as `content_type`.
async fn contribute(
    app: &Router,
    ehr: &str,
    user: &str,
    (content_type, body): (&str, String),
) -> (StatusCode, HeaderMap, String) {
    let request = common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
        .auth(credential(user))
        .header(header::CONTENT_TYPE, content_type)
        .body(body)
        .build();
    common::send(app, request).await
}

/// `user`'s commit of an `EHR_ACCESS` with `settings` over `preceding`.
async fn commit(
    app: &Router,
    ehr: &str,
    user: &str,
    preceding: &str,
    settings: &Value,
) -> (StatusCode, HeaderMap, String) {
    let set = contribution_of(
        &ehr_access(settings),
        preceding,
        &crate::ehr_access_gate::committer(user),
    );
    contribute(app, ehr, user, ("application/json", set.to_string())).await
}

/// The version `n` of the `EHR_ACCESS` whose versioned object is `vo`.
fn version(vo: &str, n: u32) -> String {
    format!("{vo}::{DEFAULT_SYSTEM_ID}::{n}")
}

/// The number of `EHR_ACCESS` versions of `ehr`.
async fn versions(app: &Router, ehr: &str) -> usize {
    let uri = format!("{EXT}/ehr/{ehr}/versioned_ehr_access/revision_history");
    let (status, body) = send(app, "GET", &uri, "root", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<Value>(&body).expect("JSON")["items"]
        .as_array()
        .map_or(0, Vec::len)
}

/// The newest `EHR_ACCESS` version of `ehr`, as a query answers the
/// controller.
async fn newest(app: &Router, ehr: &str) -> Value {
    crate::ehr_access_read_http::queried_versions(app, ehr, "root")
        .await
        .expect("the rows")
        .remove(0)
}

/// The controller replaces the settings: the read returns them unchanged, and
/// the version's committer is the caller the server knows.
#[tokio::test]
async fn the_controller_replaces_the_settings() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let root = common::basic_person(&pool, "root").await;
    let settings = common::access_settings("open", &[root]);
    let (status, _, answer) = commit(&app, &ehr, "root", &version(&vo, 1), &settings).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let uri = format!("{EXT}/ehr/{ehr}/ehr_access");
    let (status, body) = send(&app, "GET", &uri, "root", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let read: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(
        read["settings"], settings,
        "the settings come back unchanged"
    );

    let written = newest(&app, &ehr).await;
    assert_eq!(written["version_uid"], json!(version(&vo, 2)));
    assert_eq!(written["change_type"], json!("251"), "{written}");
    assert!(
        written["committer"].to_string().contains("root"),
        "the server's committer for root: {written}"
    );
}

/// A gate-keeper the current settings name replaces them, keeping itself
/// named, and the version's committer is that caller (draft access control,
/// The Decision Procedure, Reading and Writing the Settings, item 1).
#[tokio::test]
async fn a_gate_keeper_replaces_the_settings() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[nurse]),
    )
    .await;
    let settings = common::access_settings("restricted", &[nurse]);
    let (status, _, answer) = commit(&app, &ehr, "nurse", &version(&vo, 2), &settings).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let written = newest(&app, &ehr).await;
    assert_eq!(written["version_uid"], json!(version(&vo, 3)));
    assert!(
        written["committer"].to_string().contains("nurse"),
        "the server's committer for the nurse: {written}"
    );
    assert_eq!(written["settings"], settings);
}

/// A preceding version other than the current one is `412`, and a modification
/// that names none is `400`, as its type does not match a first version (ITS-REST
/// `responses/400_CONTRIBUTION.yaml`). Nothing is committed.
#[tokio::test]
async fn a_stale_or_absent_preceding_version_is_refused() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let settings = common::access_settings("open", &[]);
    let (status, _, answer) = commit(&app, &ehr, "root", &version(&vo, 7), &settings).await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{answer}");
    let committer = crate::ehr_access_gate::committer("root");
    let mut set = contribution_of(&ehr_access(&settings), &version(&vo, 1), &committer);
    if let Some(members) = set["versions"][0].as_object_mut() {
        members.remove("preceding_version_uid");
    }
    let body = ("application/json", set.to_string());
    let (status, _, answer) = contribute(&app, &ehr, "root", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
}

/// A write to an EHR the store does not hold is `404`.
#[tokio::test]
async fn an_absent_ehr_is_404() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let settings = common::access_settings("open", &[]);
    let (status, _, answer) = commit(&app, NOBODY, "root", &version(NOBODY, 1), &settings).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
}

/// A caller the current settings do not name a gate-keeper is refused with
/// `403`, and nothing is committed.
#[tokio::test]
async fn a_caller_who_is_no_gate_keeper_is_refused() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let root = common::basic_person(&pool, "root").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[root]),
    )
    .await;
    let settings = common::access_settings("open", &[]);
    let (status, _, answer) = commit(&app, &ehr, "nurse", &version(&vo, 2), &settings).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(answer.contains("gate-keeper"), "{answer}");
    assert_eq!(versions(&app, &ehr).await, 2);
}

/// A body that is no CONTRIBUTION is `400`, one in canonical XML is `415`, and
/// settings whose directive names a party the store does not hold are `422`.
/// Nothing is committed.
#[tokio::test]
async fn a_body_that_is_no_valid_ehr_access_is_refused() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    for (content_type, body, refused) in [
        (
            "application/json",
            "{\"_type\": \"CONTRIBUTION\"",
            StatusCode::BAD_REQUEST,
        ),
        (
            "application/xml",
            "<contribution/>",
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
    ] {
        let sent = (content_type, String::from(body));
        let (status, _, answer) = contribute(&app, &ehr, "root", sent).await;
        assert_eq!(status, refused, "{answer}");
    }

    let nurse = common::basic_person(&pool, "nurse").await;
    let mut settings = common::access_settings("open", &[nurse]);
    settings["directives"] = json!([directive(
        "consent",
        "permit",
        &json!({ "applies_to": naming(NOBODY.parse().expect("a UUID")) }),
    )]);
    let (status, _, answer) = commit(&app, &ehr, "root", &version(&vo, 1), &settings).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer.contains(NOBODY), "the party is named: {answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
}

/// A gate-keeper's CONTRIBUTION whose settings no longer name them is stored
/// and answered as stored, though they may not read it back (ITS-REST overview
/// `Requests_and_responses.md` §HTTP status codes, `201`).
#[tokio::test]
async fn a_contribution_its_writer_may_not_read_is_answered_as_stored() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    let root = common::basic_person(&pool, "root").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[nurse]),
    )
    .await;
    let set = crate::ehr_access_gate::access_contribution_over(
        &json!({ "ehr_access": { "id": { "value": vo } } }),
        &common::access_settings("open", &[root]),
        2,
        "nurse",
    );
    let uri = format!("{BASE}/ehr/{ehr}/contribution");
    let request = common::req("POST", uri.clone())
        .auth(credential("nurse"))
        .prefer_representation()
        .json(set.to_string())
        .build();
    let (status, headers, said) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(headers["preference-applied"], "return=minimal");
    let uid = common::etag_uid(&headers);
    assert!(
        headers[header::LOCATION]
            .to_str()
            .is_ok_and(|at| at.ends_with(&format!("{uri}/{uid}"))),
        "{headers:?}"
    );
    assert_eq!(versions(&app, &ehr).await, 3, "one version is stored");
    let uri = format!("{uri}/{uid}");
    let (status, said) = send(&app, "GET", &uri, "nurse", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{said}");
}

/// The answer of a commit of the settings names the CONTRIBUTION in `ETag` and
/// `Location`, and its body follows `Prefer` (ITS-REST overview
/// `Requests_and_responses.md` §Representation details,
/// `responses/201_CONTRIBUTION.yaml`).
#[tokio::test]
async fn the_answer_of_a_commit_follows_the_preference() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let root = common::basic_person(&pool, "root").await;
    let access = ehr_access(&common::access_settings("open", &[root]));
    let committer = crate::ehr_access_gate::committer("root");
    let uri = format!("{BASE}/ehr/{ehr}/contribution");
    for (preceding, prefer) in (1..).zip([
        "return=minimal",
        "return=identifier",
        "return=representation",
    ]) {
        let set = contribution_of(&access, &version(&vo, preceding), &committer);
        let request = common::req("POST", uri.clone())
            .auth(credential("root"))
            .header("Prefer", prefer)
            .json(set.to_string())
            .build();
        let (status, headers, said) = common::send(&app, request).await;
        assert_eq!(status, StatusCode::CREATED, "{prefer}: {said}");
        assert_eq!(headers["preference-applied"], prefer);
        let uid = common::etag_uid(&headers);
        assert!(
            headers[header::LOCATION]
                .to_str()
                .is_ok_and(|at| at.ends_with(&format!("{uri}/{uid}"))),
            "{prefer}: {headers:?}"
        );
        assert_eq!(said.is_empty(), prefer == "return=minimal", "{said}");
        assert!(said.is_empty() || said.contains(&uid), "{prefer}: {said}");
    }
}

/// Our own design (#8361): an opt-out that the journal of withdrawals cannot
/// take is not committed, and the answer says so.
#[tokio::test]
async fn settings_the_journal_cannot_take_are_answered_503() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    sqlx::query("UPDATE clinical.withdrawal_head SET kept = true, refusing = true")
        .execute(&pool)
        .await
        .expect("the store notes it");
    let root = common::basic_person(&pool, "root").await;
    let settings = common::access_settings("open", &[root]);
    let (status, headers, answer) = commit(&app, &ehr, "root", &version(&vo, 1), &settings).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    assert!(headers.contains_key(header::RETRY_AFTER));
    assert!(answer.contains("nothing was changed"), "{answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
}

/// The journal of withdrawals takes the change of settings alone (our own
/// design, #8361): while it cannot, a COMPOSITION commits, and settings beside
/// one are refused with it, since a set is stored whole or not at all (RM
/// common `master06-change_control_package.adoc` §Contributions).
#[tokio::test]
async fn a_journal_that_refuses_holds_up_the_settings_alone() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    sqlx::query("UPDATE clinical.withdrawal_head SET kept = true, refusing = true")
        .execute(&pool)
        .await
        .expect("the store notes it");
    let root = common::basic_person(&pool, "root").await;
    let access = ehr_access(&common::access_settings("open", &[root]));
    let mut both = contribution_of(
        &access,
        &version(&vo, 1),
        &crate::ehr_access_gate::committer("root"),
    );
    let mut added = both["versions"][0].clone();
    let created = crate::commit_set_rules_http::audit("249", "creation");
    added["commit_audit"]["change_type"] = created["change_type"].clone();
    added["data"] = common::ips_canonical_composition();
    added
        .as_object_mut()
        .expect("a member")
        .remove("preceding_version_uid");
    added["data"]
        .as_object_mut()
        .expect("a COMPOSITION")
        .remove("uid");
    let mut alone = both.clone();
    alone["versions"] = json!([added.clone()]);
    both["versions"]
        .as_array_mut()
        .expect("the members")
        .push(added);
    let compositions = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM clinical.version WHERE kind = 'COMPOSITION'")
            .fetch_one(&pool)
            .await
            .expect("the stored versions")
    };

    let body = ("application/json", both.to_string());
    let (status, _, answer) = contribute(&app, &ehr, "root", body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
    assert_eq!(compositions().await, 0, "the set is refused whole");

    let body = ("application/json", alone.to_string());
    let (status, _, answer) = contribute(&app, &ehr, "root", body).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    assert_eq!(compositions().await, 1);
}
