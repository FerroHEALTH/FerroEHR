// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Integration tests for `ferroehr-server` — the wiring binary's testable
//! library half (`src/lib.rs` behind a thin `main.rs`, the Rust Book ch12.3
//! shape, because a bin-only crate cannot be imported from `tests/`).
//!
//! Only the seams that need no listener or network run here:
//! [`build_authz`](ferroehr_server::build_authz), [`Cli`](ferroehr_server::Cli)
//! parsing, the command line of the operator's acts, the extension each `ferroehr definitions load` file is read by,
//! [`run`](ferroehr_server::process::run) and
//! [`main`](ferroehr_server::process::main), and the `[privacy]` policy the run
//! path compiles out of the shipped defaults. The book's blocks for a first
//! administrator are read by the built `ferroehr config check`. The start beside a journal
//! of withdrawals has a database.

mod authz_wiring;
mod book_configuration;
mod cli_reference;
mod definitions;
mod exit_status;
mod held_start;
mod operator_commands;
mod recovery;
mod wiring;
