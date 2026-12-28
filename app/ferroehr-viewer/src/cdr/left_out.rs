// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The changes made here that the newest version of a composition lacks.
//!
//! A composition received from another system gets a branch when it is changed
//! here (BASE 1.2.0, `VERSION_TREE_ID`). A version received later is then the
//! newest one, and every list reads it without the change, until a version names
//! the change as the one before it or merges it (RM 1.2.0 common,
//! `ORIGINAL_VERSION`). AQL has no path to either, so the versions of the few
//! compositions this can hold for are read one by one.

use std::collections::{BTreeMap, BTreeSet};

use futures::{StreamExt as _, stream};
use uuid::Uuid;

use crate::cdr::composition::{Held, VersionUid};
use crate::cdr::compositions::texts;
use crate::cdr::drafts::one_of_objects;
use crate::cdr::party::MOST_NAMED;
use crate::cdr::query::Scope;
use crate::cdr::record::MOST;
use crate::cdr::{Cdr, CdrError, Credential};

/// The versions of a record's compositions that stand on a branch, the one
/// committed last first: after the object and the system, their tree id alone
/// holds a full stop.
pub const BRANCHED: &str = "SELECT v/uid/value \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id AND v/uid/value LIKE '*::*::*.*' \
     ORDER BY v/commit_audit/time_committed/value DESC LIMIT 201";

/// The most earlier versions one composition is read back by.
const MOST_READ: usize = 10;

/// The most compositions whose versions are read; of any other the page says
/// that a change may be missing.
const MOST_CHECKED: usize = 10;

/// The compositions whose versions are read at the same time.
const AT_ONCE: usize = 4;

/// A composition whose newest version lacks a change made here.
#[derive(Clone, PartialEq, Eq)]
pub struct Lacking {
    /// The composition's name in its newest version.
    pub name: Option<String>,
    /// The last version of each branch the newest one does not come from.
    pub branches: Vec<VersionUid>,
}

impl std::fmt::Debug for Lacking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lacking")
            .field("branches", &self.branches)
            .finish_non_exhaustive()
    }
}

/// The compositions of a record that lack a change, and whether it can hold
/// more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// The compositions, the one changed last first.
    pub rows: Vec<Lacking>,
    /// Whether the record holds more versions on a branch than were read.
    pub more: bool,
}

/// The query of the newest version and the name of each of `count`
/// compositions; `$object0` and on are their versioned objects. A composition
/// that is deleted since has none.
fn newest(count: usize) -> String {
    format!(
        "SELECT v/uid/value, c/name/value \
         FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v CONTAINS COMPOSITION c \
         WHERE e/ehr_id/value = $ehr_id AND ({})",
        one_of_objects(count)
    )
}

/// The last version of each branch among `known`, versions of one composition
/// in the order they were committed, by the trunk version it leaves, its number
/// and its system.
fn tips(known: impl IntoIterator<Item = VersionUid>) -> BTreeMap<(u32, u32, String), VersionUid> {
    known
        .into_iter()
        .filter_map(|version| {
            let (trunk, branch, _) = version.on_branch()?;
            Some(((trunk, branch, version.system().to_owned()), version))
        })
        .collect()
}

