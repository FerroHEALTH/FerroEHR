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

use sea_query::{
    Asterisk, CaseStatement, Expr, ExprTrait as _, JoinType, PostgresQueryBuilder, Query,
    SelectStatement, UnionType, Value, Values,
};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};

use super::POLICY_REVISION_COL;
use super::expr::{col, hot, iden};
use super::head::head_alias;
use super::{Builder, CellKind, ColumnSpec, DEFINITION_REVISION_COL, PARTY_REVISIONS_COL};
use crate::aql::error::SqlError;
use crate::db::iden::{Node, VersionRow, VoHead};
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

/// Room for the served versions a hoisted wrapper reads in memory.
const HOISTED_TEXT: usize = 2048;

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

/// The facts of a served version the access record reads, in the order the
/// served versions select them: the version row's, then its root archetype.
const FACTS: [&str; 6] = [
    "ehr_id",
    "kind",
    "template_id",
    "origins",
    "creating_system_id",
    "archetype",
];

/// The prefix of the hidden columns that carry the served facts of the
/// version a row's versioned-object root binds ([`Builder::build_held_facts`]).
const HELD_PREFIX: &str = "served_";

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
fn wrap(
    inner: &str,
    values: SqlxValues,
    locators: &[(String, String)],
    keys: &[(String, bool)],
    reads: &Reads<'_>,
) -> Result<(String, SqlxValues), SqlError> {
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
            .saturating_add(HOISTED_TEXT),
    );
    if let Some(versions) = reads.versions {
        let ctes = inner.strip_suffix(HOISTED_TAIL).ok_or_else(|| {
            SqlError::Unsupported("a served statement rendered without its `q`".to_owned())
        })?;
        let served = read_served(&union, versions, reads.roots);
        let _ = write!(
            sql,
            "{ctes}, \"served_s\" AS ({served}) SELECT \"q\".*{selected} FROM \"q\"{tail}"
        );
    } else if !reads.held.is_empty() {
        let served = read_held(locators, reads.held);
        let _ = write!(
            sql,
            "WITH \"q\" AS MATERIALIZED ({inner}), \"served_s\" AS ({served}) \
             SELECT \"q\".*{selected} FROM \"q\"{tail}"
        );
    } else {
        let _ = write!(
            sql,
            "WITH \"q\" AS MATERIALIZED ({inner}), \"served_s\" AS ({served_head}{union}{served_tail}) \
             SELECT \"q\".*{selected} FROM \"q\"{tail}"
        );
    }
    Ok((sql, SqlxValues(Values(bound))))
}

/// The text and values of `statement` after `ctes`; when it selects its
/// served facts (`served`, its locators and sort keys), wrapped by [`wrap`],
/// with the CTEs hoisted beside `q` when the spine reads the version rows of
/// named EHRs once ([`Reads::versions`]), so the served versions read them in
/// memory.
///
/// # Errors
/// [`SqlError::Unsupported`] when the hoisted text lacks its `q`, which the
/// rendering rules out.
pub(super) fn render(
    ctes: Vec<sea_query::CommonTableExpression>,
    statement: SelectStatement,
    served: Option<Served<'_>>,
    reads: &Reads<'_>,
) -> Result<(String, SqlxValues), SqlError> {
    let Some(Served { locators, keys }) = served else {
        return Ok(with(ctes, statement));
    };
    if reads.versions.is_some() {
        let (sql, values) = hoisted(ctes, statement);
        return wrap(&sql, values, locators, keys, reads);
    }
    let (sql, values) = with(ctes, statement);
    let unread = Reads {
        versions: None,
        roots: None,
        held: reads.held,
    };
    wrap(&sql, values, locators, keys, &unread)
}

/// `statement` after `ctes`, rendered.
fn with(
    ctes: Vec<sea_query::CommonTableExpression>,
    statement: SelectStatement,
) -> (String, SqlxValues) {
    if ctes.is_empty() {
        return statement.build_sqlx(PostgresQueryBuilder);
    }
    let mut with = sea_query::WithClause::new();
    for cte in ctes {
        with.cte(cte);
    }
    statement.with(with).build_sqlx(PostgresQueryBuilder)
}

/// What a statement that selects its served facts names of its rows.
#[derive(Debug, Clone, Copy)]
pub(super) struct Served<'a> {
    /// The `(vo_id, sys_version)` column pairs of the versions a row served.
    pub(super) locators: &'a [(String, String)],
    /// The hidden sort keys, each with whether it ascends.
    pub(super) keys: &'a [(String, bool)],
}

