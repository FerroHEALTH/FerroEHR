// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The files of one store's journal.
//!
//! Line `n` is two files. `<n>.json` is open: the number, the instant, the id
//! of the act, the digest of the file of line `n - 1` and the numbers of the older
//! lines of the same object. `<n>.sealed` holds what the act was about, sealed with
//! AES-256-GCM (NIST SP 800-38D) under the key of the site, with the open file
//! as its associated data. So a line that was changed, moved or taken out is
//! found, and one written without the key does not open.
//!
//! The chain runs over the open files alone. A newer line of the same object
//! names the older ones it replaces, and their sealed parts are removed: the
//! journal keeps no history of what a person chose, and of an erased record
//! only its erasure (GDPR Art. 5(1)(e)). No specification governs the format:
//! our own design (#8361).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use aws_lc_rs::hmac;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::digest::sha256_hex;

/// The first field of every open file.
const FORMAT: &str = "ferroehr.withdrawal.v1";
/// What the key of [`Journal::name`] is derived for.
const NAMES: &[u8] = b"ferroehr.withdrawal.v1 names";
/// The length of an AES-GCM nonce, which stands before the sealed bytes.
const NONCE: usize = 12;

/// Why a journal is not written or not believed. No message holds an id.
#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    /// The key file does not hold a key.
    #[error("the [recovery] key_file does not hold 32 bytes in base64")]
    Key,
    /// A file of the journal cannot be read or written.
    #[error("the journal of withdrawals at {path} cannot be used")]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The failure.
        #[source]
        source: io::Error,
    },
    /// Another process wrote the line, or another database uses the directory.
    #[error("line {0} of the journal of withdrawals is there already")]
    Taken(u64),
    /// A line is not what its successor, its name or its seal says.
    #[error(
        "line {number} of the journal of withdrawals in {dir} is damaged: {what}. Put a whole \
             copy of that directory back; without one move it away, keep it, and run \
             `ferroehr recovery accept-gap --operator NAME`"
    )]
    Damaged {
        /// The directory of the store's journal.
        dir: PathBuf,
        /// The line.
        number: u64,
        /// What does not hold.
        what: &'static str,
    },
    /// The cipher failed.
    #[error("the journal of withdrawals cannot be sealed")]
    Seal,
}

/// The open part of a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    format: String,
    /// The store the line is of.
    pub store: String,
    /// The number, from 1 without a gap.
    pub number: u64,
    /// When the act was done.
    pub at: jiff::Timestamp,
    /// What names the act in the store.
    pub id: Uuid,
    /// The digest of the open file of the line before.
    pub previous: String,
    /// The older lines of the same object, whose sealed parts are gone.
    pub replaces: BTreeSet<u64>,
}

/// What has to be in force again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum State {
    /// One request to restrict processing (GDPR Art. 18).
    Restriction {
        /// The restricted object; `None` for the whole EHR.
        object: Option<Uuid>,
        /// The ground, a word of a fixed set.
        ground: String,
        /// When it was asked for.
        requested_at: jiff::Timestamp,
        /// When it was lifted; `None` while it is in force.
        lifted_at: Option<jiff::Timestamp>,
    },
    /// The objection to research (GDPR Art. 21(6)).
    ResearchObjection {
        /// When it was made; `None` when it was withdrawn.
        objected_at: Option<jiff::Timestamp>,
        /// The ground it was overridden on.
        ground: Option<String>,
    },
    /// What the `EHR_STATUS` says of who may use the EHR (RM ehr master04 §EHR
    /// Status).
    EhrStatus {
        /// `is_queryable`.
        is_queryable: bool,
        /// `is_modifiable`.
        is_modifiable: bool,
        /// The canonical text of its `subject`, a `PARTY_SELF`, which holds no name.
        subject: Option<String>,
    },
    /// The latest version of an object an access hangs on.
    Version {
        /// Its RM class.
        class: String,
        /// Its `version_lifecycle_state` code.
        lifecycle_state: String,
        /// Its canonical JSON text, of a party without its names and contacts; `None`
        /// for a deletion.
        content: Option<String>,
    },
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("State(..)")
    }
}

