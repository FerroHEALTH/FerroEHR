// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A version is named by all three parts of its `OBJECT_VERSION_ID`, and no
//! part of a commit is dropped (#8245), against a real `PostgreSQL`.
//!
//! RM common `master06-change_control_package.adoc` §Distributed Versioning:
//! "the scheme uses the tuple {`object_id`, `creating_system_id`,
//! `version_tree_id`} to globally uniquely identify any openEHR VERSION
//! object"; BASE `base_types` master05 §"Composite Identifiers and Case".

use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::platform_service::PlatformService;
use ferroehr::storage::version_repo::read;
use openehr_its::rest::generated::common::UpdateItemTag;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::admin_fixture::{archive_dir, repository};
use crate::fixtures::{
    attestation_by, commit_audit, composition, create_ehr, first_version_uid, folder, lifecycle,
    uv, vo_of,
};

/// A system that created none of the versions below.
const OTHER: &str = "other.example.org";

/// `uid` with [`OTHER`] as its `creating_system_id`.
fn of_other_system(uid: &str) -> String {
    let mut parts = uid.split("::");
    let object = parts.next().expect("object id");
    let tree = parts.nth(1).expect("version tree id");
    format!("{object}::{OTHER}::{tree}")
}

/// One member of `change` over `preceding`, in `state`.
fn member(change: (&str, &str), preceding: &str, state: &str) -> Value {
    json!({
        "preceding_version_uid": { "value": preceding },
        "lifecycle_state": lifecycle(state),
        "commit_audit": commit_audit(change.0, change.1, "author")
    })
}

/// The CONTRIBUTION of `members`.
fn contribution(members: &[Value]) -> Value {
    json!({ "versions": members, "audit": commit_audit("251", "modification", "author") })
}

/// `member` with `data`.
fn with_data(mut member: Value, data: Value) -> Value {
    member["data"] = data;
    member
}

/// `member` with one attestation.
fn attested(mut member: Value) -> Value {
    member["attestations"] = json!([attestation_by("senior reviewer", "authorised", false)]);
    member
}

async fn first_composition(svc: &FerroEhrService, ehr: EhrId) -> String {
    svc.create_composition(ehr, uv(&composition("v1"), "249", None))
        .await
        .expect("composition v1")
        .version_uid()
}

/// The versions and attestations stored of `vo`.
async fn stored(pool: &PgPool, vo: VoId) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM version WHERE vo_id = $1), \
                (SELECT count(*) FROM vo_attestation WHERE vo_id = $1)",
    )
    .bind(vo)
    .fetch_one(pool)
    .await
    .expect("the stored rows count")
}

#[tokio::test]
async fn a_member_naming_another_creating_system_names_no_version() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let v1 = first_composition(&svc, ehr).await;
    let vo: VoId = vo_of(&v1).parse().expect("vo id");
    let foreign = of_other_system(&v1);
    let modification = ("251", "modification");

    for (what, body) in [
        (
            "modification",
            with_data(
                member(modification, &foreign, "532"),
                composition("another's v2"),
            ),
        ),
        ("deletion", member(("523", "deleted"), &foreign, "523")),
        // An attestation takes the member off the one-statement path.
        (
            "attested modification",
            attested(with_data(
                member(modification, &foreign, "532"),
                composition("another's v2"),
            )),
        ),
    ] {
        let refused = svc
            .create_ehr_contribution(ehr, contribution(&[body]))
            .await
            .expect_err(what);
        assert!(
            matches!(refused, ServiceError::VersionConflict(_)),
            "{what}: {refused:?}"
        );
    }
    let refused = svc
        .create_ehr_contribution(
            ehr,
            contribution(&[attested(member(("666", "attestation"), &foreign, "532"))]),
        )
        .await
        .expect_err("attestation");
    assert!(
        matches!(
            refused,
            ServiceError::NotFound(_) | ServiceError::BadRequest(_)
        ),
        "attestation: {refused:?}"
    );
    assert_eq!(
        stored(&db.pool(), vo).await,
        (1, 0),
        "a refused member stores nothing"
    );

    // The identifier compares without regard to case.
    let own = v1.replace("::localhost::", "::LOCALHOST::");
    assert_ne!(own, v1, "the server's own system id has letters");
    let committed = svc
        .create_ehr_contribution(
            ehr,
            contribution(&[with_data(
                member(modification, &own, "532"),
                composition("v2"),
            )]),
        )
        .await
        .expect("another case of the right system id names the version");
    assert!(first_version_uid(&committed.body).ends_with("::2"));
}

