// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A journal of withdrawals on a volume that stops answering, and what its files tell
//! by their size. No openEHR spec governs it: our own design (#8361).

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use ferroehr::db::domain::DomainPools;
use ferroehr::storage::error::StorageError;
use ferroehr::telemetry::metrics::{WITHDRAWAL_JOURNAL_UNWRITABLE, WITHDRAWAL_JOURNAL_WAITING};
use ferroehr::withdrawals::access::{
    Bound, EhrAccess, Hold, PartyAccess, PartyContent, PersonAccess, Restriction, Sealed, State,
};
use ferroehr::withdrawals::disk::Disk;
use ferroehr::withdrawals::journal::Act;
use ferroehr::withdrawals::store::{Standing, Store};
use ferroehr::withdrawals::watched::Watched;
use ferrohealth_health::registry::HealthIndicator as _;
use uuid::Uuid;

use crate::access_path_metrics::{recorder, sample};
use crate::journal_replay;
use crate::withdrawals::{Place, begun, erase, head, journal};

/// The file of a line in place of which a pipe stands: opening it does not return, as on
/// a volume that is gone, until [`Hung::answer`].
struct Hung {
    line: PathBuf,
    aside: PathBuf,
    pipe: PathBuf,
}

impl Hung {
    fn new(place: &Place, number: i64) -> Self {
        let line = place.0.join("clinical").join(format!("{number:020}.json"));
        let (aside, pipe) = (place.0.join("aside"), place.0.join("pipe"));
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "the pipe is made");
        std::fs::rename(&line, &aside).expect("the line goes aside");
        std::fs::hard_link(&pipe, &line).expect("the pipe takes its place");
        Self { line, aside, pipe }
    }

    /// The volume answers: every later call finds the line, and the one that waits reads it.
    fn answer(self) {
        let text = std::fs::read(&self.aside).expect("the line reads");
        std::fs::rename(&self.aside, &self.line).expect("the line is back");
        let mut pipe = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.pipe)
            .expect("the one that waits is there");
        pipe.write_all(&text).expect("it reads the line");
    }
}

#[tokio::test]
async fn a_journal_that_does_not_answer_is_given_up_and_goes_on_by_itself() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    erase(&pool).await.expect("erased");
    let hung = Hung::new(&place, head(&pool).await.0);
    let silent = store.copy().await.expect_err("nobody answers");
    assert!(silent.to_string().contains("does not answer"), "{silent}");

    // The head is free, so the store is told and refuses.
    store.set_refusing(true).await.expect("noted");
    let waits = store.behind().await.expect("it answers");
    assert_eq!(waits.acts, 1);
    assert!(
        waits
            .since
            .is_some_and(|since| since <= jiff::Timestamp::now())
    );
    let refused = erase(&pool).await.expect_err("refused");
    assert!(matches!(refused, StorageError::JournalRefuses), "{refused}");

    hung.answer();
    while let Err(still) = store.copy().await {
        assert!(still.to_string().contains("does not answer"), "{still}");
    }
    assert_eq!(head(&pool).await.0, 2, "the act that waited has its line");
    let waits = store.behind().await.expect("it answers");
    assert_eq!((waits.acts, waits.since), (0, None));
    let lines = journal(&place.0).read(1).expect("the journal reads");
    let newest = lines.last().and_then(|line| line.sealed.as_ref());
    assert_eq!(newest.map(|sealed| sealed.state.name()), Some("erased"));
    erase(&pool).await.expect("an act is taken again");
}

