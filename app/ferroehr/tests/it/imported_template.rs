// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The rows of a composition copied from another system name the template its
//! content states, whether this server holds that template or not, by each way in:
//! the import of an EHR Extract and the load of an archive. The copy itself stays
//! as it was received (RM common master06 §Copying). No openEHR spec governs the
//! rows: our own design.

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::storage::template_repo::register_template_ref;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::admin_fixture::archive_dir;
use crate::fixtures::uv;
use crate::service_import_notices::{exported_with_a_composition, extract_of, with_compositions};
use crate::whole_repository::WholeRepository as _;

/// A template no server of these tests holds.
const ABSENT: &str = "Invented.Absent.v1";
/// The `template_id` the IPS template declares and its composition states.
const IPS: &str = "International Patient Summary";

/// The text of the file `rel` of the repository, beside this crate.
fn file(rel: &str) -> String {
    let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// A composition of the IPS template.
fn ips() -> Value {
    serde_json::from_str(&file(
        "../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/\
         ips_canonical.json",
    ))
    .expect("the IPS composition")
}

/// `exported` with each composition stating `template`.
fn stating(exported: &Value, template: &str) -> Value {
    with_compositions(exported, |held| {
        held["archetype_details"]["template_id"] =
            json!({ "_type": "TEMPLATE_ID", "value": template });
    })
}

/// The composition of `ehr` with the template its version and its head name.
async fn named(pool: &PgPool, ehr: EhrId) -> (VoId, Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT h.vo_id, v.template_id, h.template_id FROM clinical.vo_head h \
         JOIN clinical.version v ON v.vo_id = h.vo_id \
          AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.ehr_id = $1 AND h.kind = 'COMPOSITION'",
    )
    .bind(ehr.0)
    .fetch_one(pool)
    .await
    .expect("the composition's rows")
}

/// How many compositions a query by `template` finds.
async fn found(svc: &FerroEhrService, template: &str) -> usize {
    let aql = format!(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/archetype_details/template_id/value = '{template}'"
    );
    let outcome = Box::pin(svc.execute_aql(&aql, None, &AqlQueryRequest::default()))
        .await
        .expect("the query runs");
    outcome.result_set.to_value().expect("a result set")["rows"]
        .as_array()
        .map_or(0, Vec::len)
}

/// An import names the template the composition states, a query by it finds the
/// composition, and the name is not taken for a template of this server.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn an_import_names_a_template_this_server_does_not_hold() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (ehr, exported) = Box::pin(exported_with_a_composition(&source)).await;
    let (db, svc) = crate::fixtures::service().await;
    Box::pin(svc.import_ehr(None, extract_of(&stating(&exported, ABSENT)), &Unscoped))
        .await
        .expect("the import");

    let (_, version, head) = named(&db.pool(), ehr).await;
    assert_eq!(version.as_deref(), Some(ABSENT));
    assert_eq!(head.as_deref(), Some(ABSENT));
    assert_eq!(found(&svc, ABSENT).await, 1);
    let templates = svc.registered_templates();
    assert!(
        !templates.holds(ABSENT).await.expect("asked"),
        "a stated name is no template of this server"
    );

    let mut tx = db.pool().begin().await.expect("a transaction");
    register_template_ref(&mut tx, ABSENT)
        .await
        .expect("registered");
    tx.commit().await.expect("committed");
    assert!(
        templates.holds(ABSENT).await.expect("asked"),
        "the template is held once this server provides it"
    );
}

/// A composition version whose rows name no template is listed as it is written, and
/// a start takes it off the list also where its content states none.
#[tokio::test]
async fn a_version_without_a_template_is_listed_until_a_start_has_read_it() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (ehr, exported) = Box::pin(exported_with_a_composition(&source)).await;
    let (db, svc) = crate::fixtures::service().await;
    let unstated = with_compositions(&exported, |held| {
        if let Some(details) = held["archetype_details"].as_object_mut() {
            details.remove("template_id");
        }
    });
    Box::pin(svc.import_ehr(None, extract_of(&unstated), &Unscoped))
        .await
        .expect("the import");
    let (vo_id, version, _) = named(&db.pool(), ehr).await;
    assert_eq!(version, None);
    let listed = || async {
        sqlx::query_scalar::<_, VoId>("SELECT vo_id FROM clinical.version_without_template")
            .fetch_all(&db.pool())
            .await
            .expect("the list")
    };
    assert_eq!(listed().await, [vo_id]);
    assert_eq!(svc.fill_stated_templates().await.expect("the start"), 0);
    assert_eq!(listed().await, Vec::<VoId>::new());
}