#[tokio::test]
async fn a_deletion_keeps_its_attestations() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let v1 = first_composition(&svc, ehr).await;
    let deleted = svc
        .create_ehr_contribution(
            ehr,
            contribution(&[attested(member(("523", "deleted"), &v1, "523"))]),
        )
        .await
        .expect("an attested deletion commits");
    let v2 = first_version_uid(&deleted.body);
    let version = svc
        .composition_version_envelope(ehr, v2.parse().expect("ovid"))
        .await
        .expect("the deleted version reads")
        .body;
    assert_eq!(
        version["lifecycle_state"]["defining_code"]["code_string"],
        "523"
    );
    let attestations = version["attestations"]
        .as_array()
        .expect("the attestations of the deleted version");
    assert_eq!(attestations.len(), 1, "{version}");
    assert_eq!(attestations[0]["reason"]["value"], "authorised");
}

/// Commits `versions` more versions of the `EHR_STATUS` and of the COMPOSITION
/// `v1`, two of each in one CONTRIBUTION; the COMPOSITION's container and the
/// instant they were committed at.
async fn two_versions_in_one_contribution(
    svc: &FerroEhrService,
    pool: &PgPool,
    ehr: EhrId,
) -> (VoId, String) {
    let v1 = first_composition(svc, ehr).await;
    let vo: VoId = vo_of(&v1).parse().expect("vo id");
    let v2 = v1.replace("::1", "::2");
    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the EHR_STATUS reads")
        .body;
    let status_v1 = status["uid"]["value"]
        .as_str()
        .expect("the EHR_STATUS uid")
        .to_owned();
    status.as_object_mut().expect("an object").remove("uid");
    let mut last = status.clone();
    last["is_queryable"] = json!(false);
    let over = |preceding: &str, data: Value| {
        with_data(member(("251", "modification"), preceding, "532"), data)
    };
    svc.create_ehr_contribution(
        ehr,
        contribution(&[
            over(&v1, composition("v2")),
            over(&v2, composition("v3")),
            over(&status_v1, status),
            over(&status_v1.replace("::1", "::2"), last),
        ]),
    )
    .await
    .expect("a CONTRIBUTION may hold two versions of one object");
    let at: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT max(committed_at) FROM version WHERE vo_id = $1")
            .bind(vo)
            .fetch_one(pool)
            .await
            .expect("the commit time");
    (vo, at.to_jiff().to_string())
}

#[tokio::test]
async fn of_two_versions_committed_at_once_the_later_in_the_tree_is_in_force() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let (vo, at) = two_versions_in_one_contribution(&svc, &pool, ehr).await;

    let matched = sqlx::query(read::VERSION_AT_SQL)
        .bind(vo)
        .bind(&at)
        .fetch_all(&pool)
        .await
        .expect("the read at a time runs");
    assert_eq!(matched.len(), 1, "one version is in force at an instant");
    let version = svc
        .composition_version_at_time(ehr, vo, Some(at.clone()))
        .await
        .expect("the version at the commit time")
        .body;
    assert!(
        version["uid"]["value"]
            .as_str()
            .is_some_and(|uid| uid.ends_with("::3")),
        "{version}"
    );
    let status = svc
        .ehr_object(ehr, EhrObject::Status, Some(at))
        .await
        .expect("the EHR_STATUS at the commit time")
        .body;
    assert_eq!(status["is_queryable"], json!(false), "{status}");
}

