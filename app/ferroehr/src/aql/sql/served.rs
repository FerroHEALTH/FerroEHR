// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facts of the versions a statement served, selected in that statement
//! for the access record (EHDS Annex II 3.2(c) and (e), #6839).
//!
//! A statement whose rows name versions is wrapped:
//! `WITH "q" AS MATERIALIZED (<statement>), "served_s" AS (<served versions>)
//! SELECT "q".*, CASE WHEN row_number() OVER (ORDER BY <keys>) = 1 THEN <fact>
//! END, … FROM "q" ORDER BY <keys>`, its text written here around the
//! statement `sea-query` rendered. The statement keeps its own `ORDER BY`, `LIMIT`
//! and `OFFSET`, so its plan is the one it had; the wrapper sorts only the
//! served page again, by the hidden key columns ([`super::ORDER_KEY_PREFIX`]).
//! No openEHR spec governs the SQL: our own design.

use std::borrow::Cow;
use std::fmt::Write as _;

use sea_query::{Value, Values};
use sea_query_sqlx::SqlxValues;

use super::POLICY_REVISION_COL;
use super::{CellKind, ColumnSpec, DEFINITION_REVISION_COL, PARTY_REVISIONS_COL};
use crate::storage::access_projection;
use crate::storage::sql_text::SqlText;
use crate::storage::version_repo::served::{
    SERVED_CONTENT_COL, SERVED_ORIGINS_COL, SERVED_TOTAL_COL,
};

/// Every served version's origins as one flat array, expanded by one call: an
/// expansion per served version is estimated at a hundred rows a version
/// (PostgreSQL 18, "CREATE FUNCTION", `ROWS`), where one call is estimated
/// at a hundred in all (#7554).
macro_rules! served_origins {
    () => {
        "jsonb_array_elements_text(JSON_QUERY((SELECT \
         jsonb_agg(coalesce(s.origins, jsonb_build_array(s.creating_system_id))) \
         FROM \"served_s\" s), '$[*][*]' WITH UNCONDITIONAL ARRAY WRAPPER)) AS o(origin)"
    };
}

/// Room for the fact columns the wrapper selects.
const SELECTED_TEXT: usize = 4096;

/// The true distinct count of the served origins.
const TOTAL: &str = concat!(
    "(SELECT count(DISTINCT o.origin) FROM ",
    served_origins!(),
    ")"
);

/// The served origins, sorted and capped at the record cap.
const ORIGINS: &str = concat!(
    "(SELECT coalesce(jsonb_agg(x.origin ORDER BY x.origin), '[]'::jsonb) \
     FROM (SELECT DISTINCT o.origin FROM ",
    served_origins!(),
    " ORDER BY o.origin LIMIT 32) x)"
);

// NOTE: EHDS Annex II 3.2(e), the literal cap in `ORIGINS` is the record cap.
const _: () = assert!(
    crate::versioning::origins::RECORD_CAP == 32,
    "the literal origin cap of the served facts is the record cap"
);

/// The distinct `(EHR, kind, template id, root archetype id)` tuples of the
/// served versions, sorted.
const CONTENT: &str = "(SELECT coalesce(jsonb_agg(jsonb_build_array(c.ehr_id, c.kind, \
     c.template_id, c.archetype) ORDER BY c.ehr_id, c.kind, c.template_id, c.archetype), \
     '[]'::jsonb) FROM (SELECT DISTINCT s.ehr_id, s.kind, s.template_id, s.archetype \
     FROM \"served_s\" s) c)";

/// The policy revision in force at the statement's snapshot.
const POLICY: &str = "(SELECT rr.policy FROM request_revisions rr)";
/// The definition revision beside [`POLICY`].
const DEFINITIONS: &str = "(SELECT rr.definitions FROM request_revisions rr)";
/// The party store's revisions through the door, before and after the
/// placeholder of the held snapshot.
const PARTY_THROUGH_DOOR: [&str; 2] = [
    "(SELECT ROW(pr.grants, pr.facts_behind, pr.bindings) FROM party_door.party_revisions(",
    "::pg_snapshot) pr)",
];
/// The party store's revisions read on the party pool, before and after the
/// placeholder of the held snapshot.
const PARTY_HERE: [&str; 2] = [
    "(SELECT ROW(party.binding_grant_newest(), party.facts_behind(",
    "::pg_snapshot), party.binding_newest()))",
];
/// The policy and definition revisions through the clinical door.
const POLICY_THROUGH_DOOR: &str =
    "(SELECT ROW(cr.policy, cr.definitions) FROM clinical_door.policy_revisions() cr)";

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

