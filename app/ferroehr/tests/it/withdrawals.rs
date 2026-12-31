// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A store and its journal of withdrawals: what is copied, and what a restore
//! looks like to a server that starts. No openEHR spec governs it: our own
//! design (#8361).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferroehr::db::acquire::acquire;
use ferroehr::ids::EhrId;
use ferroehr::policy_register::Register;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::storage::erasure::delete_ehrs;
use ferroehr::storage::error::StorageError;
use ferroehr::withdrawals::journal::Journal;
use ferroehr::withdrawals::store::{CopyError, Standing, Store};
use sqlx::PgPool;
use uuid::Uuid;

use crate::service_ehr_access::{access_contribution, administrator, as_caller, setup};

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

pub(crate) fn journal(place: &Path) -> Arc<Journal> {
    Arc::new(Journal::open(place, "clinical", KEY).expect("the journal opens"))
}

/// Erases an EHR with the statement the server deletes one with.
pub(crate) async fn erase(pool: &PgPool) -> Result<Uuid, StorageError> {
    erase_as(pool, EhrId(Uuid::now_v7())).await
}

async fn erase_as(pool: &PgPool, ehr: EhrId) -> Result<Uuid, StorageError> {
    sqlx::query("INSERT INTO clinical.ehr (id, system_id) VALUES ($1, 'test.system')")
        .bind(ehr)
        .execute(pool)
        .await?;
    deleted(pool, ehr).await?;
    Ok(ehr.0)
}

pub(crate) async fn deleted(pool: &PgPool, ehr: EhrId) -> Result<(), StorageError> {
    let mut conn = acquire(pool).await?;
    let mut tx = sqlx::Connection::begin(&mut *conn).await?;
    let erased = delete_ehrs(&mut tx, &[ehr], None).await?.ehr_ids;
    assert_eq!(erased, [ehr], "it was there");
    Ok(tx.commit().await?)
}

/// Puts the store back to where line `number` with `digest` was its newest, as
/// a restore of a backup of that moment does.
pub(crate) async fn restore(pool: &PgPool, backup: (i64, String)) {
    sqlx::query("DELETE FROM clinical.withdrawal WHERE waits OR number > $1")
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
pub(crate) async fn begun(pool: &PgPool, place: &Path) -> Store {
    let store = Store::new(pool.clone(), journal(place), Arc::default());
    store.begin().await.expect("a start");
    if standing(&store).await == Standing::NotBegun {
        store.begin_anew().await.expect("the journal begins");
    }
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
    assert_eq!((line.state.name(), line.object), ("erased", erased));
    assert_eq!(standing(&store).await, Standing::Even);
}

/// An EHR that a restore brought back is erased again beside a new one: the register
/// holds one row for each, and the returning one's is of the second erasure and waits
/// for the journal again.
#[tokio::test]
async fn an_ehr_erased_again_beside_a_new_one_has_its_row_renewed() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let _store = begun(&pool, &place.0).await;
    let (back, new) = (EhrId(Uuid::now_v7()), EhrId(Uuid::now_v7()));
    erase_as(&pool, back).await.expect("erased once");
    sqlx::query(
        "UPDATE clinical.ehr_deletion SET journaled = true, deleted_at = now() - interval '1 hour'",
    )
    .execute(&pool)
    .await
    .expect("taken up in the journal");
    for ehr in [back, new] {
        sqlx::query("INSERT INTO clinical.ehr (id, system_id) VALUES ($1, 'test.system')")
            .bind(ehr)
            .execute(&pool)
            .await
            .expect("an EHR");
    }
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut erased = delete_ehrs(&mut conn, &[back, new], Some("second"))
        .await
        .expect("both erased")
        .ehr_ids;
    erased.sort_unstable_by_key(|ehr| ehr.0);
    assert_eq!(erased, [back, new]);
    let rows: Vec<(Uuid, Option<String>, bool, bool)> = sqlx::query_as(
        "SELECT ehr_id, request_id, journaled, deleted_at > now() - interval '30 minutes' \
         FROM clinical.ehr_deletion ORDER BY ehr_id",
    )
    .fetch_all(&pool)
    .await
    .expect("the register");
    let renewed = |ehr: EhrId| (ehr.0, Some("second".to_owned()), false, true);
    assert_eq!(rows, [renewed(back), renewed(new)]);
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
    let elsewhere = Store::new(pool.clone(), journal(&other.0), Arc::default());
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
    lose_commit(&pool, before).await;
    assert_eq!(standing(&store).await, Standing::Even);
    assert_eq!(store.copy().await.expect("copied"), 1);
    assert_eq!(head(&pool).await, after, "the same line, and no second one");
}

/// Undoes in the store what a copy after `before` committed, as a crash between the
/// files and the commit leaves it.
async fn lose_commit(pool: &PgPool, before: (i64, String)) {
    sqlx::query("UPDATE clinical.withdrawal SET number = NULL, waits = true WHERE number > $1")
        .bind(before.0)
        .execute(pool)
        .await
        .expect("the number is lost");
    restore_head(pool, before).await;
}

