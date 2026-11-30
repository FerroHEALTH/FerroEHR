// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facts of the versions a statement served, selected in that statement
//! for the access record (EHDS Annex II 3.2(c) and (e), #6839).
//!
//! A statement whose rows name versions is wrapped:
//! `WITH "q" AS MATERIALIZED (<statement>), "served_s" AS (<served versions>)
//! SELECT "q".*, CASE WHEN row_number() OVER (ORDER BY <keys>) = 1 THEN <fact>
//! END, … FROM "q" ORDER BY <keys>`. The statement keeps its own `ORDER BY`, `LIMIT`
//! and `OFFSET`, so its plan is the one it had; the wrapper sorts only the
//! served page again, by the hidden key columns ([`super::ORDER_KEY_PREFIX`]).
//! No openEHR spec governs the SQL: our own design.

use sea_query::{
    Alias, Asterisk, CommonTableExpression, Expr, ExprTrait, JoinType, Order, Query,
    SelectStatement, UnionType, WithClause,
};

use super::POLICY_REVISION_COL;
use super::expr::hot_of;
use super::{CellKind, ColumnSpec, DEFINITION_REVISION_COL, PARTY_REVISIONS_COL};
use crate::db::iden::{Node, VersionRow};
use crate::storage::access_projection::POLICY_REVISIONS as POLICY_REVISIONS_COL;
use crate::storage::version_repo::served::{
    SERVED_CONTENT_COL, SERVED_ORIGINS_COL, SERVED_TOTAL_COL,
};

/// The name of the wrapped statement.
const QUERY: &str = "q";
/// The served versions' facts, one row per distinct served version.
const SERVED: &str = "served_s";
/// The alias of the served locator pairs.
const LOCATOR: &str = "served_a";
/// The alias of a served version row.
const VERSION: &str = "served_v";
/// The alias of a served version's root node.
const ROOT: &str = "served_n";
/// The column of a served version's root archetype id.
const ARCHETYPE: &str = "archetype";

/// The true distinct count of the served origins.
const TOTAL: &str = "(SELECT count(DISTINCT o.origin) FROM \"served_s\" s, \
     jsonb_array_elements_text(coalesce(s.origins, jsonb_build_array(s.creating_system_id))) \
     AS o(origin))";

/// The served origins, sorted and capped at the record cap, written as a
/// literal: a template with a bound value would be tokenized on every build.
const ORIGINS: &str = "(SELECT coalesce(jsonb_agg(x.origin ORDER BY x.origin), '[]'::jsonb) \
     FROM (SELECT DISTINCT o.origin FROM \"served_s\" s, \
     jsonb_array_elements_text(coalesce(s.origins, jsonb_build_array(s.creating_system_id))) \
     AS o(origin) ORDER BY o.origin LIMIT 32) x)";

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
/// The party store's revisions through the door, the held snapshot at `$1`.
const PARTY_THROUGH_DOOR: &str = "(SELECT ROW(pr.grants, pr.facts_behind, pr.bindings) \
     FROM party_door.party_revisions($1::pg_snapshot) pr)";
/// The party store's revisions read on the party pool, the held snapshot at
/// `$1`.
const PARTY_HERE: &str = "(SELECT ROW(r.revision, party.facts_behind($1::pg_snapshot), \
     r.binding_revision) FROM party.binding_grant_revision r)";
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

/// `inner` wrapped as `q` beside the CTE `census`, selecting the facts of
/// the versions `locators` name on its first served row in the order of
/// `keys`, each a hidden key column and whether it ascends.
///
/// The ride and the clinical door are read from the running request, as
/// every statement that reads the revisions does
/// (`party_binding::request::reads_door`,
/// `policy_register::observed::reads_clinical_door`).
pub(super) fn wrap(
    inner: SelectStatement,
    census: Option<CommonTableExpression>,
    locators: &[(String, String)],
    keys: &[(String, bool)],
) -> sea_query::WithQuery {
    let mut with = WithClause::new();
    if let Some(census) = census {
        with.cte(census);
    }
    let mut query = CommonTableExpression::new();
    query.query(inner).table_name(QUERY).materialized(true);
    with.cte(query);
    let mut served = CommonTableExpression::new();
    served.query(served_versions(locators)).table_name(SERVED);
    with.cte(served);

    // NOTE: QUERY master03 §ORDER BY, no specification governs the tie order: our own design;
    // the served rows are fixed inside `q` and every fact aggregate sorts.
    let mut outer = Query::select();
    outer.column((QUERY, Asterisk));
    let first = first_served_row(keys);
    for (alias, fact) in facts() {
        outer.expr_as(Expr::case(first.clone(), fact), alias);
    }
    outer.from(QUERY);
    for (key, ascending) in keys {
        let order = if *ascending { Order::Asc } else { Order::Desc };
        outer.order_by((QUERY, Alias::new(key.as_str())), order);
    }
    outer.with(with)
}

