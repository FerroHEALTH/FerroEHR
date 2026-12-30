// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `PostgreSQL`'s own log holds no value of a refused key: a session sets
//! `log_error_verbosity` to `terse` where its login may, the domains it may
//! not are named, and an archived EHR of a subject in use is refused by no
//! error of the database. No openEHR spec governs a database's log: our own
//! design.

use ferroehr::db::domain::Domain;
use ferroehr::db::{self, DbConfig};
use ferroehr::ids::EhrId;
use ferroehr::storage::dump_repo::{EhrRow, write};
use ferroehr::storage::error::StorageError;
use ferrohealth_secret::secret_url::SecretUrl;
use sqlx::Connection as _;
use uuid::Uuid;

/// The pools of the domains, each on the login of `url`.
async fn pools_of(url: String) -> db::domain::DomainPools {
    db::connect_domains(&DbConfig {
        url: SecretUrl::new(url),
        ..DbConfig::default()
    })
    .await
    .expect("the domain pools connect")
}

#[tokio::test]
async fn a_login_that_may_set_it_keeps_the_values_out_of_the_log() {
    let db = testkit::db().await.expect("testkit database");
    let pools = pools_of(db.url().to_owned()).await;
    let detailed = db::pool::detailed_logs(&pools)
        .await
        .expect("the setting reads");
    assert!(
        detailed.verbose.is_empty(),
        "the session set it: {detailed:?}"
    );
}

#[tokio::test]
async fn a_login_that_may_not_set_it_connects_and_every_domain_is_named() {
    let db = testkit::db().await.expect("testkit database");
    let login = format!("{}_plain", db.name());
    let password = format!("pw{}", Uuid::now_v7().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE ROLE {login} LOGIN PASSWORD '{password}'"
    )))
    .execute(&db.pool())
    .await
    .expect("create the login role");
    let (scheme, rest) = db.url().split_once("://").expect("the scheme");
    let server = rest.split_once('@').map_or(rest, |(_, server)| server);

    let pools = pools_of(format!("{scheme}://{login}:{password}@{server}")).await;
    let detailed = db::pool::detailed_logs(&pools)
        .await
        .expect("the setting reads");
    assert_eq!(
        detailed.verbose,
        Domain::ALL,
        "the server's default is not terse"
    );
}

#[tokio::test]
async fn an_archived_ehr_of_a_subject_in_use_is_refused_by_no_database_error() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let ehr = || EhrRow {
        id: EhrId(Uuid::now_v7()),
        system_id: "refused-test".to_owned(),
        time_created: "2026-01-02T03:04:05Z".to_owned(),
        subject_id: Some("SUBJECT-IN-USE-7".to_owned()),
        subject_namespace: Some("urn:test:refused".to_owned()),
    };

    let mut conn = db::acquire::acquire(&pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    write::insert_ehr(&mut tx, &ehr())
        .await
        .expect("the subject is free");
    let refused = write::insert_ehr(&mut tx, &ehr())
        .await
        .expect_err("one EHR per subject");
    assert!(
        matches!(refused, StorageError::SubjectInUse(..)),
        "{refused:?}"
    );
    let _one: i32 = sqlx::query_scalar("SELECT 1")
        .fetch_one(&mut *tx)
        .await
        .expect("the database refused no statement, so the transaction still answers");
}
