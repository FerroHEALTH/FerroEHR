// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The files of one store's journal.
//!
//! Line `n` is two files. `<n>.json` is open: the number, the instant, the id
//! of the act, the digest of the file of line `n - 1` and the number of the older
//! line of the same object. `<n>.<digest>.sealed` holds what the object gives access to,
//! sealed with AES-256-GCM (NIST SP 800-38D) under the key of the site, with the open file
//! as its associated data. So a line that was changed, moved or taken out is
//! found, and one written without the key does not open.
//!
//! The link of the open file makes the line, and it names its sealed part by its own
//! digest. So a call that a volume carries out late, after another process wrote that
//! line, spoils nothing of it.
//!
//! The chain runs over the open files alone. A newer line of the same object
//! names the older one it replaces, whose sealed part is removed: the
//! journal keeps no history of what a person chose, and of an erased record
//! only its erasure (GDPR Art. 5(1)(e)). No specification governs the format:
//! our own design (#8361).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::access::Sealed;
use super::disk::Disk;
use crate::digest::sha256_hex;

/// The first field of every open file.
const FORMAT: &str = "ferroehr.withdrawal.v1";
/// The length of an AES-GCM nonce, which stands before the sealed bytes.
const NONCE: usize = 12;
/// To a multiple of this many bytes a content is filled up with spaces before it is
/// sealed. AES-GCM keeps the length (NIST SP 800-38D §5.2.1.2), so the short line of an
/// erasure would be told from the others without the key.
const STEP: usize = 2048;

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
    /// The volume does not answer. What waits in the store is copied once it does.
    #[error(
        "the journal of withdrawals does not answer: a call on its directory did not return \
             within five seconds"
    )]
    Unanswered,
    /// The thread of the file work cannot be started.
    #[error("the work on the journal of withdrawals cannot be started")]
    Thread(#[source] io::Error),
    /// Another process wrote the line, or another database uses the directory.
    #[error(
        "line {0} of the journal of withdrawals is there already: another database writes into \
             this directory. Give each database a [recovery] journal_dir of its own"
    )]
    Taken(u64),
    /// The volume says that a line is there and does not show it, as after a link of
    /// this process whose answer came late. The next copy looks again.
    #[error(
        "line {0} of the journal of withdrawals is said to be there and is not seen: the volume \
             is asked again"
    )]
    Unseen(u64),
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
    /// When the line was written, for people to read: no order hangs on it.
    pub at: jiff::Timestamp,
    /// What names the act in the store.
    pub id: Uuid,
    /// The digest of the open file of the line before.
    pub previous: String,
    /// The older line of the same object, whose sealed part is gone.
    pub replaces: Option<u64>,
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
    /// When its line is written.
    pub at: jiff::Timestamp,
    /// What it was about.
    pub sealed: Sealed,
    /// The older line of the same object.
    pub replaces: Option<u64>,
}

/// The journal of one store.
pub struct Journal {
    dir: PathBuf,
    store: &'static str,
    key: RandomizedNonceKey,
    disk: Disk,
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
        let key = RandomizedNonceKey::new(&AES_256_GCM, &key).map_err(|_e| JournalError::Key)?;
        let dir = root.join(store);
        fs::metadata(root).map_err(at(root))?;
        fs::create_dir_all(&dir).map_err(at(&dir))?;
        Ok(Self {
            dir,
            store,
            key,
            disk: Disk::default(),
        })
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