/// The rule of the shipped alerts and the health of the running server follow the journal
/// there and back, and the journal of the other store beside it stays as it is.
#[tokio::test]
async fn the_watch_tells_an_operator_while_a_journal_does_not_answer() {
    let telemetry = recorder();
    let gauge = |name: &str, store: &str| {
        let rendered = telemetry.render_prometheus().expect("the metrics render");
        sample(&rendered, &format!("{name}{{store=\"{store}\""))
    };
    let alerts = include_str!("../../../../docker/observability/alerts.yml");
    let rule = format!("expr: max({WITHDRAWAL_JOURNAL_UNWRITABLE}) > 0");
    assert!(alerts.contains(&rule), "the alert reads the gauge");

    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let clinical = begun(&pool, &place.0).await;
    let party = DomainPools::from_shared(&pool).party;
    let party = journal_replay::begun(&party, &place, "party").await;
    let mut watched = Watched::new([clinical, party], 30, 0);
    let health = watched.health();
    assert_eq!(watched.look().await, None);
    assert_eq!(
        health.check().await.state(),
        ferrohealth_health::document::State::Up
    );
    assert_eq!(gauge(WITHDRAWAL_JOURNAL_UNWRITABLE, "clinical"), 0);

    erase(&pool).await.expect("erased");
    let hung = Hung::new(&place, head(&pool).await.0);
    assert_eq!(watched.look().await, None, "the server goes on");
    let told = health.check().await;
    assert_eq!(told.state(), ferrohealth_health::document::State::Degraded);
    let detail = told.detail().unwrap_or_default();
    assert!(detail.contains("1 acts wait"), "{detail}");
    assert_eq!(gauge(WITHDRAWAL_JOURNAL_UNWRITABLE, "clinical"), 1);
    assert_eq!(gauge(WITHDRAWAL_JOURNAL_WAITING, "clinical"), 1);
    assert_eq!(gauge(WITHDRAWAL_JOURNAL_UNWRITABLE, "party"), 0);
    let refused = erase(&pool).await.expect_err("refused");
    assert!(matches!(refused, StorageError::JournalRefuses), "{refused}");

    hung.answer();
    while health.check().await.state() != ferrohealth_health::document::State::Up {
        assert_eq!(watched.look().await, None);
    }
    assert_eq!(gauge(WITHDRAWAL_JOURNAL_UNWRITABLE, "clinical"), 0);
    assert_eq!(gauge(WITHDRAWAL_JOURNAL_WAITING, "clinical"), 0);
    erase(&pool).await.expect("an act is taken again");
}

/// Whether a database was restored is read from its journal, so a server that cannot
/// read it does not start, and says why. It starts once the volume answers.
#[tokio::test]
async fn a_start_beside_a_journal_that_does_not_answer_is_refused() {
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    begun(&pool, &place.0).await;
    let hung = Hung::new(&place, head(&pool).await.0);
    let starts = || Store::new(pool.clone(), journal(&place.0), Arc::default());
    let store = starts();
    store.begin().await.expect("the store answers");
    let silent = store.standing().await.expect_err("nobody can tell");
    assert!(silent.to_string().contains("does not answer"), "{silent}");
    hung.answer();
    let standing = starts().standing().await.expect("the two compare");
    assert_eq!(standing, Standing::Even);
}

/// Opening a directory that hangs is given up as every other call on it.
#[tokio::test]
async fn a_directory_that_does_not_open_is_given_up() {
    let (opens, waits) = std::sync::mpsc::channel::<()>();
    let disk = Disk::default();
    let opened = disk.run(move || {
        waits.recv().expect("the case lets it go");
        Ok(())
    });
    let silent = opened.await.expect_err("nobody answers");
    assert!(silent.to_string().contains("does not answer"), "{silent}");
    opens.send(()).expect("the one that waits is there");
    while let Err(still) = disk.run(|| Ok(())).await {
        assert!(still.to_string().contains("does not answer"), "{still}");
    }
}

/// A copy that is slow and not given up refuses nothing, and what waits for it meanwhile
/// is told as it is, from the moment of the act.
#[tokio::test]
async fn what_waits_is_counted_also_while_nothing_is_refused() {
    let telemetry = recorder();
    let waiting = || {
        let rendered = telemetry.render_prometheus().expect("the metrics render");
        let series = format!("{WITHDRAWAL_JOURNAL_WAITING}{{store=\"clinical\"");
        sample(&rendered, &series)
    };
    let db = testkit::db().await.expect("testkit database");
    let (pool, place) = (db.pool(), Place::new());
    let store = begun(&pool, &place.0).await;
    erase(&pool).await.expect("erased");
    let at: jiff_sqlx::Timestamp = sqlx::query_scalar("SELECT deleted_at FROM ehr_deletion")
        .fetch_one(&pool)
        .await
        .expect("the register reads");
    let waits = store.behind().await.expect("it answers");
    assert_eq!((waits.acts, waits.since), (1, Some(at.to_jiff())));
    assert_eq!(waiting(), 1);
    store.copy().await.expect("copied");
    let waits = store.behind().await.expect("it answers");
    assert_eq!((waits.acts, waits.since), (0, None));
    assert_eq!(waiting(), 0);
}

