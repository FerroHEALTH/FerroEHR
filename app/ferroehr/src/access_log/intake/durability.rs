// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When an intake statement's commit is durable (`[audit.store]
//! read_durability`).
//!
//! Flushed before it answers, or by the read lane's watch after it
//! (`super::redo`). No specification governs it: our own design.

use crate::db::server_version::FindOrStore;
use crate::system_log::config::ReadDurability;

/// The setting that commits an intake statement asynchronously, set in a
/// common table expression every written row joins, so it holds for its own commit
/// (`PostgreSQL` docs §28.4 Asynchronous Commit, §19.5.1 `synchronous_commit`).
macro_rules! asynchronous {
    () => {
        ", pg_catalog.set_config('synchronous_commit', 'off', true) AS durability"
    };
}

/// [`super::PLAIN`] committed asynchronously: the statement answers once it is
/// committed, and the watch flushes it after (`[audit.store] read_durability
/// = "after_answer"`).
pub const PLAIN_ASYNC: &str = intake_statement!(tokens_19!(), asynchronous!());

/// [`super::PLAIN_18`] committed asynchronously, as [`PLAIN_ASYNC`].
pub const PLAIN_18_ASYNC: &str = intake_statement!(tokens_18!(), asynchronous!());

/// The intake statement of a server that stores tokens as `find` says,
/// committed as `durability` sets.
#[must_use]
pub fn statement(find: FindOrStore, durability: ReadDurability) -> &'static str {
    match (find, durability) {
        (FindOrStore::DoSelect, ReadDurability::BeforeAnswer) => super::PLAIN,
        (FindOrStore::DoSelect, ReadDurability::AfterAnswer) => PLAIN_ASYNC,
        (FindOrStore::InsertThenRead, ReadDurability::BeforeAnswer) => super::PLAIN_18,
        (FindOrStore::InsertThenRead, ReadDurability::AfterAnswer) => PLAIN_18_ASYNC,
    }
}
