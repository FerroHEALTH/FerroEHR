// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `search_tokens` each set of search tokens of a system record resolved
//! to, which a later write that runs on its own sends in place of the
//! tokens' text (#7710).
//!
//! Records of one caller and one operation carry the same tokens, so their
//! text would cross the wire with every request. A write names the ids it
//! learned instead, with the token epoch they were learned under, which
//! retention moves each time it deletes a token, and a restored store too
//! (`crate::search_token_epoch`). A write naming another epoch is
//! refused, the ids are forgotten and the write runs again with the text. No
//! specification governs it: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The search tokens of one record.
#[cfg(feature = "fhir")]
pub(crate) type Tokens = BTreeSet<crate::system_log::search::SearchToken>;

/// The search tokens of one record: a slim build renders no document, so no
/// record carries a token.
#[cfg(not(feature = "fhir"))]
pub(crate) type Tokens = BTreeSet<std::convert::Infallible>;

/// The most token sets [`KnownTokens`] remembers before it starts again.
const KEPT: usize = 4096;

/// The `search_tokens` the system writes resolved, by the tokens they were
/// resolved from.
#[derive(Debug, Default)]
pub(crate) struct KnownTokens {
    kept: Mutex<Kept>,
}

/// The learned sets and the token epoch they were all learned under.
#[derive(Debug, Default)]
struct Kept {
    epoch: i64,
    /// The sets of the records that name no request.
    sets: BTreeMap<Tokens, Arc<[i32]>>,
    /// The sets of the records whose request the statement added.
    requested: BTreeMap<Tokens, Arc<[i32]>>,
}

impl Kept {
    /// The sets of the records that name their request, or of the others.
    fn of(&mut self, requested: bool) -> &mut BTreeMap<Tokens, Arc<[i32]>> {
        if requested {
            &mut self.requested
        } else {
            &mut self.sets
        }
    }

    /// Forgets every set.
    fn clear(&mut self) {
        self.sets.clear();
        self.requested.clear();
    }
}

impl KnownTokens {
    /// The guard of the sets, recovered from a poisoned lock, which leaves
    /// them whole: each change is one insert or a clear.
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The `search_tokens` each of `records` resolved to, when a write
    /// learned it, and the epoch every one of them was learned under. Each
    /// record is its tokens and whether the statement adds its request's.
    #[cfg(feature = "fhir")]
    pub(crate) fn named<'t>(
        &self,
        records: impl Iterator<Item = (&'t Tokens, bool)>,
    ) -> (i64, Vec<Option<Arc<[i32]>>>) {
        let mut kept = self.kept();
        let named = records
            .map(|(tokens, requested)| {
                (!tokens.is_empty())
                    .then(|| kept.of(requested).get(tokens).cloned())
                    .flatten()
            })
            .collect();
        (kept.epoch, named)
    }

    /// Learns the `search_tokens` a written statement answered for the
    /// records it resolved from text under `epoch`: `taught` holds each such
    /// record's position, whether it names its request, and its tokens,
    /// `resolved` each position and what it resolved to.
    pub(crate) fn learn(
        &self,
        taught: Vec<(i32, bool, Tokens)>,
        resolved: Vec<(i32, Vec<i32>, i64)>,
    ) {
        let mut kept = self.kept();
        let mut ids_of = BTreeMap::new();
        for (record, ids, epoch) in resolved {
            if epoch != kept.epoch {
                kept.clear();
                kept.epoch = epoch;
            }
            ids_of.insert(record, ids);
        }
        for (record, requested, tokens) in taught {
            let Some(ids) = ids_of.remove(&record) else {
                continue;
            };
            let sets = kept.of(requested);
            if sets.len() >= KEPT {
                sets.clear();
            }
            sets.insert(tokens, Arc::from(ids));
        }
    }

    /// Forgets every set, after a write naming them was refused because
    /// the token epoch moved.
    pub(crate) fn forget(&self) {
        self.kept().clear();
    }
}