    /// Where the work on its files runs.
    pub(super) const fn disk(&self) -> &Disk {
        &self.disk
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

    /// Where the sealed part of line `number` stands, whose open file holds `open`:
    /// under its digest, or as v6.0.0-rc21 named it.
    fn sealed_files(&self, number: u64, open: &[u8]) -> [PathBuf; 2] {
        let named = format!("{}.sealed", sha256_hex(&String::from_utf8_lossy(open)));
        [self.file(number, &named), self.file(number, "sealed")]
    }

    /// Removes `path`, which may be gone.
    fn remove(&self, path: &Path) -> Result<(), JournalError> {
        self.disk.call()?;
        match fs::remove_file(path) {
            Err(gone) if gone.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed.map_err(at(path)),
        }
    }

    /// Writes `act` as line `number` after the line whose digest is
    /// `previous`, and returns its own digest. The sealed part it replaces goes.
    ///
    /// # Errors
    /// [`JournalError::Taken`] when another line is there, [`JournalError::Unseen`] when
    /// this one may be, and a failure to seal or to write.
    pub fn append(&self, number: u64, previous: &str, act: &Act) -> Result<String, JournalError> {
        let open = Open {
            format: FORMAT.to_owned(),
            store: self.store.to_owned(),
            number,
            at: act.at,
            id: act.id,
            previous: previous.to_owned(),
            replaces: act.replaces,
        };
        let open = serde_json::to_string(&open).map_err(|_e| JournalError::Seal)?;
        let mut sealed = serde_json::to_vec(&act.sealed).map_err(|_e| JournalError::Seal)?;
        // JSON reads over the spaces (RFC 8259 §2).
        sealed.resize(sealed.len().next_multiple_of(STEP), b' ');
        let nonce = self
            .key
            .seal_in_place_append_tag(Aad::from(open.as_bytes()), &mut sealed)
            .map_err(|_e| JournalError::Seal)?;
        let mut kept = nonce.as_ref().to_vec();
        kept.append(&mut sealed);
        self.disk.call()?;
        if self
            .file(number, "json")
            .try_exists()
            .map_err(at(&self.dir))?
        {
            return Err(JournalError::Taken(number));
        }
        // The open file makes the line, so it comes last: a sealed part alone is what a
        // crash left, and it goes with the lines of its number.
        let [content, _] = self.sealed_files(number, open.as_bytes());
        let digest = sha256_hex(&open);
        self.write(&content, &kept, number, false)?;
        let unwritten = match self.write(&self.file(number, "json"), open.as_bytes(), number, true)
        {
            // A volume may say that of a link it made itself and answered late, so the
            // content goes only once another line is seen in its place.
            Err(JournalError::Taken(_)) => match self.open_part(number)? {
                Some((_, held)) if held == digest => None,
                Some(_) => Some(JournalError::Taken(number)),
                None => return Err(JournalError::Unseen(number)),
            },
            // It is given up before the link, never after it.
            Err(JournalError::Unanswered) => Some(JournalError::Unanswered),
            written => written.map(|()| None)?,
        };
        if let Some(unwritten) = unwritten {
            // NOTE: our own design, a content without its line is no line and goes with its number.
            drop(fs::remove_file(&content));
            return Err(unwritten);
        }
        self.replace(number, act.replaces)?;
        Ok(digest)
    }

    /// Removes the sealed part of the line `old`, which line `number` replaces.
    ///
    /// # Errors
    /// The file does not go.
    pub fn replace(&self, number: u64, old: Option<u64>) -> Result<(), JournalError> {
        let Some(old) = old.filter(|old| *old < number) else {
            return Ok(());
        };
        self.disk.call()?;
        let path = self.file(old, "json");
        let open = match fs::read(&path) {
            Err(gone) if gone.kind() == io::ErrorKind::NotFound => return Ok(()),
            read => read.map_err(at(&path))?,
        };
        for path in self.sealed_files(old, &open) {
            self.remove(&path)?;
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
            self.disk.call()?;
            let mut file = options.open(&draft).map_err(at(path))?;
            self.disk.call()?;
            file.write_all(bytes).map_err(at(path))?;
            self.disk.call()?;
            file.sync_all().map_err(at(path))?;
            self.disk.call()?;
            // A link refuses a name that is there, where a rename takes it over.
            if once {
                match fs::hard_link(&draft, path) {
                    Err(there) if there.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(JournalError::Taken(number));
                    }
                    linked => linked.map_err(at(path))?,
                }
            } else {
                fs::rename(&draft, path).map_err(at(path))?;
            }
            // The name stands from here on, so nothing gives the work up before its answer.
            File::open(&self.dir)
                .and_then(|dir| dir.sync_all())
                .map_err(at(path))
        })();
        if once || written.is_err() {
            // NOTE: our own design, a draft that stays behind is no line and is never read.
            drop(fs::remove_file(&draft));
        }
        written
    }

    /// The numbers of the lines that are there, in order.
    ///
    /// # Errors
    /// The directory does not read.
    pub fn numbers(&self) -> Result<BTreeSet<u64>, JournalError> {
        let files = self.files()?.into_iter();
        Ok(files
            .filter(|(_, open, _)| *open)
            .map(|(number, ..)| number)
            .collect())
    }

    /// The files of every line: its number, whether it is the open one, and its path, a
    /// sealed part before the open file of its line. A draft is none.
    fn files(&self) -> Result<BTreeSet<(u64, bool, PathBuf)>, JournalError> {
        self.disk.call()?;
        let mut files = BTreeSet::new();
        for entry in fs::read_dir(&self.dir).map_err(at(&self.dir))? {
            self.disk.call()?;
            let path = entry.map_err(at(&self.dir))?.path();
            let name = path.file_name().and_then(|name| name.to_str());
            let parts = name.and_then(|name| name.split_once('.'));
            let line =
                parts.and_then(|(number, part)| Some((number.parse().ok()?, part == "json")));
            if let Some((number, open)) = line {
                files.insert((number, open, path));
            }
        }
        Ok(files)
    }

    /// The open part of line `number` and the digest of its file; `None` when
    /// it is not there.
    ///
    /// # Errors
    /// The file does not read, or is no line of this store at that number.
    pub fn open_part(&self, number: u64) -> Result<Option<(Open, String)>, JournalError> {
        self.disk.call()?;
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

    /// The names of the acts of the lines after `number`, in order, up to the first
    /// number that has no line.
    ///
    /// # Errors
    /// Those of [`Self::open_part`].
    pub(super) fn names_after(&self, number: u64) -> Result<Vec<Uuid>, JournalError> {
        let mut names = Vec::new();
        for number in number.saturating_add(1).. {
            let Some((open, _)) = self.open_part(number)? else {
                break;
            };
            names.push(open.id);
        }
        Ok(names)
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
            if let Some(line) = lines.last()
                && line.digest != open.previous
            {
                let before = line.open.number;
                let files = self.files()?;
                let mut contents = files.iter().filter(|(_, open, _)| !open);
                // A line whose content stands under another digest was changed itself.
                if line.sealed.is_none() && contents.any(|(number, ..)| *number == before) {
                    return Err(self.damaged(before, "its content was not written with it"));
                }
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
            .filter_map(|line| Some((line.open.replaces?, line.open.number)))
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
        self.disk.call()?;
        let path = self.file(number, "json");
        let open = fs::read(&path).map_err(at(&path))?;
        let mut kept = None;
        for path in self.sealed_files(number, &open) {
            self.disk.call()?;
            match fs::read(&path) {
                Err(gone) if gone.kind() == io::ErrorKind::NotFound => {}
                read => {
                    kept = Some(read.map_err(at(&path))?);
                    break;
                }
            }
        }
        let Some(mut kept) = kept else {
            return Ok(None);
        };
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
        for (number, _, path) in self.files()? {
            if number >= first {
                break;
            }
            self.remove(&path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::withdrawals::access::{EhrAccess, State};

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

    fn act(ehr: u128, replaces: Option<u64>) -> Act {
        Act {
            id: Uuid::now_v7(),
            at: jiff::Timestamp::UNIX_EPOCH,
            sealed: Sealed {
                object: Uuid::from_u128(ehr),
                state: State::Ehr(EhrAccess {
                    created: jiff::Timestamp::UNIX_EPOCH,
                    restrictions: Vec::new(),
                    holds: Vec::new(),
                    objects: false,
                    overridden: None,
                    is_queryable: true,
                    is_modifiable: true,
                    subject: None,
                    settings: Some(r#"{"default_access":"restricted"}"#.to_owned()),
                    moved: Vec::new(),
                }),
            },
            replaces,
        }
    }

    /// Three lines, the third in place of the first.
    fn three(journal: &Journal) {
        let mut previous = String::new();
        for (number, act) in [act(7, None), act(8, None), act(7, Some(1))]
            .iter()
            .enumerate()
        {
            let number = u64::try_from(number).expect("small") + 1;
            previous = journal
                .append(number, &previous, act)
                .expect("the line is written");
        }
    }

    /// The sealed file of line `number`.
    fn content(journal: &Journal, number: u64) -> PathBuf {
        let open = fs::read(journal.file(number, "json")).expect("the line reads");
        let [named, _] = journal.sealed_files(number, &open);
        named
    }

    fn names(journal: &Journal) -> BTreeSet<PathBuf> {
        let files = fs::read_dir(&journal.dir).expect("the directory reads");
        files.map(|file| file.expect("a file").path()).collect()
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
        fs::remove_file(content(&journal, 2)).expect("removed");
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
        let refused = journal.append(3, "", &act(9, None));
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

    /// Work that was given up may still be under way on a volume that is back.
    #[test]
    fn work_that_was_given_up_leaves_the_journal_as_it_is() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        let before = names(&journal);
        journal.disk.give_up();
        for silent in [
            journal.append(4, "", &act(9, None)).map(drop),
            journal.replace(4, Some(3)),
            journal.forget_before(4),
        ] {
            assert!(matches!(silent, Err(JournalError::Unanswered)));
        }
        assert_eq!(names(&journal), before);
    }

    /// What another process left beside a line is none of it, and goes with its number.
    #[test]
    fn a_content_without_its_line_is_not_read_and_goes_with_the_number() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        let late = journal.sealed_files(3, b"the line of a late call");
        fs::write(&late[0], b"late").expect("written");
        assert_eq!(journal.read(1).expect("it reads").len(), 3);
        journal.forget_before(4).expect("they go");
        assert_eq!(names(&journal), BTreeSet::new());
    }

    #[test]
    fn a_content_named_as_rc21_did_is_read_replaced_and_removed() {
        let place = Place::new();
        let journal = place.journal();
        three(&journal);
        for number in [2, 3] {
            let named = journal.file(number, "sealed");
            fs::rename(content(&journal, number), named).expect("renamed");
        }
        let lines = journal.read(1).expect("it reads");
        assert!(lines[1].sealed.is_some() && lines[2].sealed.is_some());
        let newer = act(8, Some(2));
        let newest = &lines[2].digest;
        journal.append(4, newest, &newer).expect("written");
        let lines = journal.read(1).expect("it reads");
        assert!(lines[1].sealed.is_none(), "the older choice is gone");
        journal.forget_before(4).expect("they go");
        assert_eq!(names(&journal).len(), 2, "the newest line alone");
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
