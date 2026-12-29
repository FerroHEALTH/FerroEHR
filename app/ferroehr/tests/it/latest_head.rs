// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a party or the settings of an EHR grant follows the version added last,
//! on the trunk or a branch (RM common `VERSIONED_OBJECT.latest_version`).
//!
//! A change to a version copied from another system is a branch (RM common
//! master06 §Subsequent Local Modifications), so each case makes its object a
//! copy. One to a version committed here is the next of its line, whatever id
//! this system had then. No openEHR spec governs the head row: our own design.

use ferroehr::ids::{EhrId, VoId};
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::access_projection::Rebuild;
use ferroehr::service::ehr::scope::Unscoped;
use serde_json::Value;
use sqlx::PgPool;

use crate::fixtures::{composition, create_ehr, service, uv};
use crate::policy_fixtures::{as_admin, capability, delete, granted, granting, of_client, role};
use crate::service_ehr_access::{access_contribution, administrator, as_caller, kept, setup};

/// The system the copies come from.
const FOREIGN: &str = "sysA.example.org";
/// The id a renamed system takes.
const RENAMED: &str = "renamed.example.org";
/// The client whose grants the cases read.
const CLIENT: &str = "ward-relay";

/// The capability of the right the cases withdraw.
fn right() -> Value {
    capability("access_demographic", &[])
}

/// Whether [`CLIENT`] holds [`right`].
async fn holds(svc: &FerroEhrService) -> bool {
    of_client(svc, CLIENT)
        .await
        .holds(Operation::AccessDemographic)
}

/// The container of the version `uid`.
fn container(uid: &str) -> VoId {
    uid.split("::")
        .next()
        .and_then(|id| id.parse().ok())
        .expect("a version uid")
}

/// Makes the first version `uid` of an object in `schema` a copy from [`FOREIGN`],
/// as an import stores one; the uid it then has.
async fn copied(pool: &PgPool, schema: &str, uid: &str) -> String {
    let marked = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {schema}.version SET creating_system_id = $2, \
             wrapped_original = '{{\"contribution\": {{}}, \"commit_audit\": {{}}}}'::jsonb \
         WHERE vo_id = $1"
    )))
    .bind(container(uid).0)
    .bind(FOREIGN)
    .execute(pool)
    .await
    .expect("the version is a copy");
    assert_eq!(marked.rows_affected(), 1, "one version");
    format!("{}::{FOREIGN}::1", container(uid))
}

/// Puts the head of `object` in `schema` at the latest of its trunk.
pub(crate) async fn head_on_trunk(pool: &PgPool, schema: &str, object: VoId) {
    let moved = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {schema}.vo_head h SET trunk_head_sys_version = v.sys_version, \
             trunk_head_content_key = v.content_key, lifecycle_state = v.lifecycle_state \
         FROM {schema}.version v \
         WHERE h.vo_id = $1 AND v.vo_id = h.vo_id AND v.sys_version = ( \
             SELECT max(t.sys_version) FROM {schema}.version t \
             WHERE t.vo_id = h.vo_id AND t.branch_number = 0)"
    )))
    .bind(object.0)
    .execute(pool)
    .await
    .expect("the head goes back");
    assert_eq!(moved.rows_affected(), 1, "one head goes back");
}

#[tokio::test]
async fn a_role_ended_on_a_branch_grants_nothing() {
    let (db, svc) = service().await;
    let svc = granting(svc).await;
    let (_, uid) = granted(&svc, CLIENT, &[right()]).await;
    let uid = copied(&db.pool(), "party", &uid).await;
    assert!(holds(&svc).await);

    delete(&svc, PartyKind::Role, &uid).await;
    assert!(!holds(&svc).await, "the ended role grants nothing");
    svc.refill_binding_table().await.expect("the refill");
    assert!(!holds(&svc).await, "nor after a refill");
}