/// One row per distinct version the locator pairs of `q` name, with what
/// the access record reads of it: each read by key, the version behind an
/// `OFFSET 0` fence and its root node as a correlated subquery, and from the
/// hot tier alone, which is the only tier the statement serves; written
/// before and after the union of the locator pairs.
const SERVED_VERSIONS: [&str; 2] = [
    "SELECT served_v.* FROM (",
    ") AS served_a(vo_id, sys_version), \
     LATERAL (SELECT v.ehr_id, v.kind, v.template_id, v.origins, v.creating_system_id, \
     (SELECT COALESCE(n.data->>'archetype_node_id', \
     ext.node_archetype_node_id(n.archetype, n.rm_version)) FROM node n \
     WHERE n.tier = 'hot' AND n.vo_id = v.vo_id AND n.sys_version = v.content_key \
     AND n.num = 0) AS archetype \
     FROM version v WHERE v.tier = 'hot' AND v.vo_id = served_a.vo_id \
     AND v.sys_version = served_a.sys_version OFFSET 0) served_v",
];

/// `inner`, the rendered statement with its `values`, wrapped as `q`,
/// selecting the facts of the versions `locators` name on its first served
/// row in the order of `keys`, each a hidden key column and whether it
/// ascends; the held snapshot of a ride is bound after `values`.
///
/// The ride and the clinical door are read from the running request, as
/// every statement that reads the revisions does
/// (`party_binding::request::reads_door`,
/// `policy_register::observed::reads_clinical_door`). Every piece written
/// into the text is the statement `sea-query` rendered, an alias the builder
/// generated or a constant of this module: no request text reaches it.
pub(super) fn wrap(
    inner: &str,
    values: SqlxValues,
    locators: &[(String, String)],
    keys: &[(String, bool)],
) -> (String, SqlxValues) {
    let mut bound: Vec<Value> = values.0.0;
    let held = bound.len().saturating_add(1);
    let union = match locators {
        [(vo, sv)] => format!("SELECT q.\"{vo}\", q.\"{sv}\" FROM q"),
        _ => locators
            .iter()
            .map(|(vo, sv)| format!("SELECT q.\"{vo}\", q.\"{sv}\" FROM q"))
            .collect::<Vec<_>>()
            .join(" UNION "),
    };
    // NOTE: QUERY master03 §ORDER BY, no specification governs the tie order: our own design;
    // the served rows are fixed inside `q` and every fact aggregate sorts.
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
    // NOTE: our own design (#7553), each text is written into one buffer sized for it.
    let mut selected = String::with_capacity(SELECTED_TEXT);
    for (alias, fact) in facts(held) {
        let _ = write!(
            selected,
            ", CASE WHEN row_number() OVER ({window}) = 1 THEN {fact} END AS \"{alias}\""
        );
    }
    if crate::party_binding::request::reads_door() {
        bound.push(super::shape::held_snapshot());
    }
    let tail = if order.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {order}")
    };
    let [served_head, served_tail] = SERVED_VERSIONS;
    let mut sql = String::with_capacity(
        [inner, served_head, &union, served_tail, &selected, &tail]
            .iter()
            .map(|piece| piece.len())
            .sum::<usize>()
            .saturating_add(64),
    );
    let _ = write!(
        sql,
        "WITH \"q\" AS MATERIALIZED ({inner}), \"served_s\" AS ({served_head}{union}{served_tail}) \
         SELECT \"q\".*{selected} FROM \"q\"{tail}"
    );
    (sql, SqlxValues(Values(bound)))
}

/// The facts the first served row carries, by column: the revisions, read
/// as `read_served` read them, then the origins and the content, a ride's
/// held snapshot at `$held`.
fn facts(held: usize) -> Vec<(&'static str, Cow<'static, str>)> {
    let ride = crate::party_binding::request::reads_door();
    let through = crate::policy_register::observed::reads_clinical_door();
    let at_held = |[head, tail]: [&'static str; 2]| {
        let mut sql = SqlText::with_capacity(head.len() + tail.len() + 8);
        sql.push(head).param(held).push(tail);
        Cow::Owned(sql.finish())
    };
    let mut facts = Vec::with_capacity(7);
    match (ride, through) {
        (true, false) => facts.push((PARTY_REVISIONS_COL, at_held(PARTY_THROUGH_DOOR))),
        (true, true) => facts.push((PARTY_REVISIONS_COL, at_held(PARTY_HERE))),
        (false, _) => {}
    }
    if through {
        facts.push((
            access_projection::POLICY_REVISIONS,
            Cow::Borrowed(POLICY_THROUGH_DOOR),
        ));
    }
    facts.extend([
        (SERVED_TOTAL_COL, Cow::Borrowed(TOTAL)),
        (POLICY_REVISION_COL, Cow::Borrowed(POLICY)),
        (DEFINITION_REVISION_COL, Cow::Borrowed(DEFINITIONS)),
        (SERVED_ORIGINS_COL, Cow::Borrowed(ORIGINS)),
        (SERVED_CONTENT_COL, Cow::Borrowed(CONTENT)),
    ]);
    facts
}