/// The sealed part of a line.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sealed {
    /// The kind of the act, as the table `withdrawal` names it.
    pub kind: String,
    /// The EHR it was about.
    pub ehr_id: Option<Uuid>,
    /// The object it was about.
    pub object_id: Option<Uuid>,
    /// What has to be in force again, where the ids do not say it.
    pub state: Option<State>,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealed")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A line as it is read.
#[derive(Debug, Clone)]
pub struct Line {
    /// The open part.
    pub open: Open,
    /// The digest of the open file, which the next line names.
    pub digest: String,
    /// The sealed part; `None` when a later line replaced it.
    pub sealed: Option<Sealed>,
}

/// The act a new line is about.
#[derive(Debug)]
pub struct Act {
    /// What names it in the store.
    pub id: Uuid,
    /// When it was done.
    pub at: jiff::Timestamp,
    /// What it was about.
    pub sealed: Sealed,
    /// The older lines of the same object.
    pub replaces: BTreeSet<u64>,
}

/// The journal of one store.
pub struct Journal {
    dir: PathBuf,
    store: &'static str,
    key: RandomizedNonceKey,
    /// What [`Journal::name`] is keyed with, derived from the key.
    names: hmac::Key,
}

impl std::fmt::Debug for Journal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Journal")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

/// The failure of `path`.
fn at(path: &Path) -> impl FnOnce(io::Error) -> JournalError {
    let path = path.to_owned();
    move |source| JournalError::Io { path, source }
}

