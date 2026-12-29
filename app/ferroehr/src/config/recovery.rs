// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[recovery]`: the journal of withdrawals outside the database.
//!
//! No openEHR spec governs it: our own design (#8361).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The `[recovery]` section; without it no journal is kept, and the server
/// cannot know that its database was restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct RecoveryConfig {
    /// The directory of the journal, which every server process of this
    /// database shares. On the disk the database is on it protects nothing.
    pub journal_dir: PathBuf,
    /// The file of the key the journal is sealed with: 32 random bytes in
    /// base64. It is kept outside the database and outside its backups.
    pub key_file: PathBuf,
    /// How many days the oldest backup of the database is kept. A line of the
    /// journal goes when it is older.
    pub keep_days: std::num::NonZeroU16,
}
