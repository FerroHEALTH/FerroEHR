// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The start after a restore whose replay left erased EHRs to a person (#8711): it serves
//! where each is held under a restriction, says so in its health, and starts for no other
//! act that is owed. No openEHR spec governs a restore: our own design.

use std::num::NonZeroU16;

use assert_fs::TempDir;
use assert_fs::prelude::{FileWriteStr as _, PathChild as _, PathCreateDir as _};
use ferroehr::config::FerroEhrConfig;
use ferroehr::config::recovery::RecoveryConfig;
use ferroehr::db::domain::DomainPools;
use ferroehr::service::FerroEhrService;
use ferroehr::service::version_update::WriteRequest;
use ferroehr_server::withdrawals::{admitted, even, stores};
use ferrohealth_health::registry::HealthIndicator as _;

/// A key for the journal of this test: 32 bytes in base64.
const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

/// A server with its journal of withdrawals in `place`.
#[expect(
    clippy::expect_used,
    reason = "a fixture that cannot be made fails its case"
)]
fn configured(place: &TempDir) -> FerroEhrConfig {
    let key = place.child("key");
    key.write_str(KEY).expect("the key");
    let dir = place.child("journal");
    dir.create_dir_all().expect("the journal's folder");
    let mut config = FerroEhrConfig {
        recovery: Some(RecoveryConfig {
            journal_dir: dir.path().to_path_buf(),
            key_file: key.path().to_path_buf(),
            keep_days: NonZeroU16::MIN,
        }),
        ..FerroEhrConfig::default()
    };
    config.auth = serde_json::from_str(
        r#"{"issuer":{"idp":{"issuer":"https://idp.example.org","audience":["ferroehr"]}}}"#,
    )
    .expect("an [auth] section");
    config
}

/// A document that was erased under an earlier candidate has a line and no row in the
/// register of erased documents. The start of a server registers it (#8829).
#[tokio::test]
async fn a_start_registers_the_erased_documents_of_the_journal() {
    let db = testkit::db().await.expect("testkit database");
    let pools = DomainPools::from_shared(&db.pool());
    let place = TempDir::new().expect("a folder");
    let config = configured(&place);
    drop(admitted(&config, &pools).await.expect("it starts empty"));
    let erased = "WITH d AS (INSERT INTO clinical.document_deletion (vo_id) \
                       VALUES (gen_random_uuid()) RETURNING vo_id) \
                  INSERT INTO clinical.withdrawal_note (object_id) SELECT vo_id FROM d";
    sqlx::query(erased)
        .execute(&db.pool())
        .await
        .expect("erased");
    let registered = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM clinical.document_deletion")
            .fetch_one(&db.pool())
            .await
            .expect("the register reads")
    };
    drop(admitted(&config, &pools).await.expect("it writes the line"));
    sqlx::query("DELETE FROM clinical.document_deletion")
        .execute(&db.pool())
        .await
        .expect("as the upgrade leaves it");
    assert_eq!(registered().await, 0);

    drop(admitted(&config, &pools).await.expect("it starts"));
    assert_eq!(registered().await, 1);
}

#[tokio::test]
async fn a_server_starts_beside_a_held_record_and_for_no_other_act() {
    let db = testkit::db().await.expect("testkit database");
    let pools = DomainPools::from_shared(&db.pool());
    let place = TempDir::new().expect("a folder");
    let config = configured(&place);
    let first = admitted(&config, &pools).await.expect("it starts empty");
    drop(first);

    let svc = FerroEhrService::new(&pools);
    let (held, _) = svc
        .create_ehr_meta(WriteRequest::new(None))
        .await
        .expect("an EHR");
    let (other, _) = svc
        .create_ehr_meta(WriteRequest::new(None))
        .await
        .expect("an EHR");
    svc.restrict_processing(held, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    for store in stores(&config, &pools)
        .await
        .expect("the stores")
        .iter()
        .flatten()
    {
        store.copy().await.expect("copied");
    }
    let owes = "UPDATE clinical.withdrawal SET owed = true, held = $2 WHERE object_id = $1";
    let owe = async |held_back: bool| {
        let noted = sqlx::query(owes)
            .bind(held.0)
            .bind(held_back)
            .execute(&db.pool())
            .await
            .expect("as a replay leaves it");
        assert_eq!(noted.rows_affected(), 1);
    };

    owe(false).await;
    let refused = admitted(&config, &pools).await;
    let refused = refused.map(drop).expect_err("an act that is not in force");
    assert!(refused.to_string().contains("not in force"), "{refused}");

    owe(true).await;
    let watched = admitted(&config, &pools).await.expect("it starts");
    let mut watched = watched.expect("it watches its journal");
    for time in ["at the start", "after a look"] {
        let said = format!("{:?}", watched.health().check().await);
        assert!(said.contains("1 erased records are held"), "{time}: {said}");
        assert_eq!(watched.look().await, None, "{time}: it goes on");
    }
    svc.ehr_read(other)
        .await
        .expect("another patient is served");
    svc.ehr_read(held).await.expect_err("the held one is not");
    let refused = even(&config, &pools).await;
    let refused = refused.map(drop).expect_err("a command that exports waits");
    assert!(refused.to_string().contains("holds 1 erased"), "{refused}");
}