/// A network volume can say that a name is there and not show it, when the link was its
/// own and the answer came late. The line may be ours, so its content stays.
#[cfg(unix)]
#[test]
fn a_line_that_is_said_to_be_there_and_is_not_seen_keeps_its_content() {
    let place = Place::new();
    let journal = journal(&place.0);
    let act = Act {
        id: Uuid::now_v7(),
        at: jiff::Timestamp::now(),
        sealed: Sealed {
            object: Uuid::now_v7(),
            state: State::Erased,
        },
        replaces: None,
    };
    // A link to nothing: making the name fails, and reading it finds none.
    let (unseen, line) = (place.0.join("unseen"), format!("{:020}.json", 1));
    let line = place.0.join("clinical").join(line);
    std::os::unix::fs::symlink(&unseen, line).expect("the name is there");
    journal.append(1, "", &act).expect_err("nobody can tell");

    let text = format!(
        r#"{{"format":"ferroehr.withdrawal.v1","store":"clinical","number":1,"at":"{}","id":"{}","previous":"","replaces":null}}"#,
        act.at, act.id
    );
    std::fs::write(&unseen, text).expect("the volume shows the line");
    let lines = journal.read(1).expect("the line is whole");
    let sealed = lines.first().and_then(|line| line.sealed.as_ref());
    assert_eq!(sealed, Some(&act.sealed));
}

/// GDPR Art. 32(1)(a): whoever has the files and not the key counts no erasures.
#[test]
fn a_sealed_erasure_has_the_size_of_a_common_line() {
    let place = Place::new();
    let journal = journal(&place.0);
    let now = jiff::Timestamp::now();
    let id = Uuid::now_v7;
    let common = State::Ehr(EhrAccess {
        created: now,
        restrictions: vec![Restriction {
            id: id(),
            object: Some(id()),
            ground: "gdpr-18-1-a".to_owned(),
            requested_at: now,
            lifted_at: None,
        }],
        holds: vec![Hold {
            id: id(),
            object: id(),
            withheld_at: now,
            withheld_until: now,
            released_at: None,
        }],
        objects: true,
        overridden: None,
        is_queryable: true,
        is_modifiable: true,
        subject: None,
        settings: Some(crate::admin_existence::restricted().to_string()),
        moved: Vec::new(),
    });
    let login = Bound {
        selector: "login".to_owned(),
        issuer: "https://login.example".to_owned(),
        id: id().to_string(),
    };
    let party = State::Party(PartyAccess {
        created: now,
        lifecycle_state: "532".to_owned(),
        content: Some(PartyContent::Person(PersonAccess {
            template: Some("person.v1".to_owned()),
            bound: [login].into(),
            roles: [id(), id()].into(),
            relationships: std::collections::BTreeSet::new(),
        })),
    });
    let mut previous = String::new();
    let states = [State::Empty, State::Policy, State::Erased, common, party];
    for (number, state) in (1..).zip(states) {
        let act = Act {
            id: id(),
            at: now,
            sealed: Sealed {
                object: id(),
                state,
            },
            replaces: None,
        };
        previous = journal.append(number, &previous, &act).expect("written");
    }
    let sizes: Vec<u64> = std::fs::read_dir(place.0.join("clinical"))
        .expect("the directory reads")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "sealed"))
        .map(|path| path.metadata().expect("a size").len())
        .collect();
    assert_eq!(sizes.len(), 5);
    assert!(sizes.iter().all(|size| *size == sizes[0]), "{sizes:?}");
    assert_eq!(journal.read(1).expect("each line opens").len(), 5);
}
