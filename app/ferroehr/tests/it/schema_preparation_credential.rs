// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Schema preparation under the separated-credential posture: which
//! credential [`ferroehr::db::prepare`] runs each half on, and what an
//! operator is told when it is the wrong one.
//!
//! NOTE: no openEHR spec governs migration mechanics or database roles — our
//! own design/extension (GDPR Art. 4(5) and Art. 32(1)(a); the migrations
//! carry the derivation).

use crate::fixtures::{throwaway_password, with_role};
use ferroehr::config::deployment::DeploymentProfile;
use ferroehr::db::domain::{Domain, DomainDsn};
use ferroehr::db::{DbConfig, DbError, MigrationMode};
use ferrohealth_secret::secret_url::SecretUrl;

/// `SQLSTATE` 42501 `insufficient_privilege` — what `PostgreSQL` reports for a
/// refused read, whether the missing grant is on the relation or on its schema
/// (`PostgreSQL` docs § Appendix A "`PostgreSQL` Error Codes", class 42).
const SQLSTATE_INSUFFICIENT_PRIVILEGE: &str = "42501";

/// A fresh non-superuser login role that is a member of `roles` (a
/// comma-separated `IN ROLE` list), returned as `(role name, DSN)`.
async fn login_role(db: &testkit::TestDb, suffix: &str, roles: &str) -> (String, String) {
    let login = format!("{}_{suffix}", db.name());
    let password = throwaway_password();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE ROLE {login} LOGIN PASSWORD '{password}' IN ROLE {roles}"
    )))
    .execute(&db.pool())
    .await
    .expect("create the login role");
    let dsn = with_role(db.url(), &login, &password);
    (login, dsn)
}

/// A DSN for a credential that can actually prepare the schema.
///
/// The clone's relations are owned by the harness role that built the
/// template, so a login role that is a MEMBER of it holds what
/// `ferroehr_migrator` holds in a deployment where that role owns them —
/// every schema, and no superuser attribute (which is an attribute, never
/// inherited: `PostgreSQL` 19, CREATE ROLE,
/// <https://www.postgresql.org/docs/19/sql-createrole.html>).
async fn migrator_dsn(db: &testkit::TestDb) -> String {
    let owner: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(&db.pool())
        .await
        .expect("read the harness role");
    login_role(db, "prepmig", &owner).await.1
}

/// The real boot sequence on three credentials: one per pseudonymisation
/// domain plus the one that prepares the schema.
#[tokio::test]
async fn the_boot_sequence_prepares_the_schema_on_separated_credentials() {
    let db = testkit::db().await.expect("testkit database");
    let settings = DbConfig {
        url: SecretUrl::new(login_role(&db, "prepclin", "ferroehr_clinical").await.1),
        migrate_url: Some(SecretUrl::new(migrator_dsn(&db).await)),
        migrations: MigrationMode::Verify,
        ..DbConfig::default()
    };
    let storage = DbConfig {
        party: DomainDsn {
            url: Some(SecretUrl::new(
                login_role(&db, "prepdemo", "ferroehr_party").await.1,
            )),
            ..Default::default()
        },
        ..settings.clone()
    };
    assert!(
        storage.is_separated(Domain::Party) && settings.migrator_is_separated(),
        "the fixture must configure three DSNs, else this passes vacuously"
    );
    assert_ne!(
        settings.migrate_dsn(),
        settings.url.expose(),
        "and preparation must not be running as the clinical credential"
    );
    assert_ne!(
        settings.migrate_dsn(),
        storage.dsn(Domain::Party),
        "nor as the party one"
    );

    // The binary's own sequence: every runtime pool, then preparation.
    let pools = ferroehr::db::connect_domains(&storage)
        .await
        .expect("the domain pools connect");
    ferroehr::db::prepare(&storage, &pools, DeploymentProfile::Sandbox)
        .await
        .expect("`verify` prepares the schema on the migration credential");

    // And `apply` reaches the same state: on an already-migrated database it
    // is the bootstrap statements plus five no-op migrator runs, all of which
    // the migration credential may issue and neither runtime one may.
    let applying = DbConfig {
        migrations: MigrationMode::Apply,
        ..storage.clone()
    };
    ferroehr::db::prepare(&applying, &pools, DeploymentProfile::Sandbox)
        .await
        .expect("`apply` prepares the schema on the migration credential");

    // The sequence ends with two usable runtime pools, each on its own domain.
    let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.version")
        .fetch_one(&pools.clinical)
        .await
        .expect("the clinical pool reads its own domain");
    let parties: i64 = sqlx::query_scalar("SELECT count(*) FROM party.version")
        .fetch_one(&pools.party)
        .await
        .expect("the party pool reads its own domain");
    assert_eq!(
        (versions, parties),
        (0, 0),
        "a freshly prepared database carries no content"
    );
}

