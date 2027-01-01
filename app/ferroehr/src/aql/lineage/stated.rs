// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement texts that name one template or one page size.
//!
//! Such a text is one of many for the same query, and a connection keeps a
//! bounded number of named statements, the least recently used closed first
//! ([`crate::db::pool::STATEMENT_CACHE`]). So only the first [`MOST`] of them run
//! by name; every other runs unnamed, planned for what it states, and closes no
//! statement a connection keeps. No openEHR spec governs this: our own design (#8870).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

/// The most texts of this kind that run by name while one set of definitions
/// stands.
///
/// One of them held about a third of a MiB on a connection, 16 about 5 MiB, and a text
/// past them cost one or two milliseconds of planning a run (#8870).
pub const MOST: usize = 16;

/// The texts that run by name, the first that asked.
#[derive(Debug, Clone, Default)]
pub(super) struct StatedTexts(Arc<Mutex<BTreeSet<Arc<str>>>>);

impl StatedTexts {
    /// Whether `text` runs by name: it already does, or there is room for it.
    pub(super) fn admits(&self, text: &Arc<str>) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.contains(text) {
            return true;
        }
        held.len() < MOST && held.insert(Arc::clone(text))
    }
}
