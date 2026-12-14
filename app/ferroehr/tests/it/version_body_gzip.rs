// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A clinical `version.body` is one gzip member (#7558): a commit stores the
//! canonical bytes compressed, a read inflates them to the same bytes, and the
//! migration that rewrote the stored bodies built members every inflater
//! reads.

use sqlx::Connection as _;
use uuid::Uuid;

use crate::fixtures::{composition, uv};

/// The migration that made `version.body` a gzip member.
const MIGRATION: &str = include_str!("../../migrations/clinical/0017_version_body_gzip.sql");

/// The two `pg_temp` functions of [`MIGRATION`], each from its `CREATE` to
/// the `;` that ends its line, so a comment's semicolon is never a cut.
fn conversion_functions() -> Vec<String> {
    MIGRATION
        .split("CREATE FUNCTION pg_temp.")
        .skip(1)
        .filter_map(|rest| rest.split_once(";\n"))
        .map(|(statement, _)| format!("CREATE FUNCTION pg_temp.{statement};"))
        .collect()
}

#[tokio::test]
async fn the_migration_builds_gzip_members_every_inflater_reads() {
    let db = testkit::db().await.expect("testkit database");
    let mut conn = sqlx::PgConnection::connect(db.url())
        .await
        .expect("a session of its own");
    let functions = conversion_functions();
    assert_eq!(
        2,
        functions.len(),
        "the migration defines le32 and gzip_stored"
    );
    for function in &functions {
        sqlx::raw_sql(sqlx::AssertSqlSafe(function.clone()))
            .execute(&mut conn)
            .await
            .expect("the conversion function is created");
    }
    let text: String = (0..70_000)
        .map(|i| char::from(b'a' + u8::try_from(i % 26).expect("a letter")))
        .collect();
    for length in [0, 1, 65_534, 65_535, 65_536, 70_000] {
        let plain = &text[..length];
        let member: Vec<u8> =
            sqlx::query_scalar("SELECT pg_temp.gzip_stored(convert_to($1, 'UTF8'))")
                .bind(plain)
                .fetch_one(&mut conn)
                .await
                .expect("a member is built");
        let inflated = ferroehr::storage::gzip::inflate(&member).expect("it inflates");
        assert_eq!(
            plain.as_bytes(),
            inflated.as_slice(),
            "{length} bytes round trip"
        );
    }
}

#[tokio::test]
async fn a_commit_stores_the_body_as_a_gzip_member_a_read_serves_whole() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let ovid = svc
        .create_composition(ehr, uv(&composition("compressed"), "249", None))
        .await
        .expect("create_composition")
        .version_uid();
    let vo: Uuid = ovid
        .split("::")
        .next()
        .expect("a version uid")
        .parse()
        .expect("a uuid");
    let member: Vec<u8> = sqlx::query_scalar(
        "SELECT body FROM clinical.version WHERE vo_id = $1 AND sys_version = 1",
    )
    .bind(vo)
    .fetch_one(&db.pool())
    .await
    .expect("the version row reads");
    assert_eq!(
        &member[..3],
        &[0x1f, 0x8b, 0x08],
        "a gzip member (RFC 1952)"
    );
    let stored = ferroehr::storage::gzip::inflate(&member).expect("it inflates");
    let read = svc
        .read_composition_raw(ehr, ferroehr::ids::VoId(vo), None)
        .await
        .expect("the composition reads");
    match read.body {
        ferroehr::service::response::ReadBody::RawJson(served) => {
            assert_eq!(
                stored.as_slice(),
                served.bytes().expect("the member inflates").as_ref(),
                "the read serves the inflated bytes"
            );
            assert_eq!(
                Some(member.as_slice()),
                served.gzip().map(AsRef::as_ref),
                "and keeps the member"
            );
        }
        ferroehr::service::response::ReadBody::Value(_) => {
            panic!("a JSON read serves the stored text")
        }
    }
}
