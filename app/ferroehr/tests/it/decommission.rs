// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The decommissioning erase against a real database: every domain written,
//! then erased behind its confirmation, until no schema of this build and no
//! row remains.
//!
//! NOTE: no openEHR spec governs this — our own design, for
//! `docs/law/eu/cra/text.html` Annex I Part I(2)(m).

use ferroehr::db::domain::DomainPools;
use ferroehr::db::{DbConfig, DbError};
use ferroehr::decommission::{Decommission, DecommissionError, Erasure};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferrohealth_secret::secret_url::SecretUrl;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

use crate::fixtures::{composition, uv};
use crate::pseudonymisation_boundary::a_person;
use crate::typed_body::typed;

/// The schemas the migrations create, as `erase_schema` drops them: each
/// domain's, the party set's `party_door` and the clinical set's
/// `clinical_door` (#6320), and `ext`.
const SCHEMAS: [&str; 6] = [
    "audit",
    "party_door",
    "party",
    "clinical_door",
    "clinical",
    "ext",
];

/// A decommissioning over the testkit clone, every domain on its one DSN.
fn decommission(db: &testkit::TestDb) -> Decommission {
    Decommission::new(DbConfig {
        url: SecretUrl::new(db.url().to_owned()),
        ..DbConfig::default()
    })
}

/// Closes `pool`, since an erase refuses while another session is connected,
/// and opens a fresh one for the reads after the erase.
async fn after_disconnecting(db: &testkit::TestDb, pool: PgPool) -> PgPool {
    pool.close().await;
    PgPool::connect_lazy(db.url()).expect("a pool for the reads after the erase")
}

/// Writes one record into every domain: an EHR with a composition, a party
/// and an audit record.
async fn seed_every_domain(pool: &PgPool) {
    let service = FerroEhrService::new(&DomainPools::from_shared(pool));
    let ehr = crate::fixtures::create_ehr(&service).await;
    service
        .create_composition(ehr, uv(&composition("Encounter"), "249", None))
        .await
        .expect("commit a composition");
    service
        .party_create(PartyKind::Person, WriteRequest::new(typed(&a_person())))
        .await
        .expect("create a party");
    sqlx::query(
        "INSERT INTO audit.audit_event \
         (id, recorded_at, stored_at, action, outcome, event_code, resource_class, \
          render_policy, search_tokens, content_digest) \
         VALUES (uuidv7(), now(), now(), 'R', 0, '110110', 'composition', \
                 audit.register_render_policy('{}'::jsonb), '{}', sha256('unset'))",
    )
    .execute(pool)
    .await
    .expect("write an audit record");
    crate::fixtures::redigest(pool).await;
}

/// The rows each domain holds, summed over one relation per domain.
async fn rows_per_domain(pool: &PgPool) -> [i64; 4] {
    let mut counts = [0; 4];
    for (slot, sql) in counts.iter_mut().zip([
        "SELECT count(*) FROM clinical.ehr",
        "SELECT count(*) FROM clinical.version",
        "SELECT count(*) FROM party.version",
        "SELECT count(*) FROM audit.audit_event",
    ]) {
        *slot = sqlx::query_scalar(sql)
            .fetch_one(pool)
            .await
            .expect("count a domain's rows");
    }
    counts
}

/// How many of this build's schemas, and relations in them, the database holds.
async fn remaining(pool: &PgPool) -> (i64, i64) {
    let names: Vec<String> = SCHEMAS.iter().map(|s| (*s).to_owned()).collect();
    let schemas: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_namespace WHERE nspname = ANY($1)")
            .bind(&names)
            .fetch_one(pool)
            .await
            .expect("count the schemas");
    let relations: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = ANY($1)",
    )
    .bind(&names)
    .fetch_one(pool)
    .await
    .expect("count the relations");
    (schemas, relations)
}