/// Logs that an earlier version did not read; its branch then stays told.
fn unread(error: &CdrError) {
    let failure = error.failure();
    tracing::warn!(read = "an earlier version", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
}

impl Cdr {
    /// Reads the compositions of the EHR `ehr_id` whose newest version lacks a
    /// change made here. A record without a branch costs one query.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a result set of another shape, and the
    /// errors of [`Cdr::query`].
    pub async fn left_out(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<LeftOut, CdrError> {
        let of = Scope::Record(ehr_id);
        let none = BTreeMap::<&str, String>::new();
        let mut listed = texts(self.query(credential, of, BRANCHED, &none).await?, 1)?
            .into_iter()
            .map(|row| VersionUid::named(row.first().and_then(Option::as_deref)))
            .collect::<Result<Vec<VersionUid>, CdrError>>()?;
        let more = listed.len() > MOST;
        listed.truncate(MOST);
        let mut objects: Vec<Uuid> = Vec::new();
        for uid in &listed {
            if !objects.contains(&uid.object()) {
                objects.push(uid.object());
            }
        }
        let mut newest = self.newest_of(credential, ehr_id, &objects).await?;
        let mut doubtful = Vec::new();
        for object in &objects {
            let Some((uid, name)) = newest.remove(object) else {
                continue;
            };
            let known: Vec<VersionUid> = listed
                .iter()
                .rev()
                .filter(|one| one.object() == *object)
                .cloned()
                .collect();
            // A branch that ends in the newest version is a change made here with nothing received
            // since, and needs no further read.
            if tips(known.clone()).values().any(|tip| *tip != uid) {
                doubtful.push((uid, name, known));
            }
        }
        let rows = stream::iter(doubtful.into_iter().enumerate())
            .map(|(place, (uid, name, known))| async move {
                let read = if place < MOST_CHECKED {
                    self.composition_version(credential, ehr_id, &uid)
                        .await
                        .inspect_err(unread)
                        .ok()
                } else {
                    None
                };
                let branches = match read {
                    Some(held) => {
                        self.branches_left_out(credential, ehr_id, (&uid, &held), known)
                            .await
                    }
                    None => tips(known)
                        .into_values()
                        .filter(|tip| *tip != uid)
                        .collect(),
                };
                Lacking { name, branches }
            })
            .buffered(AT_ONCE)
            .filter(|lacking| futures::future::ready(!lacking.branches.is_empty()))
            .collect()
            .await;
        Ok(LeftOut { rows, more })
    }

    /// Reads the newest version and the name of each composition of `objects`
    /// that has one.
    async fn newest_of(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        objects: &[Uuid],
    ) -> Result<BTreeMap<Uuid, (VersionUid, Option<String>)>, CdrError> {
        let reads = objects.chunks(MOST_NAMED).map(|some| async move {
            let parameters: BTreeMap<String, String> = some
                .iter()
                .enumerate()
                .map(|(index, object)| (format!("object{index}"), object.to_string()))
                .collect();
            let of = Scope::Record(ehr_id);
            let aql = newest(some.len());
            texts(self.query(credential, of, &aql, &parameters).await?, 2)
        });
        futures::future::try_join_all(reads)
            .await?
            .into_iter()
            .flatten()
            .map(|row| {
                let mut cells = row.into_iter();
                let uid = VersionUid::named(cells.next().flatten().as_deref())?;
                Ok((uid.object(), (uid, cells.next().flatten())))
            })
            .collect()
    }

    /// The last version of each branch among `known`, the versions of one
    /// composition in the order they were committed, that its newest version
    /// `uid`, held as `newest`, does not come from.
    ///
    /// The versions behind the newest are read back to where a branch leaves. One
    /// that does not read, or lies too far back, leaves its branch in the answer.
    pub async fn branches_left_out(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        (uid, newest): (&VersionUid, &Held),
        known: impl IntoIterator<Item = VersionUid>,
    ) -> Vec<VersionUid> {
        let mut open = tips(known);
        open.retain(|_, tip| tip != uid);
        let mut seen = BTreeSet::new();
        let mut behind: Vec<VersionUid> = newest.inputs().collect();
        while let Some(uid) = behind.pop() {
            open.retain(|_, tip| *tip != uid);
            let Some(leaves) = open.keys().map(|(trunk, ..)| *trunk).min() else {
                break;
            };
            if uid.number().is_none_or(|number| number <= leaves)
                || seen.len() == MOST_READ
                || !seen.insert(uid.to_string())
            {
                continue;
            }
            match self.composition_version(credential, ehr_id, &uid).await {
                Ok(held) => behind.extend(held.inputs()),
                Err(error) => unread(&error),
            }
        }
        open.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{BRANCHED, MOST_NAMED, newest, tips};
    use crate::cdr::composition::VersionUid;

    #[test]
    fn the_queries_of_the_branches_parse() {
        for aql in [BRANCHED.to_owned(), newest(1), newest(MOST_NAMED)] {
            assert!(parse_str(&aql).is_ok(), "{aql}");
        }
    }

    #[test]
    fn a_branch_is_told_by_its_last_version_and_the_trunk_is_none() {
        let known = ["1", "1.1.1", "1.1.2", "2", "2.1.1"].map(|tree| {
            format!("8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::{tree}")
                .parse::<VersionUid>()
                .expect("a version uid")
        });
        let last: Vec<String> = tips(known)
            .values()
            .map(|tip| tip.tree().to_owned())
            .collect();
        assert_eq!(last, ["1.1.2", "2.1.1"]);
    }
}
