// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Schema preparation for a storage domain in a database of its own: the
//! party domain prepared and verified in a second database, on that
//! database's `[database.party] migrate_url` credential.
//!
//! NOTE: no openEHR spec governs migration mechanics or database roles — our
//! own design/extension.

use crate::fixtures::{migration_files, throwaway_password, with_role};
use ferroehr::config::deployment::DeploymentProfile;
use ferroehr::db::domain::{Domain, DomainDsn};
use ferroehr::db::{DbConfig, DbError, MigrationMode};
use ferrohealth_secret::secret_url::SecretUrl;

/// A fresh login role that is a member of `domain_role` and nothing else,
/// returned as `(login, password)`.
async fn login(db: &testkit::TestDb, suffix: &str, domain_role: &str) -> (String, String) {
    let login = format!("{}_{suffix}", db.name());
    let password = throwaway_password();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE ROLE {login} LOGIN PASSWORD '{password}' IN ROLE {domain_role}"
    )))
    .execute(&db.pool())
    .await
    .expect("create the login role");
    (login, password)
}

/// The first database's DSN for every domain but party, and the second
/// database for party: on its runtime login, and on the harness credential
/// as that database's migrator.
fn relocated_party(runtime: &str, migrator: &str) -> DomainDsn {
    DomainDsn {
        url: Some(SecretUrl::new(runtime)),
        migrate_url: Some(SecretUrl::new(migrator)),
        ..Default::default()
    }
}

/// `settings` with the party domain placed as `party` says.
fn with_party(settings: &DbConfig, party: &DomainDsn) -> DbConfig {
    DbConfig {
        party: party.clone(),
        ..settings.clone()
    }
}

/// Whether `relation` exists in the database `pool` reaches.
async fn exists(pool: &sqlx::PgPool, relation: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(relation)
        .fetch_one(pool)
        .await
        .expect("probe the catalog")
}

/// The schemas of this build present in the database `pool` reaches, sorted.
async fn schemas_of_this_build(pool: &sqlx::PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT nspname::text FROM pg_namespace \
         WHERE nspname IN ('ext', 'clinical', 'party', 'audit') ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("read the schemas")
}

/// The party domain alone in a second database is prepared under `apply`,
/// verified under `verify`, and boots under both.
#[tokio::test]
async fn a_party_domain_in_its_own_database_is_prepared_and_verified() {
    let db = testkit::db().await.expect("testkit database");
    let second = testkit::empty_db().await.expect("a second, empty database");
    let (party_login, password) = login(&db, "relparty", "ferroehr_party").await;
    let storage = relocated_party(
        &with_role(second.url(), &party_login, &password),
        second.url(),
    );
    let applying = DbConfig {
        migrations: MigrationMode::Apply,
        ..DbConfig::new(db.url())
    };

    let roles = testkit::roles::lock().await.expect("the roles lock");
    ferroehr::db::apply_schema(&with_party(&applying, &storage))
        .await
        .expect("`apply` prepares the party domain in its own database");
    roles.release().await;
    let relocated = second.pool();
    assert!(exists(&relocated, "party._sqlx_migrations").await);
    assert!(exists(&relocated, "party.version").await);
    assert!(
        !exists(&relocated, "clinical.version").await,
        "and nothing of the clinical domain reaches the party database"
    );
    assert_eq!(
        schemas_of_this_build(&relocated).await,
        ["ext", "party"],
        "the party database holds ext and its own set's schema, not an empty \
         clinical or audit schema"
    );

    let verifying = DbConfig {
        migrations: MigrationMode::Verify,
        ..applying.clone()
    };
    ferroehr::db::verify_schema(&with_party(&verifying, &storage))
        .await
        .expect("`verify` accepts the party domain in its own database");

    // The binary's own boot sequence, in both modes.
    let pools = ferroehr::db::connect_domains(&with_party(&verifying, &storage))
        .await
        .expect("the domain pools connect");
    for settings in [&verifying, &applying] {
        ferroehr::db::prepare(
            &with_party(settings, &storage),
            &pools,
            DeploymentProfile::Sandbox,
        )
        .await
        .expect("the relocated layout boots");
    }
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(&pools.party)
        .await
        .expect("the party pool reads its own domain in the second database");
    assert_eq!(
        applied,
        migration_files("party"),
        "the party set is applied whole"
    );
    pools.close().await;

    let inventory = ferroehr::db::erase_inventory(&with_party(&applying, &storage))
        .await
        .expect("the erasure inventory reaches both databases");
    let party_database = inventory
        .databases
        .iter()
        .find(|database| database.domains == [Domain::Party])
        .expect("the second database is its own entry");
    assert_eq!(
        party_database.schemas,
        ["party_door", "party", "ext"],
        "an erasure drops the party schemas and ext"
    );
}