/// The condition that holds on the first row of `q` in the order of `keys`:
/// its `row_number()` over them, which the statement's own `ORDER BY`
/// shares, so PostgreSQL sorts the page once.
///
/// A named `WINDOW` would read shorter, but `sea-query` writes that clause
/// after `ORDER BY`, where PostgreSQL refuses it.
fn first_served_row(keys: &[(String, bool)]) -> Expr {
    let window = keys
        .iter()
        .map(|(key, ascending)| {
            let key = Expr::col((QUERY, Alias::new(key.as_str())));
            if *ascending {
                Expr::cust_with_exprs("$1 ASC", [key])
            } else {
                Expr::cust_with_exprs("$1 DESC", [key])
            }
        })
        .reduce(|keys, key| Expr::cust_with_exprs("$1, $2", [keys, key]));
    let row = match window {
        Some(order) => Expr::cust_with_exprs("row_number() OVER (ORDER BY $1)", [order]),
        None => Expr::cust("row_number() OVER ()"),
    };
    row.eq(Expr::cust("1"))
}

/// One row per distinct version the locator pairs of `q` name, with what
/// the access record reads of it: each read by key, the version behind an
/// `OFFSET 0` fence and its root node as a correlated subquery, and from the
/// hot tier alone, which is the only tier the statement serves.
fn served_versions(locators: &[(String, String)]) -> SelectStatement {
    let pair = |(vo, sv): &(String, String)| {
        let mut select = Query::select();
        select
            .expr_as(Expr::col((QUERY, Alias::new(vo.as_str()))), "vo_id")
            .expr_as(Expr::col((QUERY, Alias::new(sv.as_str()))), "sys_version")
            .from(QUERY);
        select
    };
    let mut pairs = locators.iter().map(pair);
    let mut union = pairs.next().unwrap_or_else(Query::select);
    for next in pairs {
        union.union(UnionType::Distinct, next);
    }

    let mut root = Query::select();
    root.expr(Expr::cust_with_exprs(
        "COALESCE($1->>'archetype_node_id', ext.node_archetype_node_id($2, $3))",
        [
            Expr::col((ROOT, Node::Data)),
            Expr::col((ROOT, Node::Archetype)),
            Expr::col((ROOT, Node::RmVersion)),
        ],
    ))
    .from_as(Node::Table, ROOT)
    .and_where(hot_of(ROOT, Node::Tier))
    .and_where(Expr::col((ROOT, Node::VoId)).eq(Expr::col((VERSION, VersionRow::VoId))))
    .and_where(Expr::col((ROOT, Node::SysVersion)).eq(Expr::col((VERSION, VersionRow::ContentKey))))
    .and_where(Expr::col((ROOT, Node::Num)).eq(Expr::cust("0")));

    let mut version = Query::select();
    version
        .column((VERSION, VersionRow::EhrId))
        .column((VERSION, VersionRow::Kind))
        .column((VERSION, VersionRow::TemplateId))
        .column((VERSION, VersionRow::Origins))
        .column((VERSION, VersionRow::CreatingSystemId))
        .expr_as(Expr::SubQuery(None, Box::new(root.into())), ARCHETYPE)
        .from_as(VersionRow::Table, VERSION)
        .and_where(hot_of(VERSION, VersionRow::Tier))
        .and_where(Expr::col((VERSION, VersionRow::VoId)).eq(Expr::col((LOCATOR, "vo_id"))))
        .and_where(
            Expr::col((VERSION, VersionRow::SysVersion)).eq(Expr::col((LOCATOR, "sys_version"))),
        )
        .offset(0);

    let mut served = Query::select();
    served
        .column((VERSION, Asterisk))
        .from_subquery(union, LOCATOR)
        .join_lateral(JoinType::InnerJoin, version, VERSION, Expr::cust("TRUE"));
    served
}

/// The facts the first served row carries, by column: the revisions, read
/// as `read_served` read them, then the origins and the content.
fn facts() -> Vec<(&'static str, Expr)> {
    let ride = crate::party_binding::request::reads_door();
    let through = crate::policy_register::observed::reads_clinical_door();
    let held = || [super::shape::held_snapshot()];
    let mut facts = Vec::with_capacity(7);
    match (ride, through) {
        (true, false) => facts.push((
            PARTY_REVISIONS_COL,
            Expr::cust_with_values(PARTY_THROUGH_DOOR, held()),
        )),
        (true, true) => facts.push((
            PARTY_REVISIONS_COL,
            Expr::cust_with_values(PARTY_HERE, held()),
        )),
        (false, _) => {}
    }
    if through {
        facts.push((POLICY_REVISIONS_COL, Expr::cust(POLICY_THROUGH_DOOR)));
    }
    facts.extend([
        (SERVED_TOTAL_COL, Expr::cust(TOTAL)),
        (POLICY_REVISION_COL, Expr::cust(POLICY)),
        (DEFINITION_REVISION_COL, Expr::cust(DEFINITIONS)),
        (SERVED_ORIGINS_COL, Expr::cust(ORIGINS)),
        (SERVED_CONTENT_COL, Expr::cust(CONTENT)),
    ]);
    facts
}
