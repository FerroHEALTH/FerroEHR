// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The QUERY component of the platform crate — the openEHR **Query** service
//! seam behind the ITS-REST Query API, over QUERY/AQL. Our own design.
//!
//! - [`request`] — the normalized execute-call request/outcome pair
//!   (`ADHOC_QUERY_EXECUTE_SPEC` / `STORED_QUERY_EXECUTE_SPEC` +
//!   the execute-call parameters).
//! - `execute` — the query calls on `FerroEhrService` and the
//!   execution orchestration (parse → plan → execute → assemble), paging
//!   composition, `ehr_ids` resolution, and the per-query execution budget.
//!   The AQL *engine* it drives is [`crate::aql`].
//! - `named_ehr` — that the EHRs a request names exist, and what its caller is told of the
//!   whole record of a single one (#8896).
//! - `domain` — the access gates a query of each domain takes: the access
//!   evaluator's on a clinical query, none on a demographic one (#6087).
//! - `budget` — the page, the row ceiling and the time budget of one
//!   execution, shared by every execution path.
//! - `join` — a query that joins a demographic root to its EHR, run as one
//!   statement per pool and joined on the party-to-EHR map (no openEHR spec
//!   governs it — our own design).
//! - `result_set` — `RESULT_SET` / `RESULT_SET_COLUMN` / `RESULT_SET_ROW`
//!   assembly to the ITS-REST `ResultSet` schema + parameter substitution,
//!   isolated in one spec-cited place.
//! - `access_log` — a query over `ACCESS_LOG_ENTRY`, run against the access
//!   log under the log's own access control (no openEHR spec governs it — our
//!   own design, #5131).
//! - `access_log_objects` — which of its entries a representative is shown, by
//!   what the request may read of the objects they name.
//! - [`plan_cache`] — the bounded cache of lowered AQL plans keyed on query
//!   text (no openEHR spec governs it — our own performance design).
//! - [`config`] — the `[record.query]` tuning knobs (no openEHR spec governs
//!   configuration — our own design).

mod access_log;
mod access_log_objects;
mod budget;
pub mod config;
mod domain;
mod execute;
mod join;
mod named_ehr;
pub mod plan_cache;
pub mod result_set;

pub mod request;
mod stale;
mod unread;