#[tokio::test]
async fn a_role_changed_on_a_branch_goes_on_from_that_change() {
    let (db, svc) = service().await;
    let svc = granting(svc).await;
    let (agent, uid) = granted(&svc, CLIENT, &[right()]).await;
    let container = container(&uid);
    let uid = copied(&db.pool(), "party", &uid).await;
    let local = ferroehr::service::DEFAULT_SYSTEM_ID;
    let narrowed = role(agent, &[capability("query_system_wide", &[])]);
    let write = |uid: String, body: Value| {
        let svc = svc.clone();
        async move {
            let mut write = ferroehr::service::version_update::WriteRequest::new(
                crate::typed_body::typed(&body),
            );
            write.lifecycle_state = Some("532".to_owned());
            write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
            as_admin(async {
                Box::pin(svc.party_update(
                    PartyKind::Role,
                    container,
                    crate::fixtures::if_match(&uid),
                    write,
                ))
                .await
            })
            .await
            .expect("the ROLE is changed")
            .meta
            .expect("a version")
            .uid
        }
    };
    let branch = write(uid, narrowed.clone()).await;
    assert_eq!(branch, format!("{container}::{local}::1.1.1"));
    assert!(!holds(&svc).await, "the capability is withdrawn");
    let next = write(branch, role(agent, &[right()])).await;
    assert_eq!(
        next,
        format!("{container}::{local}::1.1.2"),
        "the change follows the one before it"
    );
    assert!(holds(&svc).await);
}

#[tokio::test]
async fn a_start_brings_a_stored_role_to_its_latest_version() {
    let (db, svc) = service().await;
    let svc = granting(svc).await;
    let (_, uid) = granted(&svc, CLIENT, &[right()]).await;
    let uid = copied(&db.pool(), "party", &uid).await;
    delete(&svc, PartyKind::Role, &uid).await;
    head_on_trunk(&db.pool(), "party", container(&uid)).await;
    svc.refill_binding_table().await.expect("the refill");
    assert!(holds(&svc).await, "the grant of the trunk version");

    let moved = svc.point_heads_at_latest().await.expect("the step");
    assert_eq!(moved, 1);
    assert!(!holds(&svc).await);
    let again = svc.point_heads_at_latest().await.expect("the step");
    assert_eq!(again, 0, "a head at the latest version stays");
}

/// Whether `ehr` has settings in force.
async fn in_force(svc: &FerroEhrService, ehr: EhrId) -> bool {
    svc.current_ehr_access_settings(ehr)
        .await
        .expect("the settings read")
        .is_some()
}

/// Has the administrator write settings that keep `guardian` over the copy
/// `ehr` holds, which is a branch; the id of the `EHR_ACCESS`.
async fn settings_on_a_branch(
    pool: &PgPool,
    svc: &FerroEhrService,
    ehr: EhrId,
    guardian: uuid::Uuid,
) -> String {
    let access = openehr_its::json::to_canonical_value(
        &svc.ehr_read(ehr).await.expect("the EHR reads").body,
    );
    let access = access["ehr_access"]["id"]["value"]
        .as_str()
        .expect("the EHR_ACCESS")
        .to_owned();
    let copy = copied(pool, "clinical", &access).await;
    let mut change = access_contribution(svc, ehr, &administrator(), 1, &kept(guardian)).await;
    change["versions"][0]["preceding_version_uid"]["value"] = Value::String(copy);
    as_caller(&administrator(), svc.create_ehr_contribution(ehr, change))
        .await
        .expect("the administrator writes the settings");
    access
}