/// The CTEs a statement over named EHRs reads once each, which the served
/// versions read again in memory ([`hoisted`]).
#[derive(Debug)]
pub(super) struct Reads<'a> {
    /// The CTE of the version rows the spine reads.
    pub(super) versions: Option<&'a str>,
    /// The CTE of the root node rows the spine joins.
    pub(super) roots: Option<&'a str>,
    /// The prefixes of the hidden columns of `q` that carry the served facts
    /// of the versions its rows bind ([`Builder::build_held_facts`]).
    pub(super) held: &'a [String],
}

/// The main query [`hoisted`] renders after its CTEs, which [`wrap`] replaces.
const HOISTED_TAIL: &str = " SELECT * FROM \"q\"";

/// `statement` as the CTE `q` after `ctes`, rendered as
/// `WITH <ctes>, "q" AS MATERIALIZED (<statement>) SELECT * FROM "q"`, so the
/// served versions [`wrap`] writes after `q` read the CTEs `q` reads.
fn hoisted(
    ctes: Vec<sea_query::CommonTableExpression>,
    statement: SelectStatement,
) -> (String, SqlxValues) {
    let mut with = sea_query::WithClause::new();
    for cte in ctes {
        with.cte(cte);
    }
    let mut q = sea_query::CommonTableExpression::new();
    q.query(statement).table_name("q").materialized(true);
    with.cte(q);
    let mut main = Query::select();
    main.column(Asterisk).from("q");
    main.with(with).build_sqlx(PostgresQueryBuilder)
}

/// The served versions of the locator `union` read from the version rows
/// `versions` the statement already holds, and each root archetype from its
/// root node rows `roots`; a version or root they do not hold is read by key
/// as [`SERVED_VERSIONS`] reads it (#7553).
fn read_served(union: &str, versions: &str, roots: Option<&str>) -> String {
    let root = |n: &str, of: &str| {
        format!(
            "(SELECT COALESCE(n.data->>'archetype_node_id', \
             ext.node_archetype_node_id(n.archetype, n.rm_version)) FROM {n} n \
             WHERE n.vo_id = {of}.vo_id AND n.sys_version = {of}.content_key\
             {})",
            if n == "node" {
                " AND n.tier = 'hot' AND n.num = 0"
            } else {
                ""
            }
        )
    };
    let archetype = match roots {
        Some(roots) => format!(
            "COALESCE({}, {})",
            root(&format!("\"{roots}\""), "c"),
            root("node", "c")
        ),
        None => root("node", "c"),
    };
    let held = [
        "ehr_id",
        "kind",
        "template_id",
        "origins",
        "creating_system_id",
    ]
    .iter()
    .map(|fact| format!("COALESCE(c.{fact}, p.{fact}) AS {fact}"))
    .collect::<Vec<_>>()
    .join(", ");
    format!(
        "SELECT {held}, CASE WHEN c.vo_id IS NULL THEN p.archetype ELSE {archetype} END \
         AS archetype FROM ({union}) AS served_a(vo_id, sys_version) \
         LEFT JOIN \"{versions}\" c ON c.vo_id = served_a.vo_id \
         AND c.sys_version = served_a.sys_version \
         LEFT JOIN LATERAL (SELECT v.ehr_id, v.kind, v.template_id, v.origins, \
         v.creating_system_id, {} AS archetype FROM version v WHERE c.vo_id IS NULL \
         AND v.tier = 'hot' AND v.vo_id = served_a.vo_id \
         AND v.sys_version = served_a.sys_version OFFSET 0) p ON true \
         WHERE c.vo_id IS NOT NULL OR p.ehr_id IS NOT NULL",
        root("node", "v")
    )
}

