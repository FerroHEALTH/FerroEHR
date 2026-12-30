// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The collection of the images an erasure leaves behind (#8703): it ends though the
//! request is cut or the server stops, and no version comes to name an image it took.
//! The object store is in memory. No openEHR spec governs where an image is kept: our
//! own design.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ferroehr::db::acquire::acquire;
use ferroehr::db::domain::DomainPools;
use ferroehr::extensions::multimedia::sweep;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::version_update::WriteRequest;
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore};
use sqlx::PgPool;
use uuid::Uuid;

use crate::multimedia_s3::{multimedia, status_with_media, waits};
use crate::whole_repository::WholeRepository as _;

/// A service over `pool` whose images go to the store it is returned with.
fn served(pool: &PgPool) -> (FerroEhrService, BlobStore) {
    let store = BlobStore::in_memory("media");
    let engine = Arc::new(MultimediaEngine::from_parts(store.clone(), 256));
    let svc = FerroEhrService::new(&DomainPools::from_shared(pool)).with_multimedia(engine);
    (svc, store)
}

/// The key of the photo of `size` bytes [`multimedia`] makes.
fn photo(size: usize) -> BlobKey {
    BlobKey::of(&vec![0x42u8; size])
}

/// Puts the photo of `size` bytes in `store`, named by nobody.
async fn put(store: &BlobStore, size: usize) -> BlobKey {
    let key = photo(size);
    let length = u64::try_from(size).expect("a length");
    let bytes = [Ok(bytes::Bytes::from(vec![0x42u8; size]))];
    let written = store.write_if_absent(&key, length, bytes).await;
    written.expect("the photo is written");
    key
}

async fn there(store: &BlobStore, key: &BlobKey) -> bool {
    store.exists(key).await.expect("the store answers")
}

/// An EHR whose status has the photo of `size` bytes.
async fn ehr_with_photo(svc: &FerroEhrService, size: usize) -> EhrId {
    let status = Some(status_with_media(multimedia(size)));
    let made = Box::pin(svc.create_ehr_meta(WriteRequest::new(status))).await;
    made.expect("an EHR with a photo").0
}

/// Writes a note on `uri` in `domain`, `minutes` old.
async fn note(pool: &PgPool, domain: &str, uri: &str, state: &str, minutes: i32) {
    let sql = format!(
        "INSERT INTO {domain}.blob_collected (uri, state, at) \
         VALUES ($1, $2, now() - make_interval(mins => $3))"
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(uri)
        .bind(state)
        .bind(minutes)
        .execute(pool)
        .await
        .expect("a note");
}

/// The notes of `domain`, as URI and state.
async fn notes(pool: &PgPool, domain: &str) -> Vec<(String, String)> {
    let sql = format!("SELECT uri, state FROM {domain}.blob_collected ORDER BY uri");
    sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(pool)
        .await
        .expect("the notes")
}

/// Makes the status of `ehr` name `uri` on `conn`, as a commit does.
async fn name(conn: &mut sqlx::PgConnection, ehr: EhrId, uri: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO clinical.blob_ref (vo_id, sys_version, uri) \
         SELECT vo_id, sys_version, $2 FROM clinical.version \
         WHERE ehr_id = $1 AND kind = 'EHR_STATUS'",
    )
    .bind(ehr)
    .bind(uri)
    .execute(conn)
    .await
    .map(|_| ())
}

/// A deletion whose end nobody recorded may have taken the photo, however long ago it
/// was noted: a commit that names it is refused, and stored when it brings the photo.
#[tokio::test]
async fn a_version_is_refused_while_its_photo_is_noted_however_old_the_note_is() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, store) = served(&pool);
    let other = crate::fixtures::create_ehr(&svc).await;
    let mut conn = acquire(&pool).await.expect("a connection");
    for (size, minutes) in [(1400, 11), (1500, 60 * 25)] {
        let key = photo(size);
        note(&pool, "clinical", &store.uri_for(&key), "noted", minutes).await;
        let refused = name(&mut conn, other, &store.uri_for(&key))
            .await
            .expect_err("nobody knows whether the photo is there");
        let code = refused
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code);
        assert_eq!(code.as_deref(), Some("FE703"), "{minutes} minutes");

        ehr_with_photo(&svc, size).await;
        assert!(there(&store, &key).await, "the photo came with the commit");
    }
    assert_eq!(notes(&pool, "clinical").await, [], "the uploads lift them");
}