/// A wrong confirmation changes nothing; the instance id erases every domain,
/// the instance id with them, and a second run is a no-op.
#[tokio::test]
async fn erase_removes_every_domain_behind_the_instance_id() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    Box::pin(seed_every_domain(&pool)).await;
    let instance = ferroehr::usage_report::store::ensure_instance(&pool)
        .await
        .expect("store an instance id")
        .id;
    let before = rows_per_domain(&pool).await;
    assert!(
        before.iter().all(|rows| *rows > 0),
        "every domain must hold a row, else the erase is proven on nothing: {before:?}"
    );

    let decommission = decommission(&db);
    let inventory = decommission.inventory().await.expect("the dry run reads");
    assert_eq!(inventory.confirmation(), Some(instance.to_string()));
    assert_eq!(inventory.databases.instance_id, Some(instance));
    assert_eq!(
        inventory
            .databases
            .databases
            .iter()
            .flat_map(|d| d.schemas.iter().copied())
            .collect::<Vec<_>>(),
        SCHEMAS.to_vec()
    );
    assert_eq!(
        rows_per_domain(&pool).await,
        before,
        "the dry run writes nothing"
    );

    for wrong in [
        db.name().to_owned(),
        Uuid::now_v7().to_string(),
        String::new(),
    ] {
        let refused = decommission.erase(&wrong).await;
        assert!(
            matches!(refused, Err(DecommissionError::NotConfirmed)),
            "`{wrong}` must not confirm: {refused:?}"
        );
    }
    assert_eq!(
        rows_per_domain(&pool).await,
        before,
        "a refused erase changes nothing"
    );

    let pool = after_disconnecting(&db, pool).await;
    let erased = decommission
        .erase(&instance.to_string())
        .await
        .expect("the instance id confirms");
    let Erasure::Erased { databases, .. } = erased else {
        panic!("the erase must report what it dropped: {erased:?}");
    };
    assert_eq!(databases.len(), 1);
    assert_eq!(
        databases.first().map(|d| d.schemas.clone()),
        Some(SCHEMAS.to_vec())
    );
    assert_eq!(
        remaining(&pool).await,
        (0, 0),
        "no schema of this build, and so no row, remains"
    );
    let gist: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_extension WHERE extname = 'btree_gist'")
            .fetch_one(&pool)
            .await
            .expect("read the extensions");
    assert_eq!(gist, 0, "the extension installed in ext goes with it");

    let again = decommission
        .erase(&instance.to_string())
        .await
        .expect("a second run succeeds");
    assert_eq!(again, Erasure::NothingToErase);

    // The restarted server prepares the erased database from nothing (#6320).
    ferroehr::db::apply_schema(&DbConfig {
        url: SecretUrl::new(db.url().to_owned()),
        ..DbConfig::default()
    })
    .await
    .expect("the erased database is prepared again");
}

/// A database that stores no instance id is confirmed by its own name.
#[tokio::test]
async fn without_an_instance_id_the_database_name_confirms() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let decommission = decommission(&db);
    let inventory = decommission.inventory().await.expect("the dry run reads");
    assert_eq!(inventory.databases.instance_id, None);
    assert_eq!(inventory.confirmation(), Some(db.name().to_owned()));

    let pool = after_disconnecting(&db, pool).await;
    let erased = decommission
        .erase(db.name())
        .await
        .expect("the database name confirms");
    assert!(matches!(erased, Erasure::Erased { .. }), "{erased:?}");
    assert_eq!(remaining(&pool).await, (0, 0));
}

/// An erase beside a session that is still connected, here mid-transaction
/// over the audit schema as a running server's chainer is, refuses before it
/// drops anything instead of deadlocking with it (#7509), and runs once the
/// session is gone.
#[tokio::test]
async fn an_erase_beside_a_connected_session_refuses_and_erases_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    Box::pin(seed_every_domain(&pool)).await;
    let before = rows_per_domain(&pool).await;
    let pool = after_disconnecting(&db, pool).await;

    let mut server = PgConnection::connect(db.url())
        .await
        .expect("a session standing in for a running server");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut server)
        .await
        .expect("read the session's pid");
    let mut transaction = server.begin().await.expect("open a transaction");
    sqlx::query("SELECT count(*) FROM audit.audit_event")
        .execute(&mut *transaction)
        .await
        .expect("lock the audit store's table as a reader");

    let refused = decommission(&db).erase(db.name()).await;
    let Err(DecommissionError::Db(DbError::SessionsConnected { database, sessions })) = refused
    else {
        panic!("an erase beside a connected session must refuse: {refused:?}");
    };
    assert_eq!(database, db.name());
    assert!(
        sessions.0.iter().any(|session| session.pid == pid),
        "the refusal names the connected session: {sessions}"
    );
    transaction.rollback().await.expect("end the transaction");
    server.close().await.expect("disconnect the session");
    assert_eq!(
        rows_per_domain(&pool).await,
        before,
        "a refused erase changes nothing"
    );

    let pool = after_disconnecting(&db, pool).await;
    let erased = decommission(&db)
        .erase(db.name())
        .await
        .expect("with every other session gone the erase runs");
    assert!(matches!(erased, Erasure::Erased { .. }), "{erased:?}");
    assert_eq!(remaining(&pool).await, (0, 0));
}