impl Journal {
    /// The journal of `store` in `root`, under the base64 key `key`. It makes
    /// the directory of the store, and never `root`: a disk that is not
    /// mounted must not pass for an empty journal.
    ///
    /// # Errors
    /// [`JournalError::Key`], and [`JournalError::Io`] when `root` is absent.
    pub fn open(root: &Path, store: &'static str, key: &str) -> Result<Self, JournalError> {
        let key = STANDARD
            .decode(key.trim())
            .map_err(|_e| JournalError::Key)?;
        let derived = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &key), NAMES);
        let names = hmac::Key::new(hmac::HMAC_SHA256, derived.as_ref());
        let key = RandomizedNonceKey::new(&AES_256_GCM, &key).map_err(|_e| JournalError::Key)?;
        let dir = root.join(store);
        fs::metadata(root).map_err(at(root))?;
        fs::create_dir_all(&dir).map_err(at(&dir))?;
        Ok(Self {
            dir,
            store,
            key,
            names,
        })
    }

    /// The name of the erasure of `record` at `at`: the same for a store that was
    /// restored, and one that nobody computes without the key (HMAC, RFC 2104). It
    /// has the form of the random names of the other acts, so it tells no kind.
    #[must_use]
    pub fn name(&self, record: Uuid, at: jiff::Timestamp) -> Uuid {
        let mut named = hmac::Context::with_key(&self.names);
        named.update(record.as_bytes());
        named.update(&at.as_microsecond().to_be_bytes());
        let mut bytes = [0; 16];
        for (to, from) in bytes.iter_mut().zip(named.sign().as_ref()) {
            *to = *from;
        }
        uuid::Builder::from_random_bytes(bytes).into_uuid()
    }

    /// The store the journal is of.
    #[must_use]
    pub const fn store(&self) -> &'static str {
        self.store
    }

    /// The directory of its files.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn damaged(&self, number: u64, what: &'static str) -> JournalError {
        JournalError::Damaged {
            dir: self.dir.clone(),
            number,
            what,
        }
    }

    fn file(&self, number: u64, part: &str) -> PathBuf {
        // Twenty digits hold every number, so the names sort as the numbers do.
        self.dir.join(format!("{number:020}.{part}"))
    }

    /// Writes `act` as line `number` after the line whose digest is
    /// `previous`, and returns its own digest. The sealed parts it replaces go.
    ///
    /// # Errors
    /// [`JournalError::Taken`] when the line is there, and a failure to seal
    /// or to write, after which the line is not there.
    pub fn append(&self, number: u64, previous: &str, act: &Act) -> Result<String, JournalError> {
        let open = Open {
            format: FORMAT.to_owned(),
            store: self.store.to_owned(),
            number,
            at: act.at,
            id: act.id,
            previous: previous.to_owned(),
            replaces: act.replaces.clone(),
        };
        let open = serde_json::to_string(&open).map_err(|_e| JournalError::Seal)?;
        let mut sealed = serde_json::to_vec(&act.sealed).map_err(|_e| JournalError::Seal)?;
        let nonce = self
            .key
            .seal_in_place_append_tag(Aad::from(open.as_bytes()), &mut sealed)
            .map_err(|_e| JournalError::Seal)?;
        let mut kept = nonce.as_ref().to_vec();
        kept.append(&mut sealed);
        // The open file makes the line, so it comes last: a sealed part alone
        // is what a crash left, and the next attempt writes over it.
        if self
            .file(number, "json")
            .try_exists()
            .map_err(at(&self.dir))?
        {
            return Err(JournalError::Taken(number));
        }
        self.write(&self.file(number, "sealed"), &kept, number, false)?;
        self.write(&self.file(number, "json"), open.as_bytes(), number, true)?;
        self.replace(number, &act.replaces)?;
        Ok(sha256_hex(&open))
    }

    /// Removes the sealed parts of the lines line `number` replaces.
    ///
    /// # Errors
    /// A file does not go.
    pub fn replace(&self, number: u64, lines: &BTreeSet<u64>) -> Result<(), JournalError> {
        for old in lines.iter().filter(|old| **old < number) {
            let path = self.file(*old, "sealed");
            match fs::remove_file(&path) {
                Err(gone) if gone.kind() == io::ErrorKind::NotFound => {}
                removed => removed.map_err(at(&path))?,
            }
        }
        Ok(())
    }

    /// Writes `bytes` whole and to the disk under a name of its own, and only
    /// then as `path`, so no reader sees half a file.
    fn write(
        &self,
        path: &Path,
        bytes: &[u8],
        number: u64,
        once: bool,
    ) -> Result<(), JournalError> {
        let draft = self.dir.join(format!(".{}", Uuid::now_v7()));
        let written = (|| {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            // The server alone reads its journal.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&draft)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            // A link refuses a name that is there, where a rename takes it over.
            if once {
                fs::hard_link(&draft, path)?;
            } else {
                fs::rename(&draft, path)?;
            }
            File::open(&self.dir)?.sync_all()
        })();
        if once || written.is_err() {
            // NOTE: our own design, a draft that stays behind is no line and is never read.
            drop(fs::remove_file(&draft));
        }
        match written {
            Err(there) if once && there.kind() == io::ErrorKind::AlreadyExists => {
                Err(JournalError::Taken(number))
            }
            written => written.map_err(at(path)),
        }
    }

    /// The numbers of the lines that are there, in order.
    ///
    /// # Errors
    /// The directory does not read.
    pub fn numbers(&self) -> Result<BTreeSet<u64>, JournalError> {
        let mut numbers = BTreeSet::new();
        for entry in fs::read_dir(&self.dir).map_err(at(&self.dir))? {
            let name = entry.map_err(at(&self.dir))?.file_name();
            let number = name.to_str().and_then(|name| name.strip_suffix(".json"));
            if let Some(number) = number.and_then(|number| number.parse().ok()) {
                numbers.insert(number);
            }
        }
        Ok(numbers)
    }

    /// The open part of line `number` and the digest of its file; `None` when
    /// it is not there.
    ///
    /// # Errors
    /// The file does not read, or is no line of this store at that number.
    pub fn open_part(&self, number: u64) -> Result<Option<(Open, String)>, JournalError> {
        let path = self.file(number, "json");
        let text = match fs::read_to_string(&path) {
            Err(gone) if gone.kind() == io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(at(&path))?,
        };
        let damaged = |what| self.damaged(number, what);
        let open: Open =
            serde_json::from_str(&text).map_err(|_e| damaged("it does not read as a line"))?;
        if open.format != FORMAT || open.store != self.store || open.number != number {
            return Err(damaged("it is no line of this store at this number"));
        }
        Ok(Some((open, sha256_hex(&text))))
    }

    /// Every line from `first` on, checked: no number is missing, each names
    /// the one before it, each sealed part opens, and one that is gone was
    /// replaced by a later line.
    ///
    /// # Errors
    /// [`JournalError::Damaged`] names the first line that does not hold.
    pub fn read(&self, first: u64) -> Result<Vec<Line>, JournalError> {
        let mut lines: Vec<Line> = Vec::new();
        let mut wanted = first;
        for number in self.numbers()?.range(first..) {
            let damaged = |what| self.damaged(*number, what);
            if *number != wanted {
                return Err(self.damaged(wanted, "it is missing"));
            }
            wanted = wanted.saturating_add(1);
            let (open, digest) = self
                .open_part(*number)?
                .ok_or_else(|| damaged("it is missing"))?;
            if lines
                .last()
                .is_some_and(|line| line.digest != open.previous)
            {
                return Err(damaged("it does not follow the line before it"));
            }
            let sealed = self.sealed_part(*number)?;
            lines.push(Line {
                open,
                digest,
                sealed,
            });
        }
        let replaced: BTreeMap<u64, u64> = lines
            .iter()
            .flat_map(|line| {
                line.open
                    .replaces
                    .iter()
                    .map(|old| (*old, line.open.number))
            })
            .collect();
        for line in &lines {
            let number = line.open.number;
            if line.sealed.is_none() && replaced.get(&number).is_none_or(|by| *by <= number) {
                return Err(self.damaged(
                    number,
                    "its sealed part is gone and no later line replaced it",
                ));
            }
        }
        Ok(lines)
    }

    /// The sealed part of line `number`, opened; `None` when it is gone.
    pub(super) fn sealed_part(&self, number: u64) -> Result<Option<Sealed>, JournalError> {
        let damaged = |what| self.damaged(number, what);
        let path = self.file(number, "sealed");
        let mut kept = match fs::read(&path) {
            Err(gone) if gone.kind() == io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(at(&path))?,
        };
        let path = self.file(number, "json");
        let open = fs::read(&path).map_err(at(&path))?;
        let opened = "its sealed part does not open under the [recovery] key_file; \
                      give the key it was written with";
        let (nonce, sealed) = kept
            .split_at_mut_checked(NONCE)
            .ok_or_else(|| damaged(opened))?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_e| damaged(opened))?;
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(open.as_slice()), sealed)
            .map_err(|_e| damaged(opened))?;
        serde_json::from_slice(plain)
            .map(Some)
            .map_err(|_e| damaged("its sealed part does not read"))
    }

    /// Removes the lines before `first`, the oldest first, so that what is
    /// left has no gap.
    ///
    /// # Errors
    /// A file does not go.
    pub fn forget_before(&self, first: u64) -> Result<(), JournalError> {
        for number in self.numbers()?.range(..first) {
            for part in ["sealed", "json"] {
                let path = self.file(*number, part);
                match fs::remove_file(&path) {
                    Err(gone) if gone.kind() == io::ErrorKind::NotFound => {}
                    removed => removed.map_err(at(&path))?,
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const OTHER: &str = "//////////////////////////////////////////8=";

    /// A directory that goes with the case.
    struct Place(PathBuf);

    impl Place {
        fn new() -> Self {
            let place = std::env::temp_dir().join(format!("withdrawals-{}", Uuid::now_v7()));
            fs::create_dir_all(&place).expect("the place is made");
            Self(place)
        }

        fn journal(&self) -> Journal {
            Journal::open(&self.0, "clinical", KEY).expect("the journal opens")
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("the place goes");
        }
    }

    fn act(ehr: u128, replaces: &[u64]) -> Act {
        Act {
            id: Uuid::now_v7(),
            at: jiff::Timestamp::UNIX_EPOCH,
            sealed: Sealed {
                kind: "access_settings".to_owned(),
                ehr_id: Some(Uuid::from_u128(ehr)),
                object_id: None,
                state: Some(State::Version {
                    class: "EHR_ACCESS".to_owned(),
                    lifecycle_state: "532".to_owned(),
                    content: Some(r#"{"default_access":"restricted"}"#.to_owned()),
                }),
            },
            replaces: replaces.iter().copied().collect(),
        }
    }

    /// Three lines, the third in place of the first.
    fn three(journal: &Journal) {
        let mut previous = String::new();
        for (number, act) in [act(7, &[]), act(8, &[]), act(7, &[1])].iter().enumerate() {
            let number = u64::try_from(number).expect("small") + 1;
            previous = journal
                .append(number, &previous, act)
                .expect("the line is written");
        }
    }

    fn damage(journal: &Journal) -> u64 {
        match journal.read(1) {
            Err(JournalError::Damaged { number, .. }) => number,
            read => panic!("damage is found, not {read:?}"),
        }
    }

    #[test]
    fn a_line_loses_its_content_to_a_newer_one_and_the_chain_holds() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        let lines = journal.read(1).expect("the journal reads");
        assert_eq!(lines.len(), 3);
        assert!(lines[0].sealed.is_none(), "the older choice is gone");
        assert!(lines[1].sealed.is_some() && lines[2].sealed.is_some());
    }

    #[test]
    fn no_file_holds_an_id_or_a_setting_in_the_open() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        for file in fs::read_dir(&journal.dir).expect("the directory reads") {
            let bytes = fs::read(file.expect("a file").path()).expect("the file reads");
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("restricted") && !text.contains("access_settings"));
            assert!(!text.contains(&Uuid::from_u128(8).to_string()));
        }
    }

    #[test]
    fn a_content_that_went_without_a_newer_line_is_damage() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        fs::remove_file(journal.file(2, "sealed")).expect("removed");
        assert_eq!(damage(&journal), 2);
    }

    #[test]
    fn a_missing_line_is_damage() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        fs::remove_file(journal.file(2, "json")).expect("removed");
        assert_eq!(damage(&journal), 2);
    }

    #[test]
    fn a_changed_line_is_damage() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        let path = journal.file(2, "json");
        let text = fs::read_to_string(&path).expect("read");
        fs::write(&path, text.replace("1970", "1971")).expect("written");
        assert_eq!(damage(&journal), 2, "its own seal is over the open file");
    }

    #[test]
    fn a_journal_does_not_open_under_another_key() {
        let place = Place::new();
        three(&place.journal());
        let other = Journal::open(&place.0, "clinical", OTHER).expect("opens");
        assert_eq!(damage(&other), 2, "the first line has no content to open");
    }

    #[test]
    fn a_line_is_never_written_over() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        let refused = journal.append(3, "", &act(9, &[]));
        assert!(matches!(refused, Err(JournalError::Taken(3))));
        assert_eq!(journal.read(1).expect("it still reads").len(), 3);
    }

    #[test]
    fn what_is_left_after_the_oldest_lines_went_still_reads() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        journal.forget_before(3).expect("they go");
        assert_eq!(journal.read(3).expect("it reads").len(), 1);
        assert_eq!(journal.numbers().expect("numbers"), BTreeSet::from([3]));
    }

    #[test]
    fn a_directory_that_is_not_mounted_is_refused() {
        let place = Place::new();
        let absent = place.0.join("absent");
        assert!(matches!(
            Journal::open(&absent, "clinical", KEY),
            Err(JournalError::Io { .. })
        ));
    }
}
