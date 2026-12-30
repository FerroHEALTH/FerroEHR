// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The text a sender states beside a change type or a lifecycle state is served
//! as it was committed (#8316).
//!
//! `AUDIT_DETAILS.change_type` and `ORIGINAL_VERSION.lifecycle_state` are each a
//! `DV_CODED_TEXT`, whose `value` is the rubric of its code (RM `data_types`,
//! `DV_CODED_TEXT`). openEHR publishes its rubrics in five languages and Dutch
//! is none of them, so the code alone does not give the text back.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::db::acquire::acquire;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::{WriteRequest, change_type_coded};
use ferroehr::storage::version_repo::stated::Stated;
use ferroehr::versioning::signature::config::{Mode, SigningConfig, VerifyOnRead};
use ferroehr::versioning::signature::signer::Signer;
use openehr_its::rest::generated::common::UpdateAudit;
use serde_json::{Value, json};
use sqlx::{Connection as _, PgPool};

use crate::admin_fixture::{archive_dir, party_relationship, person, repository};
use crate::fixtures::{
    attestation_by, change_type, commit_audit, composition, create_ehr, first_version_uid, folder,
    queried, tree, uid, uv, vo_of,
};
use crate::whole_repository::WholeRepository as _;

/// The two texts of a served version: beside its change type and its state.
fn texts(version: &Value) -> [&str; 2] {
    [
        &version["commit_audit"]["change_type"]["value"],
        &version["lifecycle_state"]["value"],
    ]
    .map(|text| text.as_str().expect("a coded text has a value"))
}

/// The CONTRIBUTION of one first version of `data`, in Dutch.
fn dutch(data: &Value) -> Value {
    json!({
        "audit": commit_audit("249", "nieuwe inbreng", "author"),
        "versions": [{
            "lifecycle_state": change_type("532", "volledig"),
            "commit_audit": commit_audit("249", "aanmaak", "author"),
            "data": data
        }]
    })
}

/// Commits `data` into `ehr` by [`dutch`]; its version uid and the CONTRIBUTION
/// as the commit answers it.
async fn committed(svc: &FerroEhrService, ehr: EhrId, data: &Value) -> (String, Value) {
    let created = Box::pin(svc.create_ehr_contribution(ehr, dutch(data)))
        .await
        .expect("the CONTRIBUTION commits")
        .body;
    (first_version_uid(&created), created)
}

/// The version `uid` of a composition of `ehr`, as it is served.
async fn version(svc: &FerroEhrService, ehr: EhrId, uid: &str) -> Value {
    svc.composition_version_envelope(ehr, uid.parse().expect("a version uid"))
        .await
        .expect("the version reads")
        .body
}

fn object(uid: &str) -> VoId {
    crate::fixtures::object(vo_of(uid))
}

/// The text beside the change type of the first audit of a `REVISION_HISTORY`.
fn first_audit(history: &Value) -> &Value {
    &history["items"][0]["audits"][0]["change_type"]["value"]
}

#[tokio::test]
async fn a_composition_is_read_back_as_it_was_committed() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let (uid, answered) = committed(&svc, ehr, &composition("c")).await;

    let read = version(&svc, ehr, &uid).await;
    assert_eq!(texts(&read), ["aanmaak", "volledig"]);
    let latest = svc
        .composition_version_at_time(ehr, object(&uid), None)
        .await
        .expect("the latest version")
        .body;
    assert_eq!(latest, read);
    let history = svc
        .composition_revision_history(ehr, object(&uid))
        .await
        .expect("the revision history")
        .body;
    assert_eq!(first_audit(&history), "aanmaak");

    let contribution = answered["uid"]["value"]
        .as_str()
        .expect("a CONTRIBUTION uid")
        .parse()
        .expect("a uuid");
    let own = |body: &Value| body["audit"]["change_type"]["value"].clone();
    assert_eq!(own(&answered), "nieuwe inbreng");
    for resolved in [false, true] {
        let read = svc
            .ehr_contribution(ehr, contribution, resolved)
            .await
            .expect("the CONTRIBUTION reads")
            .body;
        assert_eq!(own(&read), "nieuwe inbreng", "refs resolved: {resolved}");
    }
}