/// Without a migration credential for its database, the relocated domain is
/// verified on its runtime role, which holds one domain and cannot read the
/// `ext` bookkeeping; the refusal names the credential to set.
#[tokio::test]
async fn a_relocated_domain_without_its_migrator_names_the_remedy() {
    let db = testkit::db().await.expect("testkit database");
    let second = testkit::empty_db().await.expect("a second, empty database");
    let (party_login, password) = login(&db, "relnomig", "ferroehr_party").await;
    let prepared = relocated_party(
        &with_role(second.url(), &party_login, &password),
        second.url(),
    );
    let settings = DbConfig {
        migrations: MigrationMode::Apply,
        ..DbConfig::new(db.url())
    };
    let roles = testkit::roles::lock().await.expect("the roles lock");
    ferroehr::db::apply_schema(&with_party(&settings, &prepared))
        .await
        .expect("prepare the second database");
    roles.release().await;

    let mut runtime_only = prepared;
    runtime_only.migrate_url = None;
    let error = ferroehr::db::verify_schema(&with_party(
        &DbConfig {
            migrations: MigrationMode::Verify,
            ..settings
        },
        &runtime_only,
    ))
    .await
    .expect_err("a party runtime role cannot read the ext bookkeeping");
    let rendered = error.to_string();
    let DbError::SchemaUnreadable { schema, role, .. } = error else {
        panic!("a privilege refusal must not surface as a bare driver error: {rendered}")
    };
    assert_eq!(schema, "ext");
    assert_eq!(role, party_login);
    assert!(
        rendered.contains("[database.<domain>] migrate_url"),
        "the refusal names the relocated domain's migrator: {rendered}"
    );
}

/// A domain's migration credential must reach the database the domain is
/// served from; one that reaches another database is refused before anything
/// is prepared there.
#[tokio::test]
async fn a_migrator_reaching_another_database_is_refused() {
    let db = testkit::db().await.expect("testkit database");
    let second = testkit::empty_db().await.expect("a second, empty database");
    let storage = relocated_party(
        &format!("{}?application_name=party", db.url()),
        second.url(),
    );

    let error = ferroehr::db::apply_schema(&with_party(&DbConfig::new(db.url()), &storage))
        .await
        .expect_err("the two party credentials reach two databases");
    assert!(
        matches!(
            error,
            DbError::DomainMigratorElsewhere {
                domain: Domain::Party
            }
        ),
        "{error}"
    );
    assert!(
        !exists(&second.pool(), "ext._sqlx_migrations").await,
        "and nothing was prepared in the database the migrator reaches"
    );
}

/// Prepares the first database with every domain but party and a second,
/// empty one with party alone, and returns the settings, the layout and the
/// second database.
async fn prepared_relocated_party(
    db: &testkit::TestDb,
    suffix: &str,
) -> (DbConfig, DomainDsn, testkit::TestDb) {
    let second = testkit::empty_db().await.expect("a second, empty database");
    let (party_login, password) = login(db, suffix, "ferroehr_party").await;
    let storage = relocated_party(
        &with_role(second.url(), &party_login, &password),
        second.url(),
    );
    let settings = DbConfig {
        migrations: MigrationMode::Apply,
        ..DbConfig::new(db.url())
    };
    let roles = testkit::roles::lock().await.expect("the roles lock");
    ferroehr::db::apply_schema(&with_party(&settings, &storage))
        .await
        .expect("prepare both databases");
    roles.release().await;
    (settings, storage, second)
}

/// The boot gate passes with each domain in a database of its own and each on
/// a login that is a member of its domain role alone (#8562). The gate reads the
/// clinical database as `ferroehr_clinical`, which may not enter `clinical_door`.
#[tokio::test]
async fn separate_databases_on_their_domain_logins_pass_the_boot_gate() {
    let db = testkit::db().await.expect("testkit database");
    let (settings, storage, _second) = prepared_relocated_party(&db, "relgatep").await;
    let (clinical_login, password) = login(&db, "relgatec", "ferroehr_clinical").await;
    let settings = with_party(
        &DbConfig {
            url: SecretUrl::new(with_role(db.url(), &clinical_login, &password)),
            migrate_url: Some(SecretUrl::new(db.url())),
            migrations: MigrationMode::Verify,
            ..settings
        },
        &storage,
    );
    let pools = ferroehr::db::connect_domains(&settings)
        .await
        .expect("the domain pools connect");
    let gate = ferroehr::db::prepare(&settings, &pools, DeploymentProfile::Sandbox).await;
    pools.close().await;
    gate.expect("the boot gate passes on the two domain logins");
}