/// The served versions of the `locators` read from the facts the rows of
/// `q` carry under the column prefixes `held`; a version no row carries is
/// read by key as [`SERVED_VERSIONS`] reads it (#7554). Built with
/// `sea-query` from the builder's aliases and this module's constants.
fn read_held(locators: &[(String, String)], held: &[String]) -> String {
    let column = |table: &str, name: &str| col(table, iden(name));
    let mut pairs: Option<SelectStatement> = None;
    for (vo, sv) in locators {
        let mut pair = Query::select();
        pair.expr_as(column("q", vo), iden("vo_id"))
            .expr_as(column("q", sv), iden("sys_version"))
            .from(iden("q"));
        match pairs.as_mut() {
            Some(first) => {
                first.union(UnionType::Distinct, pair);
            }
            None => pairs = Some(pair),
        }
    }
    let mut rows: Option<SelectStatement> = None;
    for prefix in held {
        let mut row = Query::select();
        for fact in ["vo_id", "sys_version"].iter().chain(FACTS.iter()) {
            row.expr_as(column("q", &format!("{prefix}{fact}")), iden(fact));
        }
        row.from(iden("q"));
        match rows.as_mut() {
            Some(first) => {
                first.union(UnionType::All, row);
            }
            None => rows = Some(row),
        }
    }
    let (Some(pairs), Some(rows)) = (pairs, rows) else {
        return String::new();
    };
    let mut distinct = Query::select();
    distinct
        .distinct()
        .column(Asterisk)
        .from_subquery(rows, iden("served_h"));
    let mut root = Query::select();
    root.expr(Expr::cust(ROOT_ARCHETYPE))
        .from_as(Node::Table, iden("served_n"))
        .and_where(hot("served_n", Node::Tier))
        .and_where(column("served_n", "vo_id").eq(column("served_v", "vo_id")))
        .and_where(column("served_n", "sys_version").eq(column("served_v", "content_key")))
        .and_where(column("served_n", "num").eq(Expr::val(0)));
    let mut by_key = Query::select();
    for fact in FACTS.iter().take(FACTS.len().saturating_sub(1)) {
        by_key.expr(column("served_v", fact));
    }
    by_key
        .expr_as(
            Expr::SubQuery(None, Box::new(root.into())),
            iden("archetype"),
        )
        .from_as(VersionRow::Table, iden("served_v"))
        .and_where(column("served_c", "vo_id").is_null())
        .and_where(hot("served_v", VersionRow::Tier))
        .and_where(column("served_v", "vo_id").eq(column("served_a", "vo_id")))
        .and_where(column("served_v", "sys_version").eq(column("served_a", "sys_version")))
        .offset(0);
    let mut served = Query::select();
    for fact in FACTS {
        served.expr_as(
            CaseStatement::new()
                .case(
                    column("served_c", "vo_id").is_null(),
                    column("served_p", fact),
                )
                .finally(column("served_c", fact)),
            iden(fact),
        );
    }
    served
        .from_subquery(pairs, iden("served_a"))
        .join_subquery(
            JoinType::LeftJoin,
            distinct,
            iden("served_c"),
            column("served_c", "vo_id")
                .eq(column("served_a", "vo_id"))
                .and(column("served_c", "sys_version").eq(column("served_a", "sys_version"))),
        )
        .join_lateral(
            JoinType::LeftJoin,
            by_key,
            iden("served_p"),
            Expr::val(true),
        )
        .and_where(
            column("served_c", "vo_id")
                .is_not_null()
                .or(column("served_p", "ehr_id").is_not_null()),
        );
    served.to_string(PostgresQueryBuilder)
}

/// The root archetype a served version's root node row `n` names.
const ROOT_ARCHETYPE: &str = "COALESCE(\"served_n\".data->>'archetype_node_id', \
     ext.node_archetype_node_id(\"served_n\".archetype, \"served_n\".rm_version))";

impl Builder<'_> {
    /// Appends, after every other column, the served facts of the version
    /// row each versioned-object root binds, as hidden columns, and returns
    /// their prefixes: the served versions then read the facts off `q`
    /// rather than each version again by key (#7554).
    ///
    /// The root archetype is read off the root's node row, or off the head
    /// row of a trunk head whose root the statement does not bind, which
    /// holds the same `archetype_node_id` (#7556). A root that has neither
    /// carries none, and its versions are read by key.
    pub(super) fn build_held_facts(&mut self) -> Vec<String> {
        let groups: Vec<(String, String)> = self
            .group_roots
            .iter()
            .cloned()
            .zip(self.group_vos.iter().cloned())
            .collect();
        let mut held = Vec::with_capacity(groups.len());
        for (i, (root, v)) in groups.iter().enumerate() {
            let archetype = if root != v {
                Expr::cust(format!(
                    "COALESCE(\"{root}\".data->>'archetype_node_id', \
                     ext.node_archetype_node_id(\"{root}\".archetype, \"{root}\".rm_version))"
                ))
            } else if self.reads_trunk_head(v) {
                col(&head_alias(v), VoHead::RootArchetype)
            } else {
                continue;
            };
            let prefix = format!("{HELD_PREFIX}{i}_");
            let columns = [
                ("vo_id", col(v, VersionRow::VoId)),
                ("sys_version", col(v, VersionRow::SysVersion)),
                ("ehr_id", col(v, VersionRow::EhrId)),
                ("kind", col(v, VersionRow::Kind)),
                ("template_id", col(v, VersionRow::TemplateId)),
                ("origins", col(v, VersionRow::Origins)),
                ("creating_system_id", col(v, VersionRow::CreatingSystemId)),
                ("archetype", archetype),
            ];
            for (fact, expr) in columns {
                self.q.expr_as(expr, iden(&format!("{prefix}{fact}")));
            }
            held.push(prefix);
        }
        held
    }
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
