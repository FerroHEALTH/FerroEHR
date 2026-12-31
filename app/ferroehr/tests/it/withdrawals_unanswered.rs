// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A journal of withdrawals on a volume that stops answering, and what its files tell
//! by their size. No openEHR spec governs it: our own design (#8361).

use std::io::Write as _;
use std::path::PathBuf;

use ferroehr::storage::error::StorageError;
use ferroehr::withdrawals::access::{
    Bound, EhrAccess, Hold, PartyAccess, PartyContent, PersonAccess, Restriction, Sealed, State,
};
use ferroehr::withdrawals::journal::Act;
use uuid::Uuid;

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
