// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A store and its journal of withdrawals: what is copied, and what a restore
//! looks like to a server that starts. No openEHR spec governs it: our own
//! design (#8361).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferroehr::withdrawals::journal::Journal;
use ferroehr::withdrawals::store::{CopyError, Standing, Store};
use sqlx::PgPool;
use uuid::Uuid;

pub(crate) const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

/// A directory that goes with the case.
pub(crate) struct Place(pub(crate) PathBuf);

impl Place {
    pub(crate) fn new() -> Self {
        let place = std::env::temp_dir().join(format!("withdrawals-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&place).expect("the place is made");
        Self(place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("the place goes");
    }
}

fn journal(place: &Path) -> Arc<Journal> {
    Arc::new(Journal::open(place, "clinical", KEY).expect("the journal opens"))
}

/// Notes the erasure of an EHR as the statement that deletes one does.
async fn erase(pool: &PgPool) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO clinical.ehr_deletion (ehr_id) VALUES (gen_random_uuid()) RETURNING ehr_id",
    )
    .fetch_one(pool)
    .await
}

/// Puts the store back to where line `number` with `digest` was its newest, as
/// a restore of a backup of that moment does.
pub(crate) async fn restore(pool: &PgPool, backup: (i64, String)) {
    sqlx::query("DELETE FROM clinical.withdrawal WHERE number IS NULL OR number > $1")
        .bind(backup.0)
        .execute(pool)
        .await
        .expect("the later notes are gone");
    restore_head(pool, backup).await;
}

pub(crate) async fn head(pool: &PgPool) -> (i64, String) {
    sqlx::query_as("SELECT number, digest FROM withdrawal_head")
        .fetch_one(pool)
        .await
        .expect("the head reads")
}

/// A store whose journal began in `place`.
async fn begun(pool: &PgPool, place: &Path) -> Store {
    let store = Store::new(pool.clone(), journal(place));
    store.begin().await.expect("the journal begins");
    store.copy().await.expect("the first line is copied");
    store
}

async fn standing(store: &Store) -> Standing {
    store.standing().await.expect("the two compare")
}

#[tokio::test]
async fn an_erasure_is_a_line_that_names_its_record_under_the_seal() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    let erased = erase(&pool).await.expect("erased");
    assert_eq!(
        standing(&store).await,
        Standing::Even,
        "an act that waits is no restore"
    );
    assert_eq!(store.copy().await.expect("copied"), 1);
    let lines = journal(&place.0).read(1).expect("the journal reads");
    let line = lines
        .last()
        .and_then(|line| line.sealed.clone())
        .expect("a line");
    assert_eq!(
        (line.kind.as_str(), line.ehr_id),
        ("ehr_erased", Some(erased))
    );
    assert_eq!(standing(&store).await, Standing::Even);
}

#[tokio::test]
async fn a_restored_store_stands_behind_its_journal_and_copies_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    let backup = head(&pool).await;
    erase(&pool).await.expect("erased");
    store.copy().await.expect("copied");
    restore(&pool, backup).await;
    let restored = Standing::Restored {
        store: 1,
        journal: 2,
    };
    assert_eq!(standing(&store).await, restored);
    erase(&pool).await.expect("an act on the restored store");
    assert!(matches!(store.copy().await, Err(CopyError::Apart(found)) if found == restored));
    assert_eq!(journal(&place.0).read(1).expect("it reads").len(), 2);
}

/// A backup from before the journal was kept knows no line of it.
#[tokio::test]
async fn a_store_from_before_the_journal_stands_behind_it() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    restore(&pool, (0, String::new())).await;
    store.begin().await.expect("a start");
    assert_eq!(
        standing(&store).await,
        Standing::Restored {
            store: 0,
            journal: 1
        }
    );
}

/// The directory of another host, or one that was put back from an older copy.
#[tokio::test]
async fn an_empty_directory_does_not_pass_for_the_journal() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place, other) = (db.pool(), Place::new(), Place::new());
    begun(&pool, &place.0).await;
    let elsewhere = Store::new(pool.clone(), journal(&other.0));
    elsewhere.begin().await.expect("a start");
    let behind = Standing::JournalBehind {
        store: 1,
        journal: 0,
        until: None,
    };
    assert_eq!(standing(&elsewhere).await, behind);
    erase(&pool).await.expect("erased");
    assert!(matches!(elsewhere.copy().await, Err(CopyError::Apart(_))));
    assert!(journal(&other.0).numbers().expect("it reads").is_empty());
}

/// A crash after the file and before the commit leaves the line and not its
/// number.
#[tokio::test]
async fn a_line_whose_commit_was_lost_is_taken_over() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    let before = head(&pool).await;
    erase(&pool).await.expect("erased");
    store.copy().await.expect("copied");
    let after = head(&pool).await;
    sqlx::query("UPDATE clinical.withdrawal SET number = NULL WHERE number > $1")
        .bind(before.0)
        .execute(&pool)
        .await
        .expect("the number is lost");
    restore_head(&pool, before).await;
    assert_eq!(standing(&store).await, Standing::Even);
    assert_eq!(store.copy().await.expect("copied"), 1);
    assert_eq!(head(&pool).await, after, "the same line, and no second one");
}

async fn restore_head(pool: &PgPool, (number, digest): (i64, String)) {
    sqlx::query("UPDATE clinical.withdrawal_head SET number = $1, digest = $2")
        .bind(number)
        .bind(digest)
        .execute(pool)
        .await
        .expect("the head is back");
}

#[tokio::test]
async fn an_act_is_refused_before_it_is_done_while_the_journal_cannot_be_written() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    store.set_refusing(true).await.expect("noted");
    let refused = erase(&pool).await.expect_err("refused");
    let code = refused
        .as_database_error()
        .and_then(|error| error.code().map(|c| c.to_string()));
    assert_eq!(code.as_deref(), Some("FE361"));
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.ehr_deletion")
        .fetch_one(&pool)
        .await
        .expect("a count");
    assert_eq!(left, 0, "nothing of it was committed");
    store.set_refusing(false).await.expect("noted");
    erase(&pool)
        .await
        .expect("the journal can be written again");
}