#[tokio::test]
async fn aql_answers_the_stated_texts() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    committed(&svc, ehr, &composition("dutch")).await;
    svc.create_composition(ehr, uv(&composition("english"), "249", None))
        .await
        .expect("a composition under the rubric");

    let select = "SELECT v/commit_audit/change_type/value, v/lifecycle_state/value, \
                  v/commit_audit/change_type/defining_code/code_string \
                  FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c";
    for (stated, row) in [
        ("aanmaak", json!(["aanmaak", "volledig", "249"])),
        ("creation", json!(["creation", "complete", "249"])),
    ] {
        let aql = format!("{select} WHERE v/commit_audit/change_type/value = '{stated}'");
        assert_eq!(queried(&svc, ehr, &aql).await, [row]);
    }
    let state = format!("{select} WHERE v/lifecycle_state/value = 'volledig'");
    assert_eq!(queried(&svc, ehr, &state).await.len(), 1);
}

#[tokio::test]
async fn a_status_and_a_folder_keep_the_texts() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .expect("the first status")
        .body;
    let first = uid(&status).to_owned();
    status.as_object_mut().expect("an object").remove("uid");
    let mut change = dutch(&status);
    change["versions"][0]["preceding_version_uid"] = json!({ "value": first });
    change["versions"][0]["commit_audit"] = commit_audit("251", "wijziging", "author");
    change["versions"]
        .as_array_mut()
        .expect("the members")
        .push(dutch(&folder("root"))["versions"][0].clone());
    let created = Box::pin(svc.create_ehr_contribution(ehr, change))
        .await
        .expect("the set commits")
        .body;

    let status = svc
        .ehr_object_version_at_time(ehr, EhrObject::Status, None)
        .await
        .expect("the status version")
        .body;
    assert_eq!(texts(&status), ["wijziging", "volledig"]);
    let history = svc
        .ehr_object_revision_history(ehr, EhrObject::Status)
        .await
        .expect("the status history")
        .body;
    assert_eq!(first_audit(&history), "creation", "the server's own commit");
    assert_eq!(
        history["items"][1]["audits"][0]["change_type"]["value"],
        "wijziging"
    );

    let read = svc
        .ehr_contribution(
            ehr,
            created["uid"]["value"]
                .as_str()
                .expect("a uid")
                .parse()
                .expect("a uuid"),
            true,
        )
        .await
        .expect("the CONTRIBUTION with its versions")
        .body;
    let folder = read["versions"]
        .as_array()
        .expect("the versions")
        .iter()
        .find(|version| version["data"]["_type"] == "FOLDER")
        .expect("the folder's version");
    assert_eq!(texts(folder), ["aanmaak", "volledig"]);
}

#[tokio::test]
async fn a_party_and_a_relationship_keep_the_texts() {
    let (_db, _pool, svc) = repository().await;
    let names = json!([{
        "_type": "ELEMENT", "archetype_node_id": "at0003",
        "name": { "_type": "DV_TEXT", "value": "family name" },
        "value": { "_type": "DV_TEXT", "value": "Fictitious" }
    }]);
    let mut parties = Vec::new();
    for _ in 0..2 {
        let created = svc
            .demographic_contribution_create(dutch(&person("P", &names)))
            .await
            .expect("the party commits")
            .body;
        assert_eq!(created["audit"]["change_type"]["value"], "nieuwe inbreng");
        parties.push(first_version_uid(&created));
    }
    let party = object(&parties[0]);
    let read = svc
        .versioned_party_version_get_by_id(party, tree(&parties[0]))
        .await
        .expect("the party version")
        .body;
    assert_eq!(texts(&read), ["aanmaak", "volledig"]);
    let history = svc
        .versioned_party_revision_history(party)
        .await
        .expect("the party history")
        .body;
    assert_eq!(first_audit(&history), "aanmaak");

    let between = party_relationship("knows", vo_of(&parties[0]), vo_of(&parties[1]));
    let created = svc
        .demographic_contribution_create(dutch(&between))
        .await
        .expect("the relationship commits")
        .body;
    let between = first_version_uid(&created);
    let read = svc
        .party_relationship_version_get_by_id(object(&between), tree(&between))
        .await
        .expect("the relationship version")
        .body
        .body;
    assert_eq!(texts(&read), ["aanmaak", "volledig"]);
}

