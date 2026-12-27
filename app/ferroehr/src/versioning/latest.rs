// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which version of an object was added last.
//!
//! RM common `VERSIONED_OBJECT.latest_version`: "the most recently added version
//! (i.e. on trunk or any branch)". Versions one import lands are added in one act
//! and share its commit time (master06 §Copying), so among them the time each was
//! committed where it came from decides. No openEHR spec orders them: our own
//! design.

use std::collections::BTreeMap;

use crate::versioning::object_version_id::TreeId;

/// A version's place in its tree and when it was committed where it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// Its place in the tree.
    pub(crate) tree: TreeId,
    /// The system that created it.
    pub(crate) system: String,
    /// When it was committed there.
    pub(crate) made: jiff::Timestamp,
}

/// A line of the tree: the trunk, or one system's branch at a fork.
type Line = (String, i32, i32);

impl Place {
    /// The line the version is on.
    fn line(&self) -> Line {
        let (trunk, branch, _) = self.tree.columns();
        if branch == 0 {
            (String::new(), 0, 0)
        } else {
            (self.system.to_ascii_lowercase(), trunk, branch)
        }
    }
}

/// When each of `places` was made, no earlier than the version it follows,
/// whatever the clocks of two systems say.
pub(crate) fn made_in_order(places: &[Place]) -> Vec<jiff::Timestamp> {
    let mut order: Vec<usize> = (0..places.len()).collect();
    // The trunk's line sorts first, so a branch finds the version it forks from.
    order.sort_by_key(|at| {
        places
            .get(*at)
            .map(|place| (place.line(), place.tree.columns()))
    });
    let mut trunk: BTreeMap<i32, jiff::Timestamp> = BTreeMap::new();
    let mut last: BTreeMap<Line, jiff::Timestamp> = BTreeMap::new();
    let mut made = vec![jiff::Timestamp::MIN; places.len()];
    for at in order {
        let (Some(place), Some(slot)) = (places.get(at), made.get_mut(at)) else {
            continue;
        };
        let line = place.line();
        let (fork, branch, _) = place.tree.columns();
        let before = last.get(&line).copied().or_else(|| {
            (branch != 0)
                .then(|| trunk.range(..=fork).next_back().map(|(_, at)| *at))
                .flatten()
        });
        *slot = before.map_or(place.made, |before| before.max(place.made));
        last.insert(line, *slot);
        if branch == 0 {
            trunk.insert(fork, *slot);
        }
    }
    made
}

/// One stored version of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    /// Its commit ordinal.
    pub(crate) sys_version: i32,
    /// When it was committed here.
    pub(crate) committed_at: jiff::Timestamp,
    /// Its place, made when it was committed here unless it was imported.
    pub(crate) place: Place,
}

impl Stored {
    /// The version `sys_version` at `tree`, created by `system` and committed here
    /// at `committed_at`; `wrapped` is the time its wrapped original names, `None`
    /// for a version made here.
    pub(crate) fn new(
        sys_version: i32,
        committed_at: jiff::Timestamp,
        tree: TreeId,
        system: String,
        wrapped: Option<&str>,
    ) -> Self {
        // NOTE: an import refuses an original without an instant, and a version made here has no
        // wrapped original, so a time that does not read is the time it was committed here.
        let made = wrapped.and_then(|made| made.parse().ok());
        Self {
            sys_version,
            committed_at,
            place: Place {
                tree,
                system,
                made: made.unwrap_or(committed_at),
            },
        }
    }
}

/// The ordinal of the version of `versions`, all of one object, that was added
/// last; `None` for no version.
pub(crate) fn added_last(versions: &[Stored]) -> Option<i32> {
    let places: Vec<Place> = versions.iter().map(|v| v.place.clone()).collect();
    let made = made_in_order(&places);
    let mut tips: BTreeMap<Line, (jiff::Timestamp, jiff::Timestamp, i32)> = BTreeMap::new();
    for (version, made) in versions.iter().zip(made) {
        let key = (version.committed_at, made, version.sys_version);
        tips.entry(version.place.line())
            .and_modify(|tip| {
                if tip.2 < key.2 {
                    *tip = key;
                }
            })
            .or_insert(key);
    }
    tips.into_values().max().map(|(_, _, ordinal)| ordinal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> jiff::Timestamp {
        jiff::Timestamp::from_second(second).expect("a time")
    }

    fn place(tree: TreeId, made: i64) -> Place {
        Place {
            tree,
            system: "sys".to_owned(),
            made: at(made),
        }
    }

    fn stored(sys_version: i32, committed: i64, place: Place) -> Stored {
        Stored {
            sys_version,
            committed_at: at(committed),
            place,
        }
    }

    #[test]
    fn the_version_committed_last_is_the_latest_on_either_line() {
        let trunk = stored(1, 10, place(TreeId::trunk(1), 10));
        let branch = stored(2, 20, place(TreeId::branch(1, 1, 1), 20));
        let received = stored(3, 30, place(TreeId::trunk(2), 5));
        assert_eq!(added_last(&[]), None);
        assert_eq!(added_last(std::slice::from_ref(&trunk)), Some(1));
        assert_eq!(added_last(&[trunk.clone(), branch.clone()]), Some(2));
        assert_eq!(added_last(&[trunk, branch, received]), Some(3));
    }

    #[test]
    fn among_versions_of_one_import_the_one_made_last_is_the_latest() {
        let trunk = [
            stored(1, 100, place(TreeId::trunk(1), 1)),
            stored(2, 100, place(TreeId::trunk(2), 2)),
            stored(3, 100, place(TreeId::trunk(3), 9)),
        ];
        let old = stored(4, 100, place(TreeId::branch(2, 1, 1), 5));
        let new = stored(4, 100, place(TreeId::branch(2, 1, 1), 12));
        assert_eq!(added_last(&[&trunk[..], &[old]].concat()), Some(3));
        assert_eq!(added_last(&[&trunk[..], &[new]].concat()), Some(4));
    }

    #[test]
    fn a_version_is_never_made_before_the_one_it_follows() {
        let places = [
            place(TreeId::branch(1, 1, 1), 3),
            place(TreeId::trunk(2), 4),
            place(TreeId::trunk(1), 7),
            place(TreeId::branch(1, 1, 2), 8),
        ];
        assert_eq!(made_in_order(&places), [at(7), at(7), at(7), at(8)]);
    }
}