/// The schema drop holds the same fence on its own, for a caller that runs it
/// without the decommissioning around it.
#[tokio::test]
async fn the_schema_drop_refuses_beside_a_connected_session() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&pool)
        .await
        .expect("a pooled session stays connected");

    let refused = ferroehr::db::erase_schema(&DbConfig {
        url: SecretUrl::new(db.url().to_owned()),
        ..DbConfig::default()
    })
    .await;
    let Err(DbError::SessionsConnected { sessions, .. }) = refused else {
        panic!("the drop must refuse beside a connected session: {refused:?}");
    };
    assert!(
        sessions.0.iter().any(|session| session.pid == pid),
        "{sessions}"
    );
    assert_eq!(
        remaining(&pool).await.0,
        i64::try_from(SCHEMAS.len()).expect("a handful of schemas"),
        "every schema stays"
    );
}

/// The blobs are deleted with the schemas; an unreachable store refuses before
/// the database is touched.
#[cfg(feature = "multimedia")]
mod blobs {
    use std::time::Duration;

    use bytes::Bytes;
    use ferroehr::decommission::{DecommissionError, Erasure};
    use ferroehr_ext::multimedia::blob::backend::{BackendSettings, S3Settings};
    use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore, BlobStoreParams, Limits};

    use super::{decommission, remaining, rows_per_domain, seed_every_domain};

    #[tokio::test]
    async fn erase_deletes_every_blob_before_the_schemas() {
        let db = testkit::db().await.expect("testkit database");
        let pool = db.pool();
        Box::pin(seed_every_domain(&pool)).await;
        let store = BlobStore::in_memory("media");
        for blob in [b"blob a".as_slice(), b"blob b", b"blob c"] {
            store
                .write_if_absent(
                    &BlobKey::of(blob),
                    u64::try_from(blob.len()).expect("a small blob"),
                    [Ok(Bytes::copy_from_slice(blob))],
                )
                .await
                .expect("store a blob");
        }

        let decommission = decommission(&db).with_blob_store(store.clone());
        let inventory = decommission.inventory().await.expect("the dry run reads");
        assert_eq!(inventory.blobs.as_ref().map(|b| b.objects), Some(3));

        let pool = super::after_disconnecting(&db, pool).await;
        let erased = decommission
            .erase(db.name())
            .await
            .expect("the database name confirms");
        let Erasure::Erased { blobs_deleted, .. } = erased else {
            panic!("the erase must report what it removed: {erased:?}");
        };
        assert_eq!(blobs_deleted, Some(3));
        assert!(
            store.content_keys().await.expect("list").is_empty(),
            "no blob remains"
        );
        assert_eq!(remaining(&pool).await, (0, 0));
    }

    #[tokio::test]
    async fn an_unreachable_store_refuses_before_the_database_is_touched() {
        let db = testkit::db().await.expect("testkit database");
        let pool = db.pool();
        Box::pin(seed_every_domain(&pool)).await;
        let before = rows_per_domain(&pool).await;
        let store = unreachable();

        let refused = decommission(&db)
            .with_blob_store(store)
            .erase(db.name())
            .await;
        assert!(
            matches!(refused, Err(DecommissionError::Blobs(_))),
            "{refused:?}"
        );
        assert_eq!(
            rows_per_domain(&pool).await,
            before,
            "the database is whole"
        );
    }

    /// An S3 store behind a closed port, every call of which fails once its
    /// retries run out.
    fn unreachable() -> BlobStore {
        BlobStore::from_params(BlobStoreParams {
            backend: BackendSettings::S3(S3Settings {
                endpoint: Some(url::Url::parse("http://127.0.0.1:9").expect("url")),
                bucket: "media".to_owned(),
                region: "us-east-1".to_owned(),
                access_key_id: None,
                secret_access_key: None,
                allow_http: true,
            }),
            limits: Limits {
                request_timeout: Duration::from_secs(2),
                ..Limits::default()
            },
        })
        .expect("a store over a closed port still builds")
    }
}
