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

/// One statement's search tokens: the units it resolves from their text and
/// the ids it names directly, each with its entry's 1-based position.
#[derive(Debug)]
pub(super) struct Batch<'e> {
    units: Vec<Unit>,
    unit_of_token: Vec<i32>,
    parameters: Vec<&'static str>,
    systems: Vec<Option<&'e str>>,
    codes: Vec<Option<&'e str>>,
    shared: Vec<bool>,
    unit_entry: Vec<i32>,
    known_entry: Vec<i32>,
    known_id: Vec<i32>,
    generation: Option<i64>,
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
    /// [`AccessLogError::TooMany`] when the batch holds more entries or
    /// tokens than an `integer` counts.
    pub(super) fn batch<'e>(
        &self,
        entries: &'e [IntakeEntry],
    ) -> Result<Batch<'e>, AccessLogError> {
        let ids = self.ids();
        let mut batch = Batch {
            units: Vec::new(),
            unit_of_token: Vec::new(),
            parameters: Vec::new(),
            systems: Vec::new(),
            codes: Vec::new(),
            shared: Vec::new(),
            unit_entry: Vec::new(),
            known_entry: Vec::new(),
            known_id: Vec::new(),
            generation: ids.generation,
        };
        for (position, entry) in entries.iter().enumerate() {
            let record = number(position.saturating_add(1))?;
            let (shared, own): (Vec<_>, Vec<_>) =
                entry.tokens.iter().partition(|token| token.shared);
            if !shared.is_empty() {
                let key: Vec<TokenKey> = shared.iter().map(|token| key_of(token)).collect();
                if let Some(set) = ids.sets.get(&key) {
                    batch.known_entry.push(record);
                    batch.known_id.push(-set);
                } else {
                    batch.unit(record, Unit::Shared(key), &shared)?;
                }
            }
            for token in own {
                let key = key_of(token);
                if let Some(id) = ids.own.get(&key) {
                    batch.known_entry.push(record);
                    batch.known_id.push(*id);
                } else {
                    batch.unit(record, Unit::Own(key), &[token])?;
                }
            }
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

impl<'e> Batch<'e> {
    /// Adds `unit`, of the `record`th entry, with its `tokens`.
    fn unit(
        &mut self,
        record: i32,
        unit: Unit,
        tokens: &[&'e super::EntryToken],
    ) -> Result<(), AccessLogError> {
        self.units.push(unit);
        let unit = number(self.units.len())?;
        self.unit_entry.push(record);
        for token in tokens {
            self.unit_of_token.push(unit);
            self.parameters.push(token.parameter);
            self.systems.push(token.system.as_deref());
            self.codes.push(token.code.as_deref());
            self.shared.push(token.shared);
        }
        Ok(())
    }

    /// `query` with the batch's tokens bound as `$7` to `$16`, after the six
    /// parameters bound before it, and the batch's units, which
    /// [`KnownTokens::learn`] learns the ids of.
    ///
    /// # Errors
    /// [`AccessLogError::TooMany`] when the batch holds more units than an
    /// `integer` counts.
    pub(super) fn bound<O>(
        self,
        query: Statement<'e, O>,
    ) -> Result<(Statement<'e, O>, Vec<Unit>), AccessLogError> {
        let count = number(self.units.len())?;
        Ok((
            query
                .bind(self.unit_of_token)
                .bind(self.parameters)
                .bind(self.systems)
                .bind(self.codes)
                .bind(self.shared)
                .bind(count)
                .bind(self.unit_entry)
                .bind(self.known_entry)
                .bind(self.known_id)
                .bind(self.generation),
            self.units,
        ))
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