/// The images of an archive are put back at the start of a load and again before each
/// record, so one that a sweep or an erasure deletes in between is not lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_load_stores_no_record_without_an_image_that_went_since_it_began() {
    let from = testkit::db().await.expect("testkit database");
    let (source, _) = served(&from.pool());
    for size in [1400, 1500] {
        ehr_with_photo(&source, size).await;
    }
    let dir = std::env::temp_dir().join(format!("ferroehr-images-{}", Uuid::now_v7()));
    let location = dir.to_string_lossy().into_owned();
    let reports = source
        .export_ehrs(location.clone(), ExportSpec::canonical_json(1024))
        .await;
    assert!(reports.expect("the export").is_empty(), "a clean export");

    let to = testkit::db().await.expect("testkit database");
    let (target, store) = served(&to.pool());
    let named = async |pool: &PgPool| -> Vec<String> {
        sqlx::query_scalar("SELECT uri FROM clinical.blob_ref ORDER BY uri")
            .fetch_all(pool)
            .await
            .expect("the images")
    };
    let first = Mutex::new(Vec::new());
    let (pool, runtime) = (to.pool(), tokio::runtime::Handle::current());
    let prepared = FerroEhrService::prepare_load(&location).expect("the archive");
    let loaded = target
        .run_load(prepared, &|progress| {
            if progress.ehrs != 1 {
                return;
            }
            // One record is stored; the image of the other one goes.
            tokio::task::block_in_place(|| {
                runtime.block_on(async {
                    let stored = named(&pool).await;
                    for key in [photo(1400), photo(1500)] {
                        if !stored.contains(&store.uri_for(&key)) {
                            store.delete(&key).await.expect("the image goes");
                        }
                    }
                    *first.lock().expect("the first") = stored;
                });
            });
        })
        .await;
    assert!(loaded.expect("the load").reports.is_empty(), "a clean load");
    std::fs::remove_dir_all(&dir).expect("the archive goes");

    let one = first.lock().expect("the first").len();
    assert_eq!(one, 1, "the image went between the two records");
    let all = named(&to.pool()).await;
    assert_eq!(all.len(), 2, "both records are stored");
    for uri in all {
        let key = store.key_from_uri(&uri).expect("its key");
        assert!(there(&store, &key).await, "{uri} is lost");
    }
}

/// A request that is cut while the images of its erasure are collected, as the server's
/// time limit does: they go all the same.
#[tokio::test]
async fn the_images_of_an_erasure_go_though_its_request_is_cut() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, store) = served(&pool);
    let owner = ehr_with_photo(&svc, 1400).await;

    let mut conn = acquire(&pool).await.expect("a connection");
    let mut held = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    sqlx::query("LOCK TABLE party.blob_collected IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *held)
        .await
        .expect("the hold");
    tokio::select! {
        done = svc.admin_ehr_delete(owner) => panic!("the collection is held: {done:?}"),
        waiting = waits(&pool, "relation") => assert!(waiting, "the collection waits"),
    }
    assert!(there(&store, &photo(1400)).await, "nothing went yet");
    held.rollback().await.expect("released");

    for _ in 0..1_200 {
        if notes(&pool, "party")
            .await
            .iter()
            .any(|(_, state)| state == "gone")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!there(&store, &photo(1400)).await, "the image went");
}