/// A single-DSN deployment is byte-identical to what it was: `migrate_url`
/// unset falls back to `url`, in both migration modes.
#[tokio::test]
async fn a_single_dsn_deployment_prepares_the_schema_as_before() {
    let db = testkit::db().await.expect("testkit database");
    let settings = DbConfig {
        migrations: MigrationMode::Verify,
        ..DbConfig::new(db.url())
    };
    assert!(
        !settings.migrator_is_separated(),
        "the fallback posture leaves `migrate_url` unset"
    );
    assert_eq!(
        settings.migrate_dsn(),
        settings.url.expose(),
        "and preparation then runs on the clinical DSN"
    );

    let pools = ferroehr::db::connect_domains(&settings)
        .await
        .expect("the pools connect");
    ferroehr::db::prepare(&settings, &pools, DeploymentProfile::Sandbox)
        .await
        .expect("`verify` prepares the schema on the one DSN");

    let applying = DbConfig {
        migrations: MigrationMode::Apply,
        ..settings
    };
    ferroehr::db::prepare(&applying, &pools, DeploymentProfile::Sandbox)
        .await
        .expect("`apply` prepares the schema on the one DSN");
}

/// One login that prepares and serves every domain, as the quickstart has it,
/// passes the boot gate without the superuser attribute (#8562).
#[tokio::test]
async fn one_login_without_the_superuser_attribute_passes_the_boot_gate() {
    let db = testkit::db().await.expect("testkit database");
    let settings = DbConfig {
        migrations: MigrationMode::Verify,
        ..DbConfig::new(migrator_dsn(&db).await)
    };
    let pools = ferroehr::db::connect_domains(&settings)
        .await
        .expect("the pools connect");
    ferroehr::db::prepare(&settings, &pools, DeploymentProfile::Sandbox)
        .await
        .expect("the boot gate passes on the one login");
}

/// A credential that cannot read a migration set is told which schema and
/// which role, not handed a bare 42501 about a table it has never heard of.
#[tokio::test]
async fn a_refused_bookkeeping_table_names_the_schema_and_the_role() {
    let db = testkit::db().await.expect("testkit database");
    let (role, dsn) = login_role(&db, "prepnoext", "ferroehr_clinical").await;
    let settings = DbConfig {
        migrate_url: Some(SecretUrl::new(dsn.clone())),
        migrations: MigrationMode::Verify,
        ..DbConfig::new(dsn)
    };

    let error = ferroehr::db::verify_schema(&settings)
        .await
        .expect_err("a clinical credential cannot read every migration set");

    let rendered = error.to_string();
    assert!(
        rendered.contains("migrate_url"),
        "the refusal must carry the remedy: {rendered}"
    );
    let DbError::SchemaUnreadable {
        schema,
        role: named,
        source,
    } = error
    else {
        panic!("a privilege refusal must not surface as a bare driver error: {rendered}")
    };
    assert_eq!(schema, "ext", "the first set it cannot read");
    assert_eq!(named, role, "the credential the operator has to change");
    assert!(
        rendered.contains("ext") && rendered.contains(&role),
        "and both must reach the operator's terminal: {rendered}"
    );
    let sqlx::Error::Database(refusal) = &source else {
        panic!("the cause must be PostgreSQL's own refusal: {source}")
    };
    assert_eq!(
        refusal.code().as_deref(),
        Some(SQLSTATE_INSUFFICIENT_PRIVILEGE),
        "and it must be the privilege refusal, kept as the cause: {source}"
    );
}