/// The grant sweep runs in every database a pool reaches: a cross-domain grant
/// made in the relocated party database refuses the boot, although the first
/// database's grants are intact.
#[tokio::test]
async fn the_grant_sweep_reaches_a_relocated_database() {
    let db = testkit::db().await.expect("testkit database");
    let (settings, storage, second) = prepared_relocated_party(&db, "relsweep").await;
    let pools = ferroehr::db::connect_domains(&with_party(&settings, &storage))
        .await
        .expect("the domain pools connect");
    ferroehr::db::verify_domain_isolation(
        &pools,
        &with_party(&settings, &storage).layout(),
        DeploymentProfile::Sandbox,
    )
    .await
    .expect("both databases hold the boundary as prepared");

    sqlx::query("GRANT SELECT ON party.version TO ferroehr_clinical")
        .execute(&second.pool())
        .await
        .expect("breach the boundary in the second database only");
    let error = ferroehr::db::verify_domain_isolation(
        &pools,
        &with_party(&settings, &storage).layout(),
        DeploymentProfile::Sandbox,
    )
    .await
    .expect_err("the breach in the party database refuses the boot");
    pools.close().await;
    let DbError::DomainIsolationBreached { role, relation, .. } = error else {
        panic!("a cross-domain grant must surface as a breach: {error}")
    };
    assert_eq!(role, "ferroehr_clinical");
    assert!(relation.starts_with("party."), "{relation}");
}

/// An erasure of the relocated layout leaves no schema of this build in the
/// party database, and drops every set the first database is prepared with.
#[tokio::test]
async fn an_erasure_empties_the_relocated_database() {
    let db = testkit::db().await.expect("testkit database");
    let (settings, storage, second) = prepared_relocated_party(&db, "relerase").await;
    // An erase refuses while another session is connected (#7509).
    db.pool().close().await;
    second.pool().close().await;
    ferroehr::db::erase_schema(&with_party(&settings, &storage))
        .await
        .expect("the erasure runs");
    let reread = |url: &str| sqlx::PgPool::connect_lazy(url).expect("a pool for the reads");
    assert_eq!(
        schemas_of_this_build(&reread(second.url())).await,
        Vec::<String>::new()
    );
    assert_eq!(
        schemas_of_this_build(&reread(db.url())).await,
        vec!["party".to_owned()]
    );
}

/// `SQLSTATE` 42501 `insufficient_privilege` (`PostgreSQL` docs § Appendix A
/// "`PostgreSQL` Error Codes", class 42).
const SQLSTATE_INSUFFICIENT_PRIVILEGE: &str = "42501";

/// A runtime role reads its schema's migration bookkeeping and cannot write
/// it.
#[tokio::test]
async fn a_runtime_role_cannot_write_its_migration_bookkeeping() {
    let db = testkit::db().await.expect("testkit database");
    for (suffix, role, schema) in [
        ("bkclin", "ferroehr_clinical", "clinical"),
        ("bkparty", "ferroehr_party", "party"),
    ] {
        let (login, password) = login(&db, suffix, role).await;
        let pool = sqlx::PgPool::connect(&with_role(db.url(), &login, &password))
            .await
            .expect("connect as the runtime login");
        // The schema name is one of the two literals above, never input.
        let read: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {schema}._sqlx_migrations"
        )))
        .fetch_one(&pool)
        .await
        .expect("the runtime role reads its migration level");
        assert!(read > 0);
        for write in [
            format!("DELETE FROM {schema}._sqlx_migrations WHERE false"),
            format!("UPDATE {schema}._sqlx_migrations SET success = success WHERE false"),
        ] {
            let error = sqlx::query(sqlx::AssertSqlSafe(write.clone()))
                .execute(&pool)
                .await
                .expect_err("a runtime role must not write the bookkeeping");
            let sqlx::Error::Database(refusal) = &error else {
                panic!("{write}: {error}")
            };
            assert_eq!(
                refusal.code().as_deref(),
                Some(SQLSTATE_INSUFFICIENT_PRIVILEGE),
                "{role}: {write}"
            );
        }
        pool.close().await;
    }
}

/// The boot gate refuses a runtime role that can write a bookkeeping table,
/// naming the role and the table.
#[tokio::test]
async fn the_boot_gate_refuses_a_writable_bookkeeping_table() {
    let db = testkit::db().await.expect("testkit database");
    let settings = DbConfig::new(db.url());
    let pools = ferroehr::db::domain::DomainPools::from_shared(&db.pool());
    ferroehr::db::verify_domain_isolation(&pools, &settings.layout(), DeploymentProfile::Sandbox)
        .await
        .expect("the migrated database passes");

    sqlx::query("GRANT INSERT ON clinical._sqlx_migrations TO ferroehr_clinical")
        .execute(&db.pool())
        .await
        .expect("reopen the write");
    let error = ferroehr::db::verify_domain_isolation(
        &pools,
        &settings.layout(),
        DeploymentProfile::Sandbox,
    )
    .await
    .expect_err("a writable bookkeeping table refuses the boot");
    pools.close().await;
    let DbError::BookkeepingWritable { role, relation } = error else {
        panic!("must surface as a writable bookkeeping table: {error}")
    };
    assert_eq!(role, "ferroehr_clinical");
    assert_eq!(relation, "clinical._sqlx_migrations");
}
