// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ids of the search tokens the intake resolved, which a later statement
//! sends in place of the tokens' text (#7552).
//!
//! A statement resolves units: an entry's shared tokens, which name one
//! shared set, and each of its other tokens alone, so every resolved unit
//! maps to one id. A shared set is never deleted. A token is deleted by
//! retention once no record names it (`audit.release_search_tokens`), which
//! first moves the token generation under the generation row's lock, so a
//! statement that names ids learned under another generation is refused and
//! sent again with the tokens' text. No specification governs it: our own
//! design.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::IntakeEntry;
use crate::access_log::store::AccessLogError;

/// The intake statement as its parameters are bound.
type Statement<'e, O> = sqlx::query::QueryAs<'e, sqlx::Postgres, O, sqlx::postgres::PgArguments>;

/// A token as the store keys it: its parameter, system and code.
type TokenKey = (&'static str, Option<String>, Option<String>);

/// The most token ids [`KnownTokens`] remembers before it starts again: the
/// identifiers of the resources read make new tokens without end.
const KNOWN: usize = 65_536;

/// What a statement resolves into one id.
#[derive(Debug)]
pub(super) enum Unit {
    /// An entry's shared tokens, sorted, which name one shared set.
    Shared(Vec<TokenKey>),
    /// One other token.
    Own(TokenKey),
}

/// The ids the writers learned, under the token generation they were read
/// in.
#[derive(Debug, Default)]
struct Ids {
    generation: Option<i64>,
    own: BTreeMap<TokenKey, i32>,
    sets: BTreeMap<Vec<TokenKey>, i32>,
}

/// The search token ids the gathered writers learned the store holds.
#[derive(Debug, Default)]
pub struct KnownTokens {
    ids: Mutex<Ids>,
}

/// One statement's search tokens, each entry's in its row: the ids it names
/// directly, as the text of an `integer[]`, and the units the statement
/// resolves from their text, as a JSON array of `[unit, parameter, system,
/// code, shared]`, the unit numbered within the batch.
#[derive(Debug)]
pub(super) struct Batch {
    units: Vec<Unit>,
    generation: Option<i64>,
    /// The ids each entry names directly, in entry order.
    pub(super) known: Vec<Option<String>>,
    /// The tokens each entry has resolved from their text, in entry order.
    pub(super) texts: Vec<Option<String>>,
}

impl KnownTokens {
    /// The guard of the ids, recovered from a poisoned lock, which leaves the
    /// maps whole: each change is one insert or a clear.
    fn ids(&self) -> MutexGuard<'_, Ids> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether any id is known, so a refused statement may have named one
    /// retention removed.
    pub(super) fn held(&self) -> bool {
        let ids = self.ids();
        !ids.own.is_empty() || !ids.sets.is_empty()
    }

    /// Forgets every id.
    pub(super) fn forget(&self) {
        *self.ids() = Ids::default();
    }

    /// The search tokens of `entries` as one statement sends them.
    ///
    /// # Errors
    /// [`AccessLogError::TooMany`] when the batch holds more units than an
    /// `integer` counts, and [`AccessLogError::Canonical`] when a token does
    /// not write as JSON.
    pub(super) fn batch(&self, entries: &[IntakeEntry]) -> Result<Batch, AccessLogError> {
        let ids = self.ids();
        let mut batch = Batch {
            units: Vec::new(),
            generation: ids.generation,
            known: Vec::with_capacity(entries.len()),
            texts: Vec::with_capacity(entries.len()),
        };
        for entry in entries {
            let mut resolved: Vec<UnitToken<'_>> = Vec::new();
            let (shared, own): (Vec<_>, Vec<_>) =
                entry.tokens.iter().partition(|token| token.shared);
            let mut known = Vec::new();
            if !shared.is_empty() {
                let key: Vec<TokenKey> = shared.iter().map(|token| key_of(token)).collect();
                if let Some(set) = ids.sets.get(&key) {
                    known.push(-set);
                } else {
                    batch.unit(Unit::Shared(key), &shared, &mut resolved)?;
                }
            }
            for token in own {
                let key = key_of(token);
                if let Some(id) = ids.own.get(&key) {
                    known.push(*id);
                } else {
                    batch.unit(Unit::Own(key), &[token], &mut resolved)?;
                }
            }
            batch.known.push((!known.is_empty()).then(|| {
                let listed: Vec<String> = known.iter().map(i32::to_string).collect();
                format!("{{{}}}", listed.join(","))
            }));
            batch.texts.push(if resolved.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&resolved).map_err(AccessLogError::Canonical)?)
            });
        }
        Ok(batch)
    }

    /// Learns the ids `resolved` gives `units`, a batch's units: each unit's
    /// position, its ids and the generation they were read in.
    pub(super) fn learn(&self, units: &[Unit], resolved: &[(i32, Vec<i32>, Option<i64>)]) {
        let Some((_, _, generation)) = resolved.first() else {
            return;
        };
        let mut ids = self.ids();
        if ids.generation != *generation || ids.own.len().saturating_add(ids.sets.len()) > KNOWN {
            *ids = Ids {
                generation: *generation,
                ..Ids::default()
            };
        }
        for (unit, tokens, _) in resolved {
            let Some(unit) = usize::try_from(*unit)
                .ok()
                .and_then(|unit| unit.checked_sub(1))
                .and_then(|unit| units.get(unit))
            else {
                continue;
            };
            match (unit, tokens.as_slice()) {
                (Unit::Shared(key), [set, ..]) if *set < 0 => {
                    ids.sets.insert(key.clone(), -set);
                }
                (Unit::Own(key), [id]) if *id > 0 => {
                    ids.own.insert(key.clone(), *id);
                }
                // NOTE: our own design (#7552), a unit that resolved to no id is not learned.
                _ => {}
            }
        }
    }
}

/// One token a statement resolves from its text: its unit, parameter,
/// system, code and whether it is shared.
type UnitToken<'t> = (i32, &'static str, Option<&'t str>, Option<&'t str>, bool);

impl Batch {
    /// Adds `unit` with its `tokens`, written into `resolved`.
    fn unit<'t>(
        &mut self,
        unit: Unit,
        tokens: &[&'t super::EntryToken],
        resolved: &mut Vec<UnitToken<'t>>,
    ) -> Result<(), AccessLogError> {
        self.units.push(unit);
        let unit = number(self.units.len())?;
        for token in tokens {
            resolved.push((
                unit,
                token.parameter,
                token.system.as_deref(),
                token.code.as_deref(),
                token.shared,
            ));
        }
        Ok(())
    }

    /// `query` with the token generation the batch's ids were learned in
    /// bound as `$7`, and the batch's units, which [`KnownTokens::learn`]
    /// learns the ids of.
    pub(super) fn bound<O>(self, query: Statement<'_, O>) -> (Statement<'_, O>, Vec<Unit>) {
        (query.bind(self.generation), self.units)
    }
}

/// The key of `token`.
fn key_of(token: &super::EntryToken) -> TokenKey {
    (token.parameter, token.system.clone(), token.code.clone())
}

/// `count` as the `integer` the statement numbers by.
fn number(count: usize) -> Result<i32, AccessLogError> {
    i32::try_from(count).map_err(AccessLogError::TooMany)
}