/// A direct write states its texts in the committal headers, a delete too
/// (ITS-REST overview, "openehr-version and openehr-audit-details").
#[tokio::test]
async fn a_direct_write_and_a_delete_keep_the_texts() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let audit = |code: &str, text: &str| {
        let WriteRequest { audit, .. } =
            uv::<openehr_rm::prelude::Composition, WriteRequest<_>>(&composition("c"), code, None);
        let mut audit = audit.expect("the fixture states an audit");
        let mut coded = change_type_coded(code);
        text.clone_into(&mut coded.value);
        if let UpdateAudit::UpdateAudit(stated) = &mut audit {
            stated.change_type = coded;
        }
        Some(audit)
    };
    let mut write: WriteRequest<_> = uv(&composition("c"), "249", None);
    write.audit = audit("249", "Creation");
    write.lifecycle_text = Some(Stated::of_text("COMPLETE".to_owned()));
    let first = svc
        .create_composition(ehr, write)
        .await
        .expect("the composition")
        .version_uid();
    assert_eq!(
        texts(&version(&svc, ehr, &first).await),
        ["Creation", "COMPLETE"],
        "a rubric in another case"
    );

    let preceding: openehr_base::prelude::ObjectVersionId = first.parse().expect("a version uid");
    let mut delete = WriteRequest::new(());
    delete.audit = audit("523", "verwijdering");
    delete.lifecycle_text = Some(Stated::of_text("verwijderd".to_owned()));
    svc.delete_composition(ehr, &preceding, delete, &Unscoped)
        .await
        .expect("the delete commits");
    let deleted = svc
        .composition_version_envelope(
            ehr,
            first
                .replace("::1", "::2")
                .parse()
                .expect("the second version"),
        )
        .await
        .expect("the deleted version reads")
        .body;
    assert_eq!(texts(&deleted), ["verwijdering", "verwijderd"]);
}

#[tokio::test]
async fn an_attestation_keeps_the_text_of_its_change_type() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    let mut body = dutch(&composition("c"));
    let mut attestation = attestation_by("reviewer", "authorised", false);
    attestation["change_type"] = change_type("666", "bekrachtiging");
    body["versions"][0]["attestations"] = json!([attestation]);
    let created = Box::pin(svc.create_ehr_contribution(ehr, body))
        .await
        .expect("the attested composition")
        .body;
    let read = version(&svc, ehr, &first_version_uid(&created)).await;
    assert_eq!(
        read["attestations"][0]["change_type"]["value"],
        "bekrachtiging"
    );
}

/// The signature covers the texts that are served (RM common master06 §Digital
/// Signature), so a strict read verifies.
#[tokio::test]
async fn a_signed_version_verifies_with_its_texts() {
    let (_db, pool, _) = repository().await;
    let signer = Signer::from_config(&SigningConfig {
        enabled: true,
        mode: Mode::Digest,
        key_file: None,
        key_passphrase: None,
        key_passphrase_file: None,
        retired_key_files: Vec::new(),
        verify_on_read: Some(VerifyOnRead::Strict),
    })
    .expect("a strict signer");
    let svc =
        FerroEhrService::new(&crate::fixtures::shared_pools(&pool)).with_signer(Arc::new(signer));
    let ehr = create_ehr(&svc).await;
    let (uid, _) = committed(&svc, ehr, &composition("c")).await;
    let read = version(&svc, ehr, &uid).await;
    assert!(read["signature"].is_string());
    assert_eq!(texts(&read), ["aanmaak", "volledig"]);
}