/// The same for a refusal on the SCHEMA rather than on the table — a distinct
/// statement in the check, and the shape a separated deployment hits on every
/// domain it does not own.
#[tokio::test]
async fn a_refused_schema_names_the_schema_and_the_role() {
    let db = testkit::db().await.expect("testkit database");
    let (role, dsn) = login_role(&db, "prepnodem", "ferroehr_clinical").await;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "GRANT SELECT ON ext._sqlx_migrations, clinical._sqlx_migrations TO {role}"
    )))
    .execute(&db.pool())
    .await
    .expect("grant the two sets this credential is allowed to see");
    let settings = DbConfig {
        migrate_url: Some(SecretUrl::new(dsn.clone())),
        migrations: MigrationMode::Verify,
        ..DbConfig::new(dsn)
    };

    let error = ferroehr::db::verify_schema(&settings)
        .await
        .expect_err("a clinical credential cannot enter the party schema");

    let rendered = error.to_string();
    let DbError::SchemaUnreadable {
        schema,
        role: named,
        source,
    } = error
    else {
        panic!("a privilege refusal must not surface as a bare driver error: {rendered}")
    };
    assert_eq!(schema, "party", "the first set it cannot reach");
    assert_eq!(named, role, "the credential the operator has to change");
    let sqlx::Error::Database(refusal) = &source else {
        panic!("the cause must be PostgreSQL's own refusal: {source}")
    };
    assert_eq!(
        refusal.code().as_deref(),
        Some(SQLSTATE_INSUFFICIENT_PRIVILEGE),
        "and it must be the privilege refusal, kept as the cause: {source}"
    );
}

/// The access fences under the production role layout: the fence functions
/// owned by a migrator that is no superuser, as a deployment's
/// `ferroehr_migrator` owns them, and run by the runtime roles. The boot
/// reads the epoch from the control data (`pg_control_system`,
/// `pg_control_checkpoint`), and a party change raises its fence through the
/// clinical door.
#[tokio::test]
async fn the_access_fences_run_under_the_production_roles() {
    let db = testkit::db().await.expect("testkit database");
    let migrator = {
        let owner: String = sqlx::query_scalar("SELECT current_user::text")
            .fetch_one(&db.pool())
            .await
            .expect("read the harness role");
        login_role(&db, "fencemig", &owner).await.0
    };
    for function in [
        "party.access_fence_epoch()",
        "party.access_fence_epoch_moved()",
        "party.access_fence_refresh_epoch(bigint)",
        "party.access_fence_set_mode(text, text, bigint)",
        "party.access_fence_raise(uuid[])",
        "clinical_door.raise_fences(bytea[], bigint[], xid8[], bigint, bigint)",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "ALTER FUNCTION {function} OWNER TO {migrator}"
        )))
        .execute(&db.pool())
        .await
        .unwrap_or_else(|error| panic!("{function} owned by the migrator: {error}"));
    }
    let superuser: bool = sqlx::query_scalar("SELECT rolsuper FROM pg_roles WHERE rolname = $1")
        .bind(&migrator)
        .fetch_one(&db.pool())
        .await
        .expect("the migrator's attributes");
    assert!(!superuser, "the owner is no superuser");
    let storage = DbConfig {
        url: SecretUrl::new(login_role(&db, "fenceclin", "ferroehr_clinical").await.1),
        party: DomainDsn {
            url: Some(SecretUrl::new(
                login_role(&db, "fencedemo", "ferroehr_party").await.1,
            )),
            ..Default::default()
        },
        ..DbConfig::default()
    };
    let pools = ferroehr::db::connect_domains(&storage)
        .await
        .expect("the domain pools connect");
    let svc = ferroehr::service::FerroEhrService::new(&pools);
    svc.prepare_fences()
        .await
        .expect("the boot reads the epoch and the key as the runtime roles");
    let state = svc.grants().load_fence().await.expect("the key");
    assert_ne!(state.epoch, 0, "the epoch comes from the control data");
    let member = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO party.binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(uuid::Uuid::now_v7())
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("a party change as the party role");
    let raised: Option<i64> =
        sqlx::query_scalar("SELECT revision FROM clinical.access_fence WHERE key = $1")
            .bind(state.key.digest(member))
            .fetch_optional(&pools.clinical)
            .await
            .expect("the clinical role reads the fence");
    assert_eq!(
        raised,
        Some(1),
        "the door raised the fence in the party change"
    );
}