/// A read at a time less than a microsecond before a commit answers what was
/// in force then, never the version committed after it: RM common
/// `versioned_object` §Functions, `version_at_time` returns the version for
/// the time asked for (#8305).
#[tokio::test]
async fn a_read_just_before_a_commit_answers_no_version_of_it() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let (vo, at) = two_versions_in_one_contribution(&svc, &pool, ehr).await;
    let committed: jiff::Timestamp = at.parse().expect("the commit time");
    let beside = |nanos: i64| (committed + jiff::SignedDuration::from_nanos(nanos)).to_string();

    let version = svc
        .composition_version_at_time(ehr, vo, Some(beside(-400)))
        .await
        .expect("the version before the commit")
        .body;
    assert!(
        version["uid"]["value"]
            .as_str()
            .is_some_and(|uid| uid.ends_with("::1")),
        "{version}"
    );
    let status = svc
        .ehr_object(ehr, EhrObject::Status, Some(beside(-400)))
        .await
        .expect("the EHR_STATUS before the commit")
        .body;
    assert_ne!(status["is_queryable"], json!(false), "{status}");

    let within = async |from: Option<String>, to: Option<String>| {
        svc.admin_list_contributions(PlatformService::Ehr, Some((from, to)))
            .await
            .expect("the CONTRIBUTIONs list")
            .len()
    };
    assert_eq!(within(Some(at.clone()), Some(at.clone())).await, 1);
    let until_the_commit = within(None, Some(at.clone())).await;
    let until_just_before = within(None, Some(beside(-400))).await;
    assert_eq!(until_just_before + 1, until_the_commit);
    assert_eq!(within(Some(beside(400)), None).await, 0);

    svc.create_directory(ehr, uv(&folder("root"), "249", None))
        .await
        .expect("the directory is created");
    let created: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "SELECT max(committed_at) FROM version WHERE ehr_id = $1 AND kind = 'FOLDER'",
    )
    .bind(ehr)
    .fetch_one(&pool)
    .await
    .expect("the commit time of the directory");
    let created = created.to_jiff();
    svc.get_directory_at_time(ehr, Some(created.to_string()), None)
        .await
        .expect("the directory at its commit time");
    let before = created - jiff::SignedDuration::from_nanos(400);
    assert!(
        svc.get_directory_at_time(ehr, Some(before.to_string()), None)
            .await
            .is_err(),
        "no directory was in force before it was committed"
    );
}

#[tokio::test]
async fn an_archive_with_two_versions_of_one_contribution_loads() {
    let (_source_db, pool, source) = repository().await;
    let (_target_db, _target_pool, target) = repository().await;
    let ehr = create_ehr(&source).await;
    let (vo, at) = two_versions_in_one_contribution(&source, &pool, ehr).await;

    let dir = archive_dir();
    let failed = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("export");
    assert!(failed.is_empty(), "{failed:?}");
    let failed = target.load_ehrs(dir.clone()).await.expect("load");
    std::fs::remove_dir_all(&dir).expect("remove the archive");
    assert!(failed.is_empty(), "{failed:?}");
    let version = target
        .composition_version_at_time(ehr, vo, Some(at))
        .await
        .expect("the loaded version at the commit time")
        .body;
    assert!(
        version["uid"]["value"]
            .as_str()
            .is_some_and(|uid| uid.ends_with("::3")),
        "{version}"
    );
}

#[tokio::test]
async fn a_tag_belongs_to_a_version_named_in_full() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let v1 = first_composition(&svc, ehr).await;
    let foreign = of_other_system(&v1);
    let tag = || UpdateItemTag {
        key: "reviewed".to_owned(),
        value: Some("true".to_owned()),
        target_path: None,
    };
    let at = |uid: &str| crate::fixtures::at(uid);

    let put = svc
        .target_tags_replace(ehr, at(&foreign), "COMPOSITION", vec![tag()], None)
        .await;
    assert!(matches!(put, Err(ServiceError::NotFound(_))), "{put:?}");
    let get = svc.target_tags_get(ehr, at(&foreign), "COMPOSITION").await;
    assert!(matches!(get, Err(ServiceError::NotFound(_))), "{get:?}");
    let delete = svc
        .target_tag_delete(ehr, at(&foreign), "COMPOSITION", "reviewed".to_owned())
        .await;
    assert!(
        matches!(delete, Err(ServiceError::NotFound(_))),
        "{delete:?}"
    );

    // Another case of the right system id reaches the one collection.
    let own = v1.replace("::localhost::", "::LOCALHOST::");
    assert_ne!(own, v1, "the server's own system id has letters");
    svc.target_tags_replace(ehr, at(&own), "COMPOSITION", vec![tag()], None)
        .await
        .expect("the version is named");
    let tags = svc
        .target_tags_get(ehr, at(&v1), "COMPOSITION")
        .await
        .expect("the tags of the version");
    assert_eq!(tags.len(), 1, "{tags:?}");
    let served = openehr_its::json::to_canonical_value(&tags[0]);
    assert_eq!(served["target"]["value"], json!(v1));
}