/// An `EXTRACT` carries the texts, and the store that imports it serves the
/// original as it came (RM common master06 §Copying).
#[tokio::test]
async fn an_extract_carries_the_texts_into_another_store() {
    let (_source_db, _, source) = repository().await;
    let (_target_db, _, target) = repository().await;
    let ehr = create_ehr(&source).await;
    let (uid, _) = committed(&source, ehr, &composition("c")).await;
    let exported = source
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("the extract");
    let carried = crate::fixtures::find_by_xtype(&exported, "X_VERSIONED_COMPOSITION")
        .expect("the composition")["item"]["versions"][0]
        .clone();
    assert_eq!(texts(&carried), ["aanmaak", "volledig"]);

    let extract =
        openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&exported)
            .expect("a typed EXTRACT");
    target
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("the import");
    let imported = version(&target, ehr, &uid).await;
    assert_eq!(imported["_type"], "IMPORTED_VERSION");
    assert_eq!(texts(&imported["item"]), ["aanmaak", "volledig"]);
}

/// Each archive form, and the cold tier the record is moved to.
#[tokio::test]
async fn an_archive_and_the_cold_tier_keep_the_texts() {
    let (_source_db, _, source) = repository().await;
    let ehr = create_ehr(&source).await;
    let (uid, answered) = committed(&source, ehr, &composition("c")).await;
    source.archive_ehrs(&[ehr]).await.expect("the cold tier");
    let before = version(&source, ehr, &uid).await;
    assert_eq!(texts(&before), ["aanmaak", "volledig"]);

    let contribution = answered["uid"]["value"]
        .as_str()
        .expect("a uid")
        .parse()
        .expect("a uuid");
    for spec in [ExportSpec::canonical_json(1), ExportSpec::canonical_xml(1)] {
        let (_target_db, _, target) = repository().await;
        let dir = archive_dir();
        source
            .export_ehrs(dir.clone(), spec)
            .await
            .expect("the export");
        let reports = target.load_ehrs(dir).await.expect("the load");
        assert!(reports.is_empty(), "{reports:?}");
        assert_eq!(version(&target, ehr, &uid).await, before);
        let read = target
            .ehr_contribution(ehr, contribution, false)
            .await
            .expect("the CONTRIBUTION")
            .body;
        assert_eq!(read["audit"]["change_type"]["value"], "nieuwe inbreng");
    }
}

/// Takes the columns of the migration out of `schema`, with the view as the
/// baseline declares it: the store a release candidate before it left.
async fn before_the_migration(pool: &PgPool, schema: &str) {
    let baseline = include_str!("../../migrations/clinical/0003_baseline_change_control.sql");
    let (_, view) = baseline
        .split_once("CREATE VIEW commit_audit AS")
        .expect("the baseline declares the view");
    let (view, _) = view.split_once(';').expect("the statement ends");
    in_schema(
        pool,
        schema,
        &format!(
            "DROP VIEW commit_audit; \
             DROP FUNCTION commit_audit_change_type(uuid); \
             DROP TABLE commit_audit_stated; \
             ALTER TABLE commit_audit_facts DROP COLUMN change_type_text; \
             ALTER TABLE version DROP COLUMN lifecycle_state_text, \
               DROP COLUMN lifecycle_state_stated; \
             CREATE VIEW commit_audit AS {view};"
        ),
    )
    .await;
}

