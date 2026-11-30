// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facts of the versions a statement served, selected in that statement
//! for the access record (EHDS Annex II 3.2(c) and (e), #6839).
//!
//! A statement whose rows name versions is wrapped:
//! `WITH q AS MATERIALIZED (<statement>), <facts> SELECT q.*, <facts on the
//! first row> FROM q WINDOW w AS (ORDER BY <keys>) ORDER BY <keys>`. The
//! statement keeps its own `ORDER BY`, `LIMIT` and `OFFSET`, so its plan is
//! the one it had; the wrapper sorts only the served page again, by the
//! hidden key columns ([`super::ORDER_KEY_PREFIX`]). No openEHR spec governs
//! the SQL: our own design.

use std::fmt::Write as _;

use sea_query::{Value, Values};
use sea_query_sqlx::SqlxValues;

use super::{CellKind, ColumnSpec};
use crate::storage::version_repo::served::facts_sql;

/// The `(vo_id, sys_version)` column pairs that name the versions a row
/// served: the hidden version locators, then the first two locator columns
/// of each whole-object cell.
pub(super) fn locators(
    version_cols: &[(String, String)],
    columns: &[ColumnSpec],
) -> Vec<(String, String)> {
    let whole = columns
        .iter()
        .filter(|spec| spec.kind == CellKind::WholeObject)
        .filter_map(|spec| match spec.sql_cols.as_slice() {
            [vo, sv, ..] => Some((vo.clone(), sv.clone())),
            _ => None,
        });
    version_cols.iter().cloned().chain(whole).collect()
}

/// `inner` wrapped as `q`, selecting the facts of the versions `locators`
/// name on its first served row in the order of `keys`, each a hidden key
/// column and whether it ascends; `values` gains the held snapshot of a ride.
pub(super) fn wrap(
    inner: &str,
    values: SqlxValues,
    locators: &[(String, String)],
    keys: &[(String, bool)],
) -> (String, SqlxValues) {
    let pairs: Vec<(&str, &str)> = locators
        .iter()
        .map(|(vo, sv)| (vo.as_str(), sv.as_str()))
        .collect();
    let mut bound: Vec<Value> = values.0.0;
    let facts = facts_sql(
        &pairs,
        crate::versioning::origins::RECORD_CAP,
        bound.len().saturating_add(1),
    );
    if facts.binds_held {
        bound.push(super::shape::held_snapshot());
    }
    // NOTE: QUERY master03 §ORDER BY, no specification governs the tie order: our own design;
    // the served rows are fixed inside `q` and both fact aggregates sort.
    let order = keys
        .iter()
        .map(|(key, ascending)| format!("q.\"{key}\" {}", if *ascending { "ASC" } else { "DESC" }))
        .collect::<Vec<_>>()
        .join(", ");
    let window = if order.is_empty() {
        String::new()
    } else {
        format!("ORDER BY {order}")
    };
    let mut selected = String::new();
    for column in facts.columns {
        // Writing to a `String` cannot fail.
        let _ = write!(
            selected,
            ", CASE WHEN row_number() OVER w = 1 \
             THEN (SELECT f.\"{column}\" FROM served_f f) END AS \"{column}\""
        );
    }
    let sql = format!(
        "WITH q AS MATERIALIZED ({inner}), {ctes} SELECT q.*{selected} FROM q \
         WINDOW w AS ({window}){tail}",
        ctes = facts.ctes,
        tail = if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {order}")
        },
    );
    (sql, SqlxValues(Values(bound)))
}