/// The act that comes in between has the lowest id of all, so it stands before the ones
/// whose lines are there.
#[tokio::test]
async fn an_act_after_a_lost_commit_does_not_take_the_place_of_its_lines() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    let before = head(&pool).await;
    for _ in 0..2 {
        erase(&pool).await.expect("erased");
    }
    store.copy().await.expect("copied");
    lose_commit(&pool, before).await;
    let lowest = EhrId(Uuid::from_u128(1));
    erase_as(&pool, lowest).await.expect("erased");
    assert_eq!(store.copy().await.expect("copied"), 3);
    assert_eq!(standing(&store).await, Standing::Even);
    assert!(!store.waits().await.expect("it answers"));
    let lines = journal(&place.0).read(1).expect("the journal reads");
    assert_eq!(lines.len(), 4, "one line for each act");
    let newest = lines.last().and_then(|line| line.sealed.as_ref());
    assert_eq!(newest.map(|sealed| sealed.object), Some(lowest.0));
}

/// The empty line that takes the newest place is an act as any other: when its commit was
/// lost, the next attempt takes its line over.
#[tokio::test]
async fn an_empty_line_whose_commit_was_lost_is_taken_over() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    erase(&pool).await.expect("erased");
    store.copy().await.expect("copied");
    let before = head(&pool).await;
    sqlx::query(
        "UPDATE clinical.withdrawal SET id = gen_random_uuid(), waits = true WHERE object_id = $1",
    )
    .bind(ferroehr::withdrawals::access::EMPTY)
    .execute(&pool)
    .await
    .expect("an empty line waits");
    assert_eq!(store.copy().await.expect("copied"), 1);
    let after = head(&pool).await;
    lose_commit(&pool, before).await;
    store.forget(jiff::Timestamp::MAX).await.expect("forgotten");
    assert_eq!(standing(&store).await, Standing::Even);
    assert_eq!(head(&pool).await, after, "the same line, and no second one");
}

/// Another server writes a line while this one reads them all: what looks like damage is
/// read again once nobody writes. The other server is this case, which holds the lock.
#[tokio::test]
async fn a_line_that_is_being_replaced_is_no_damage() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    erase(&pool).await.expect("erased");
    store.copy().await.expect("copied");
    let sealed = std::fs::read_dir(place.0.join("clinical"))
        .expect("the directory reads")
        .map(|entry| entry.expect("an entry").path())
        .find(|path| {
            let name = path.file_name().and_then(|name| name.to_str());
            name.is_some_and(|name| {
                name.starts_with(&format!("{:020}.", 2)) && name.ends_with(".sealed")
            })
        })
        .expect("line 2 has its content");
    let away = place.0.join("away");

    let mut conn = acquire(&pool).await.expect("a connection");
    let mut writing = sqlx::Connection::begin(&mut *conn).await.expect("begun");
    sqlx::query("SELECT number FROM withdrawal_head FOR UPDATE")
        .execute(&mut *writing)
        .await
        .expect("the lock");
    std::fs::rename(&sealed, &away).expect("its content goes");
    let reader = store.clone();
    let reading = tokio::spawn(async move { reader.verify().await });
    let mut waits = false;
    for _ in 0..600 {
        waits = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock')",
        )
        .fetch_one(&pool)
        .await
        .expect("it answers");
        if waits || reading.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(waits, "it asks for the lock before it calls that damage");
    std::fs::rename(&away, &sealed).expect("the journal is whole");
    writing.commit().await.expect("the lock is free");
    let read = reading.await.expect("it ends");
    assert!(read.expect("no damage").is_some());

    std::fs::remove_file(&sealed).expect("its content is lost");
    let damaged = store.verify().await.expect_err("damage is still found");
    assert!(damaged.to_string().contains("line 2"), "{damaged}");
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
    assert!(matches!(refused, StorageError::JournalRefuses), "{refused}");
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM clinical.ehr_deletion), (SELECT count(*) FROM clinical.ehr)",
    )
    .fetch_one(&pool)
    .await
    .expect("a count");
    assert_eq!(left, (0, 1), "nothing of it was committed");
    // Every other act is refused by the trigger that would note it.
    let refused = sqlx::query(
        "UPDATE clinical.ehr SET research_objected_at = now(), \
         research_objection_ground = 'gdpr-21-6'",
    )
    .execute(&pool)
    .await
    .expect_err("refused");
    let code = refused
        .as_database_error()
        .and_then(|error| error.code().map(|c| c.to_string()));
    assert_eq!(code.as_deref(), Some("FE361"));
    store.set_refusing(false).await.expect("noted");
    erase(&pool)
        .await
        .expect("the journal can be written again");
}

/// The kinds of the lines after the first, oldest first.
fn kinds(journal: &Journal) -> Vec<&'static str> {
    let lines = journal.read(2).expect("the journal reads");
    let sealed = lines.into_iter().filter_map(|line| line.sealed);
    sealed.map(|sealed| sealed.state.name()).collect()
}