/// What a server left when it stopped, or a database that did not answer, is finished
/// by the next round: a wanted image, and one whose deletion has no recorded end. One
/// that a version of the other domain names stays, and its note goes.
#[tokio::test]
async fn a_later_round_finishes_what_an_erasure_left() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, store) = served(&pool);
    let (wanted, cut) = (put(&store, 1400).await, put(&store, 1500).await);
    let running = put(&store, 1600).await;
    ehr_with_photo(&svc, 1700).await;
    ehr_with_photo(&svc, 1800).await;
    let (named, brought) = (photo(1700), photo(1800));
    note(&pool, "clinical", &store.uri_for(&wanted), "wanted", 0).await;
    note(&pool, "clinical", &store.uri_for(&cut), "noted", 11).await;
    note(&pool, "clinical", &store.uri_for(&running), "noted", 1).await;
    note(&pool, "party", &store.uri_for(&named), "wanted", 0).await;
    note(&pool, "party", &store.uri_for(&brought), "noted", 11).await;

    assert_eq!(svc.finish_collections().await.expect("a round"), 2);
    for (key, stays) in [
        (wanted, false),
        (cut, false),
        (running, true),
        (named, true),
        (brought, true),
    ] {
        assert_eq!(there(&store, &key).await, stays, "{key}");
    }
    let party = notes(&pool, "party").await;
    assert!(party.iter().all(|(_, state)| state == "gone"), "{party:?}");
    assert_eq!(svc.finish_collections().await.expect("a round"), 0);
}

/// A deletion that was never asked for refuses no commit: the party database does not
/// answer, and the image stays wanted.
#[tokio::test]
async fn an_image_nobody_asked_to_delete_refuses_no_commit() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, store) = served(&pool);
    let key = put(&store, 1400).await;
    let closed = PgPool::connect_lazy("postgres://localhost/unused").expect("a lazy pool");
    closed.close().await;

    let asked = sweep::delete_unreferenced(&store, (&pool, &closed), &[key]).await;
    asked.expect_err("the party database does not answer");
    assert!(there(&store, &key).await, "nothing was deleted");
    let wanted = (store.uri_for(&key), "wanted".to_owned());
    assert_eq!(notes(&pool, "clinical").await, [wanted]);

    ehr_with_photo(&svc, 1400).await;
    assert_eq!(svc.finish_collections().await.expect("a round"), 0);
    assert!(there(&store, &key).await, "a version names it now");
    assert_eq!(notes(&pool, "clinical").await, [], "it is wanted no more");
}

/// A commit under way that names the photo when its first owner is erased: the erasure
/// does not wait for it, and the photo stays while a version may name it. It goes in a
/// later round when that commit was rolled back.
#[tokio::test]
async fn a_photo_a_commit_named_first_outlives_the_erasure_of_its_other_owner() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, store) = served(&pool);
    let other = crate::fixtures::create_ehr(&svc).await;
    for (size, committed) in [(1400, true), (1500, false)] {
        let owner = ehr_with_photo(&svc, size).await;
        let key = photo(size);
        let mut conn = acquire(&pool).await.expect("a connection");
        let mut commit = sqlx::Connection::begin(&mut *conn)
            .await
            .expect("a transaction");
        name(&mut commit, other, &store.uri_for(&key))
            .await
            .expect("a version names the photo");
        svc.admin_ehr_delete(owner).await.expect("erased");
        assert!(there(&store, &key).await, "a commit under way names it");
        if committed {
            commit.commit().await.expect("committed");
        } else {
            commit.rollback().await.expect("rolled back");
        }
        svc.finish_collections().await.expect("a round");
        assert_eq!(there(&store, &key).await, committed, "{size}");
    }
}

/// The note on a deleted photo goes after a day in both domains; a younger one stays,
/// and one whose deletion is not finished.
#[tokio::test]
async fn the_note_on_a_deleted_photo_goes_after_a_day() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = served(&pool);
    for domain in ["clinical", "party"] {
        for (uri, state, hours) in [
            ("s3://media/old", "gone", 25),
            ("s3://media/unfinished", "wanted", 25),
            ("s3://media/young", "gone", 23),
        ] {
            note(&pool, domain, uri, state, hours * 60).await;
        }
    }
    assert_eq!(2, svc.expire_collected_blobs().await.expect("the expiry"));
    for domain in ["clinical", "party"] {
        let left: Vec<String> = notes(&pool, domain)
            .await
            .into_iter()
            .map(|n| n.0)
            .collect();
        assert_eq!(left, ["s3://media/unfinished", "s3://media/young"]);
    }
}
