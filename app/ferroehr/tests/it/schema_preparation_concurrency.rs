// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Replicas that boot together against one empty database each prepare it:
//! every preparation succeeds and the database carries each migration once.
//!
//! NOTE: no openEHR spec governs migration mechanics: our own design (#6744).

use ferroehr::db::{DbConfig, MigrationMode, apply_schema};

/// Four preparations started at once against one empty database, as four
/// replicas of a fresh deployment run them.
#[tokio::test]
async fn replicas_preparing_one_empty_database_together_all_succeed() {
    let db = testkit::empty_db().await.expect("an empty database");
    let applying = DbConfig {
        migrations: MigrationMode::Apply,
        ..DbConfig::new(db.url())
    };

    let roles = testkit::roles::lock().await.expect("the roles lock");
    // One task polls the four, so their connections interleave on the server
    // as four processes' would.
    let outcomes = tokio::join!(
        apply_schema(&applying),
        apply_schema(&applying),
        apply_schema(&applying),
        apply_schema(&applying),
    );
    roles.release().await;

    for outcome in [outcomes.0, outcomes.1, outcomes.2, outcomes.3] {
        outcome.expect("every replica's preparation succeeds");
    }
    ferroehr::db::verify_schema(&DbConfig {
        migrations: MigrationMode::Verify,
        ..applying
    })
    .await
    .expect("the database carries exactly this build's migrations");
}

/// `database.statement_timeout` bounds no migration: a store whose statements outlast it is
/// prepared to the end.
#[tokio::test]
async fn a_migration_outlives_the_statement_timeout() {
    let db = testkit::empty_db().await.expect("an empty database");
    for statement in [
        "CREATE FUNCTION public.outlast() RETURNS event_trigger LANGUAGE plpgsql AS $$ BEGIN \
           IF current_setting('statement_timeout') = '12345ms' THEN PERFORM pg_sleep(30); END IF; \
         END $$",
        "CREATE EVENT TRIGGER outlast ON ddl_command_end EXECUTE FUNCTION public.outlast()",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("a store whose statements outlast the configured timeout");
    }
    let mut applying = DbConfig::new(db.url());
    applying.migrations = MigrationMode::Apply;
    applying.statement_timeout = ferrohealth_config::units::Duration::from_millis(12_345);

    let roles = testkit::roles::lock().await.expect("the roles lock");
    let outcome = apply_schema(&applying).await;
    roles.release().await;

    outcome.expect("the migrations run to their end");
}