#[tokio::test]
async fn settings_written_on_a_branch_stay_in_force_after_a_refill_and_an_import() {
    let (db, svc, ehr, guardian) = setup().await;
    settings_on_a_branch(&db.pool(), &svc, ehr, guardian).await;
    assert!(in_force(&svc, ehr).await);
    svc.rebuild_ehr_access_projection(Rebuild::Refill)
        .await
        .expect("the refill");
    assert!(in_force(&svc, ehr).await, "after a refill");

    let (_other_db, other) = service().await;
    let source = create_ehr(&other).await;
    let extract = other
        .export_ehr(source, &Unscoped)
        .await
        .expect("the export");
    let mut raw = serde_json::to_value(&extract).expect("the extract writes");
    let items = raw["chapters"][0]["items"]
        .as_array_mut()
        .expect("the items");
    items.clear();
    let landed = other
        .create_composition(source, uv(&composition("received"), "249", None))
        .await
        .expect("a composition")
        .version_uid();
    let with_composition = serde_json::to_value(
        other
            .export_ehr(source, &Unscoped)
            .await
            .expect("the second export"),
    )
    .expect("the extract writes");
    let received: Vec<Value> = with_composition["chapters"][0]["items"]
        .as_array()
        .expect("the items")
        .iter()
        .filter(|item| {
            item["item"]["uid"]["value"]
                .as_str()
                .is_some_and(|uid| landed.starts_with(uid))
        })
        .cloned()
        .collect();
    assert_eq!(received.len(), 1, "the received composition");
    raw["chapters"][0]["items"] = Value::Array(received);
    svc.import_ehr_extract(
        ehr,
        openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&raw)
            .expect("EXTRACT deserializes"),
        &Unscoped,
    )
    .await
    .expect("the import lands");
    assert!(in_force(&svc, ehr).await, "after an import");
}

/// Runs the statement by which the migration moves the heads.
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds a transaction on a raw pool connection, outside any request"
)]
async fn move_heads(pool: &PgPool) {
    let migration = include_str!("../../migrations/clinical/0023_ehr_access_latest_head.sql");
    let statement = migration
        .find("WITH latest AS")
        .and_then(|at| migration.get(at..))
        .and_then(|rest| rest.split_once(';'))
        .map(|(statement, _)| statement.to_owned())
        .expect("the migration moves the heads");
    let mut tx = pool.begin().await.expect("a transaction");
    sqlx::query("SET LOCAL search_path = clinical, ext, public")
        .execute(&mut *tx)
        .await
        .expect("the search path");
    sqlx::query(sqlx::AssertSqlSafe(statement))
        .execute(&mut *tx)
        .await
        .expect("the statement runs");
    tx.commit().await.expect("the heads are moved");
}

#[tokio::test]
async fn the_migration_brings_stored_settings_to_their_latest_version() {
    let (db, svc, ehr, guardian) = setup().await;
    let access = settings_on_a_branch(&db.pool(), &svc, ehr, guardian).await;
    head_on_trunk(&db.pool(), "clinical", container(&access)).await;
    svc.rebuild_ehr_access_projection(Rebuild::Refill)
        .await
        .expect("the refill");
    assert!(
        !in_force(&svc, ehr).await,
        "the settings of the trunk version"
    );

    move_heads(&db.pool()).await;
    svc.rebuild_ehr_access_projection(Rebuild::Fill)
        .await
        .expect("the fill of the next start");
    assert!(in_force(&svc, ehr).await, "the settings written last");
}

#[tokio::test]
async fn a_system_under_another_id_goes_on_with_its_own_data() {
    let (_db, svc) = service().await;
    let svc = granting(svc).await;
    let renamed = svc.clone().with_system_id(RENAMED);
    let ehr = create_ehr(&svc).await;
    let first = svc
        .create_composition(ehr, uv(&composition("one"), "249", None))
        .await
        .expect("a composition")
        .version_uid();
    let second = renamed
        .update_composition(
            ehr,
            container(&first),
            uv(&composition("two"), "251", Some(&first)),
        )
        .await
        .expect("its next version")
        .version_uid();
    assert_eq!(second, format!("{}::{RENAMED}::2", container(&first)));

    let (_, role) = granted(&svc, CLIENT, &[right()]).await;
    delete(&renamed, PartyKind::Role, &role).await;
    assert!(!holds(&renamed).await, "the ended role grants nothing");
}
