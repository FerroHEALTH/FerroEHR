// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ids of the search tokens the intake resolved, which a later statement
//! sends in place of the tokens' text (#7552).
//!
//! A statement resolves units: an entry's shared tokens, which name one
//! shared set, and each of its other tokens alone, so every resolved unit
//! maps to one id. A shared set is never deleted. A token is deleted by
//! retention once no record names it (`audit.release_search_tokens`), whose
//! deletion first takes the exclusive hold on the tokens and moves the token
//! epoch (#7721), which a restored store moves too
//! (`crate::search_token_epoch`, #8571), so a statement that names ids
//! learned under another epoch, read under its shared hold, is refused and
//! sent again with the tokens' text. Beside the ids stand the codings the
//! writers learned the store holds ([`super::lean`]). No specification governs
//! it: our own design.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::IntakeEntry;
use crate::access_log::store::AccessLogError;

/// The intake statement as its parameters are bound.
type Statement<'e, O> = sqlx::query::QueryAs<'e, sqlx::Postgres, O, sqlx::postgres::PgArguments>;

/// A token as the store keys it: its parameter, system and code, with
/// whether it is shared, which its parameter decides.
type TokenKey = super::EntryToken;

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
    codings: super::lean::Codings,
}

/// The search token ids and the codings the gathered writers learned the
/// store holds.
#[derive(Debug, Default)]
pub struct KnownTokens {
    ids: Mutex<Ids>,
}

/// One statement's search tokens: the units it resolves from their text,
/// six texts a token (its entry's 1-based position, its unit, parameter,
/// system, code and whether it is shared) in one array, and the ids each
/// entry names directly, as the text of an `integer[]`.
#[derive(Debug)]
pub(super) struct Batch {
    units: Vec<Unit>,
    texts: Vec<Option<String>>,
    generation: Option<i64>,
    /// The ids each entry names directly, in entry order.
    pub(super) known: Vec<Option<String>>,
    /// Whether every token goes by its id and every coding is known stored.
    pub(super) settled: bool,
}

impl KnownTokens {
    /// The guard of the ids, recovered from a poisoned lock, which leaves the
    /// maps whole: each change is one insert or a clear.
    fn ids(&self) -> MutexGuard<'_, Ids> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether anything is known, so a refused statement may have named what
    /// the store no longer holds.
    pub(super) fn held(&self) -> bool {
        let ids = self.ids();
        !ids.own.is_empty() || !ids.sets.is_empty() || !ids.codings.is_empty()
    }

    /// Forgets every id and coding.
    pub(super) fn forget(&self) {
        *self.ids() = Ids::default();
    }

    /// The search tokens of `entries` as one statement sends them.
    ///
    /// # Errors
    /// [`AccessLogError::TooMany`] when the batch holds more entries or
    /// units than an `integer` counts.
    pub(super) fn batch(&self, entries: &[IntakeEntry]) -> Result<Batch, AccessLogError> {
        let ids = self.ids();
        let mut batch = Batch {
            units: Vec::new(),
            texts: Vec::new(),
            generation: ids.generation,
            known: Vec::with_capacity(entries.len()),
            settled: false,
        };
        for (position, entry) in entries.iter().enumerate() {
            let record =
                i32::try_from(position.saturating_add(1)).map_err(AccessLogError::TooMany)?;
            let known = Self::named(&ids, record, &entry.tokens, &mut batch)?;
            batch.known.push(known);
        }
        // NOTE: our own design (#7667), a member's tokens are a record of their own, numbered
        // after every entry of the batch, so `known` names the entries' ids first.
        let mut record = entries.len();
        for member in entries.iter().flat_map(|entry| &entry.members) {
            record = record.saturating_add(1);
            let number = i32::try_from(record).map_err(AccessLogError::TooMany)?;
            let known = Self::named(&ids, number, &member.tokens, &mut batch)?;
            batch.known.push(known);
        }
        batch.settled = batch.units.is_empty()
            && entries
                .iter()
                .all(|entry| ids.codings.holds(&entry.coding()));
        Ok(batch)
    }

    /// The ids `ids` knows of `tokens`, the tokens of the record at `record`,
    /// as the text of an `integer[]`, with each unit it does not know added
    /// to `batch`.
    fn named(
        ids: &Ids,
        record: i32,
        tokens: &[super::EntryToken],
        batch: &mut Batch,
    ) -> Result<Option<String>, AccessLogError> {
        let mut known = String::new();
        let mut name = |id: i32| {
            if known.is_empty() {
                // NOTE: no specification governs this: our own design; room for a set and a
                // few token ids, so naming an entry's known ids rarely grows the text.
                known.reserve(64);
            }
            known.push(if known.is_empty() { '{' } else { ',' });
            // NOTE: writing to a String cannot fail
            // (<https://doc.rust-lang.org/std/fmt/trait.Write.html#impl-Write-for-String>).
            let _written = std::fmt::Write::write_fmt(&mut known, format_args!("{id}"));
        };
        let (shared, own) = tokens.split_at(tokens.partition_point(|token| token.shared));
        if !shared.is_empty() {
            if let Some(set) = ids.sets.get(shared) {
                name(-set);
            } else {
                batch.unit(record, Unit::Shared(shared.to_vec()))?;
            }
        }
        for token in own {
            if let Some(id) = ids.own.get(token) {
                name(*id);
            } else {
                batch.unit(record, Unit::Own(token.clone()))?;
            }
        }
        Ok((!known.is_empty()).then(|| {
            known.push('}');
            known
        }))
    }

    /// Whether the coding of `entry` is known stored.
    pub(super) fn holds_coding(&self, entry: &IntakeEntry) -> bool {
        self.ids().codings.holds(&entry.coding())
    }

    /// Learns `codings`, which a committed statement stored or found.
    pub(super) fn learn_codings<'e>(
        &self,
        codings: impl IntoIterator<Item = super::lean::Coding<'e>>,
    ) {
        let mut ids = self.ids();
        for coding in codings {
            ids.codings.learn(&coding);
        }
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
                codings: std::mem::take(&mut ids.codings),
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

impl Batch {
    /// Adds `unit` of the entry at `record`, with its tokens.
    fn unit(&mut self, record: i32, unit: Unit) -> Result<(), AccessLogError> {
        let number = i32::try_from(self.units.len().saturating_add(1))
            .map_err(AccessLogError::TooMany)?
            .to_string();
        let tokens = match &unit {
            Unit::Shared(tokens) => tokens.as_slice(),
            Unit::Own(token) => std::slice::from_ref(token),
        };
        for token in tokens {
            self.texts.extend([
                Some(record.to_string()),
                Some(number.clone()),
                Some(token.parameter.to_owned()),
                token.system.as_deref().map(str::to_owned),
                token.code.as_deref().map(str::to_owned),
                Some(token.shared.to_string()),
            ]);
        }
        self.units.push(unit);
        Ok(())
    }

    /// `query` with the tokens bound as `$7` and the token generation the
    /// batch's ids were learned in as `$8`, and the batch's units, which
    /// [`KnownTokens::learn`] learns the ids of.
    pub(super) fn bound<O>(self, query: Statement<'_, O>) -> (Statement<'_, O>, Vec<Unit>) {
        (query.bind(self.texts).bind(self.generation), self.units)
    }

    /// The tokens' texts and the generation the batch's ids were learned in,
    /// as `$7` and `$8` bind them, and the batch's units.
    pub(super) fn values(self) -> (Vec<Option<String>>, Option<i64>, Vec<Unit>) {
        (self.texts, self.generation, self.units)
    }
}