/// Runs `sql` with the search path a migration of `schema` runs with.
pub(crate) async fn in_schema(pool: &PgPool, schema: &str, sql: &str) {
    let mut conn = acquire(pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    let sql = format!("SET LOCAL search_path = {schema}, ext, public; {sql}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut *tx)
        .await
        .expect("the statements run");
    tx.commit().await.expect("the commit");
}

/// The files the versions and audits of `schema` lie in, which a migration that
/// rewrites a row replaces.
async fn files(pool: &PgPool, schema: &str) -> Vec<Option<i64>> {
    let mut files = Vec::new();
    for table in ["version_hot", "version_cold", "commit_audit_facts"] {
        files.push(
            sqlx::query_scalar("SELECT pg_relation_filenode($1::regclass)::bigint")
                .bind(format!("{schema}.{table}"))
                .fetch_one(pool)
                .await
                .expect("the file"),
        );
    }
    files
}

/// A store of 6.0.0-rc17 or rc18 upgrades without a rewritten row. The texts it
/// did not keep stay the English rubric, and the next commit keeps its own.
#[tokio::test]
async fn a_store_from_before_the_migration_reads_as_it_did() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    // A candidate signed the rubric it served, so its version states no other text.
    let old = svc
        .create_composition(ehr, uv(&composition("old"), "249", None))
        .await
        .expect("a version of the candidate");
    let old = format!("{}::{}::{}", old.vo_id, old.creating_system_id, old.tree);
    for (schema, migrations) in [
        (
            "clinical",
            [
                include_str!("../../migrations/clinical/0033_stated_commit_texts.sql"),
                include_str!("../../migrations/clinical/0039_stated_commit_attributes.sql"),
            ],
        ),
        (
            "party",
            [
                include_str!("../../migrations/party/0033_stated_commit_texts.sql"),
                include_str!("../../migrations/party/0036_stated_commit_attributes.sql"),
            ],
        ),
    ] {
        before_the_migration(&pool, schema).await;
        let held = files(&pool, schema).await;
        for migration in migrations {
            in_schema(&pool, schema, migration).await;
        }
        assert_eq!(files(&pool, schema).await, held, "{schema}");
    }

    let svc = FerroEhrService::new(&crate::fixtures::shared_pools(&pool));
    assert_eq!(
        texts(&version(&svc, ehr, &old).await),
        ["creation", "complete"]
    );
    let (uid, _) = committed(&svc, ehr, &composition("new")).await;
    assert_eq!(
        texts(&version(&svc, ehr, &uid).await),
        ["aanmaak", "volledig"]
    );
}

/// A transaction that read the versions and asks for the audits next is served
/// while the migration waits for it: neither ends in a deadlock.
#[tokio::test]
async fn the_migration_gives_way_to_a_running_transaction() {
    let (_db, pool, _svc) = repository().await;
    before_the_migration(&pool, "clinical").await;
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut running = conn.begin().await.expect("a transaction");
    sqlx::query("SELECT count(*) FROM clinical.version")
        .execute(&mut *running)
        .await
        .expect("the versions read");

    let migrating = pool.clone();
    let migration = tokio::spawn(ferroehr::db::acquire::request_scope(async move {
        let file = include_str!("../../migrations/clinical/0033_stated_commit_texts.sql");
        in_schema(&migrating, "clinical", file).await;
    }));
    let waits = async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT FROM pg_locks WHERE NOT granted \
             AND relation = 'clinical.version'::regclass)",
        )
        .fetch_one(&pool)
        .await
        .expect("the locks")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), waits)
        .await
        .expect("the migration waits for the versions");

    sqlx::query("SELECT count(*) FROM clinical.commit_audit_facts")
        .execute(&mut *running)
        .await
        .expect("the audits read");
    running.commit().await.expect("the commit");
    migration.await.expect("the migration ends");
}

/// An ordinary commit, under openEHR's own rubrics, stores nothing beside its codes.
#[tokio::test]
async fn the_rubric_itself_is_not_stored() {
    let (_db, pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    svc.create_composition(ehr, uv(&composition("c"), "249", None))
        .await
        .expect("the composition");
    for held in [
        "SELECT count(*) FROM version WHERE lifecycle_state_text IS NOT NULL",
        "SELECT count(*) FROM commit_audit_facts WHERE change_type_text IS NOT NULL",
        "SELECT count(*) FROM version WHERE lifecycle_state_stated IS NOT NULL",
        "SELECT count(*) FROM commit_audit_stated",
    ] {
        let held: i64 = sqlx::query_scalar(held)
            .fetch_one(&pool)
            .await
            .expect("the count");
        assert_eq!(held, 0);
    }
}