/// A server on `verify` starts with its preparation credential on a login that
/// only reads which migrations ran, and that login reaches nothing else
/// (#8391).
#[tokio::test]
async fn a_login_that_only_reads_the_bookkeeping_is_enough_to_verify() {
    let db = testkit::db().await.expect("testkit database");
    let (login, verifier) = login_role(&db, "prepver", "ferroehr_verifier").await;
    let settings = DbConfig {
        url: SecretUrl::new(login_role(&db, "prepvclin", "ferroehr_clinical").await.1),
        migrate_url: Some(SecretUrl::new(verifier.clone())),
        migrations: MigrationMode::Verify,
        party: DomainDsn {
            url: Some(SecretUrl::new(
                login_role(&db, "prepvparty", "ferroehr_party").await.1,
            )),
            ..Default::default()
        },
        ..DbConfig::default()
    };
    let pools = ferroehr::db::connect_domains(&settings)
        .await
        .expect("the domain pools connect");
    ferroehr::db::prepare(&settings, &pools, DeploymentProfile::Sandbox)
        .await
        .expect("a login that reads the bookkeeping verifies the schema");

    let applying = DbConfig {
        migrations: MigrationMode::Apply,
        ..settings.clone()
    };
    ferroehr::db::apply_schema(&applying)
        .await
        .expect_err("the same login changes no schema");

    let mut conn = <sqlx::PgConnection as sqlx::Connection>::connect(&verifier)
        .await
        .expect("the login connects");
    for statement in [
        "SELECT count(*) FROM clinical.ehr",
        "SELECT count(*) FROM party.vo_head",
        "SELECT count(*) FROM audit.audit_event",
        "DELETE FROM clinical._sqlx_migrations",
        "UPDATE ext._sqlx_migrations SET success = true",
        "CREATE TABLE clinical.probe (id int)",
        "ALTER TABLE clinical.ehr DISABLE TRIGGER ALL",
    ] {
        let refused = sqlx::query(statement)
            .execute(&mut conn)
            .await
            .expect_err("the login only reads which migrations ran");
        assert_eq!(
            refused
                .as_database_error()
                .and_then(sqlx::error::DatabaseError::code)
                .as_deref(),
            Some(SQLSTATE_INSUFFICIENT_PRIVILEGE),
            "{login}: {statement}: {refused}"
        );
    }
}

/// The boot check refuses a verifier role that reaches more than the
/// bookkeeping, and names what it reaches.
#[tokio::test]
async fn a_verifier_that_reaches_more_is_refused_at_the_start() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    for (grant, revoke, reached) in [
        (
            "GRANT SELECT ON clinical.ehr TO ferroehr_verifier",
            "REVOKE SELECT ON clinical.ehr FROM ferroehr_verifier",
            "clinical.ehr",
        ),
        (
            "GRANT DELETE ON party._sqlx_migrations TO ferroehr_verifier",
            "REVOKE DELETE ON party._sqlx_migrations FROM ferroehr_verifier",
            "party._sqlx_migrations",
        ),
    ] {
        sqlx::query(grant)
            .execute(&pool)
            .await
            .expect("widen the role");
        let gate = ferroehr::db::verify_domain_isolation(
            &crate::fixtures::shared_pools(&pool),
            &crate::fixtures::shared_layout(),
            DeploymentProfile::Sandbox,
        )
        .await;
        match gate {
            Err(DbError::VerifierReachesMore { relation }) => assert_eq!(relation, reached),
            other => panic!("{grant}: {other:?}"),
        }
        sqlx::query(revoke)
            .execute(&pool)
            .await
            .expect("narrow the role again");
    }
    ferroehr::db::verify_domain_isolation(
        &crate::fixtures::shared_pools(&pool),
        &crate::fixtures::shared_layout(),
        DeploymentProfile::Sandbox,
    )
    .await
    .expect("the role as the preparation leaves it passes");
}