/// The first version comes with the EHR and withdraws nothing, and a row that
/// goes with an erased EHR is part of the erasure.
#[tokio::test]
async fn each_change_of_the_access_settings_is_one_line() {
    let (_db, pool, svc) = crate::admin_fixture::repository().await;
    let place = Place::new();
    let store = begun(&pool, &place.0).await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    assert_eq!(store.copy().await.expect("copied"), 0);
    let restricted = crate::admin_existence::restricted();
    crate::outbox_access::commit_settings(&svc, ehr, restricted.clone()).await;
    assert_eq!(store.copy().await.expect("copied"), 1);
    crate::outbox_access::commit_settings(&svc, ehr, restricted).await;
    assert_eq!(store.copy().await.expect("copied"), 1);
    assert_eq!(kinds(&journal(&place.0)), ["ehr"]);

    deleted(&pool, ehr).await.expect("erased");
    assert!(store.waits().await.expect("it answers"));
    assert_eq!(store.copy().await.expect("copied"), 1);
    assert!(!store.waits().await.expect("it answers"));
    assert_eq!(kinds(&journal(&place.0)), ["erased"]);
}

#[tokio::test]
async fn an_erased_party_is_a_line_and_a_new_one_is_none() {
    let (_db, shared, svc) = crate::admin_fixture::repository().await;
    let place = Place::new();
    let pool = ferroehr::db::domain::DomainPools::from_shared(&shared).party;
    let journal = Arc::new(Journal::open(&place.0, "party", KEY).expect("the journal opens"));
    let store = Store::new(pool, Arc::clone(&journal), Arc::default());
    store.begin().await.expect("the journal begins");
    store.copy().await.expect("the first line is copied");
    let person = crate::access_eval_examples::person("Dr Nobody", &[]);
    let (person, _) = crate::policy_fixtures::create(&svc, PartyKind::Person, &person)
        .await
        .expect("the person commits");
    assert!(!store.waits().await.expect("it answers"), "nothing ended");
    svc.physical_party_delete(person).await.expect("erased");
    assert!(store.waits().await.expect("it answers"));
    assert_eq!(store.copy().await.expect("copied"), 1);
    assert_eq!(kinds(&journal), ["erased"]);
}

/// A party's version is noted by what writes it, so each statement that writes
/// a version stands in a file that writes the note.
#[test]
fn every_statement_that_writes_a_version_is_known_to_note_it() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut folders, mut writers) = (vec![source.clone()], Vec::new());
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("the folder reads") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let text = std::fs::read_to_string(&path).expect("the file reads");
                if text.contains("INSERT INTO version ") {
                    assert!(text.contains("withdrawal_note::"), "{}", path.display());
                    writers.push(path.strip_prefix(&source).expect("inside").to_owned());
                }
            }
        }
    }
    writers.sort();
    let known = ["commit/text.rs", "import.rs"].map(|f| Path::new("storage/version_repo").join(f));
    assert_eq!(writers, known, "a new writer notes its party versions too");
}

/// Settings that come inside a CONTRIBUTION and a change of the access policy
/// have a line as any other act.
#[tokio::test]
async fn settings_in_a_contribution_and_a_changed_policy_are_lines() {
    let (db, svc, ehr, _) = setup().await;
    let place = Place::new();
    let store = begun(&db.pool(), &place.0).await;
    let caller = administrator();
    let settings = crate::admin_existence::restricted();
    let change = access_contribution(&svc, ehr, &caller, 1, &settings).await;
    as_caller(&caller, svc.create_ehr_contribution(ehr, change))
        .await
        .expect("the CONTRIBUTION commits");
    svc.put_policy_register(Register::AuditCategories, 0, r#"{"archetypes":{}}"#)
        .await
        .expect("the policy is written");
    store.copy().await.expect("copied");
    let mut kinds = kinds(&journal(&place.0));
    kinds.dedup();
    assert_eq!(kinds, ["access_policy", "ehr"]);
}

/// A test copy that is given the directory of the database it came from writes
/// nothing there, and neither passes for the other.
#[tokio::test]
async fn two_databases_in_one_directory_are_told_apart() {
    let (one, other) = (
        testkit::db().await.expect("testkit database"),
        testkit::db().await.expect("testkit database"),
    );
    let (place, elsewhere) = (Place::new(), Place::new());
    begun(&one.pool(), &place.0).await;
    begun(&other.pool(), &elsewhere.0).await;
    let copy = Store::new(other.pool(), journal(&place.0), Arc::default());
    assert_eq!(standing(&copy).await, Standing::Forked { number: 1 });
    erase(&other.pool()).await.expect("an act on the copy");
    let forked = Standing::Forked { number: 1 };
    assert!(matches!(copy.copy().await, Err(CopyError::Apart(found)) if found == forked));
    assert_eq!(journal(&place.0).read(1).expect("it reads").len(), 1);
}