/// A start marks the name of a template this server provides as provisioned, also
/// where the replica that took the upload left it as a copy stated it.
#[tokio::test]
async fn a_start_provisions_the_name_of_a_template_this_server_holds() {
    let (db, svc) = crate::fixtures::service().await;
    svc.template_adl14_upload(&file(
        "../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt",
    ))
    .await
    .expect("the IPS template");
    sqlx::query("UPDATE clinical.template_ref SET provisioned = false")
        .execute(&db.pool())
        .await
        .expect("the name is only stated");
    let provisioned = || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT provisioned FROM clinical.template_ref WHERE template_id = $1",
        )
        .bind(IPS)
        .fetch_one(&db.pool())
        .await
        .expect("the name")
    };
    assert!(!provisioned().await);
    svc.fill_stated_templates().await.expect("the start");
    assert!(provisioned().await);
}

/// Exports the store of `svc` and loads it into a fresh one, whose database, server
/// and load reports it returns.
async fn loaded(
    svc: &FerroEhrService,
) -> (
    testkit::TestDb,
    FerroEhrService,
    Vec<ferroehr::service::admin::types::DumpLoadFailReport>,
) {
    let dir = archive_dir();
    let reports = Box::pin(svc.export_ehrs(dir.clone(), ExportSpec::canonical_json(1024)))
        .await
        .expect("the export");
    assert!(reports.is_empty(), "{reports:?}");
    let (db, target) = crate::fixtures::service().await;
    let reports = Box::pin(target.load_ehrs(dir.clone()))
        .await
        .expect("the load");
    std::fs::remove_dir_all(&dir).expect("the archive goes");
    (db, target, reports)
}

/// The load of an archive names the template an imported composition states, also
/// where the archive of an earlier candidate leaves it out.
#[tokio::test]
async fn a_load_names_the_template_of_an_imported_composition() {
    let (_source_db, source) = crate::fixtures::service().await;
    let (ehr, exported) = Box::pin(exported_with_a_composition(&source)).await;
    let (middle_db, middle) = crate::fixtures::service().await;
    Box::pin(middle.import_ehr(None, extract_of(&stating(&exported, ABSENT)), &Unscoped))
        .await
        .expect("the import");

    let (db, target, reports) = loaded(&middle).await;
    assert!(reports.is_empty(), "{reports:?}");
    let (_, version, head) = named(&db.pool(), ehr).await;
    assert_eq!(
        (version.as_deref(), head.as_deref()),
        (Some(ABSENT), Some(ABSENT))
    );
    assert_eq!(found(&target, ABSENT).await, 1);

    for statement in [
        "UPDATE clinical.version SET template_id = NULL",
        "UPDATE clinical.vo_head SET template_id = NULL",
    ] {
        sqlx::query(statement)
            .execute(&middle_db.pool())
            .await
            .expect("the rows lose their template");
    }
    let (db, _target, reports) = loaded(&middle).await;
    assert!(reports.is_empty(), "{reports:?}");
    let (_, version, head) = named(&db.pool(), ehr).await;
    assert_eq!(
        (version.as_deref(), head.as_deref()),
        (Some(ABSENT), Some(ABSENT))
    );
}

/// A composition committed against a template the loading server does not hold is
/// reported and not loaded, by the template's name.
#[tokio::test]
async fn a_load_still_refuses_a_composition_committed_against_an_absent_template() {
    let (_db, source) = crate::fixtures::service().await;
    source
        .template_adl14_upload(&file(
            "../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt",
        ))
        .await
        .expect("the IPS template");
    let ehr = crate::fixtures::create_ehr(&source).await;
    Box::pin(source.create_composition(ehr, uv(&ips(), "249", None)))
        .await
        .expect("the commit");

    let (_target_db, _target, reports) = loaded(&source).await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    let said = reports[0].error.as_deref().unwrap_or_default();
    assert!(said.contains(IPS), "{said}");
}
