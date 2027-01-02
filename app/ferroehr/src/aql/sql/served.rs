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

use sea_query::{Asterisk, Expr, PostgresQueryBuilder, Query, Value, Values};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};

use super::POLICY_REVISION_COL;
use super::expr::{call, col, derived_col, iden};
use super::head::head_alias;
use super::own_numbers::{Numbered, Written};
use super::{Builder, CellKind, ColumnSpec, DEFINITION_REVISION_COL, PARTY_REVISIONS_COL};
use crate::aql::error::SqlError;
use crate::db::iden::{VersionRow, VoHead};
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
    "(SELECT ROW(cr.policy, cr.definitions) FROM clinical_door.policy_revisions cr)";

/// The columns of a row that name versions it served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Locator {
    /// One version: its `vo_id` and its `sys_version`.
    One(String, String),
    /// Every version a [`CellKind::DistinctObject`] stands for: the array of their
    /// `vo_id` and, in the same order, of their `sys_version` ([`folded`]).
    All(String, String),
}

impl Locator {
    /// The versions this names in the rows of `q`. The two arrays of a pair are of one
    /// length, and one `SELECT` list expands them together (PostgreSQL 18 §36.5.9).
    fn select(&self) -> String {
        match self {
            Self::One(vo, sv) => format!("SELECT q.\"{vo}\", q.\"{sv}\" FROM q"),
            Self::All(vo, sv) => Query::select()
                .distinct()
                .expr(call("unnest", vec![derived_col("q", vo)]))
                .expr(call("unnest", vec![derived_col("q", sv)]))
                .from("q")
                .to_string(PostgresQueryBuilder),
        }
    }
}

/// The hidden column that holds the values of the locator column `place` in every
/// row a `DISTINCT` folded into one.
pub(super) fn folded(place: &str) -> String {
    format!("{place}_all")
}

/// The columns that name the versions a row served: the hidden version locators
/// `version_cols`, those of each whole object, then those of the values beside one
/// (`beside`), which a `DISTINCT` folds.
fn locators(
    version_cols: &[(String, String)],
    columns: &[ColumnSpec],
    beside: &[(String, String)],
) -> Vec<Locator> {
    let whole = columns
        .iter()
        .filter_map(|spec| match (&spec.kind, spec.sql_cols.as_slice()) {
            (CellKind::WholeObject, [vo, sv, ..]) => Some(Locator::One(vo.clone(), sv.clone())),
            (CellKind::DistinctObject, [vo, sv, ..]) => Some(Locator::All(folded(vo), folded(sv))),
            _ => None,
        });
    version_cols
        .iter()
        .map(|(vo, sv)| Locator::One(vo.clone(), sv.clone()))
        .chain(whole)
        .chain(
            beside
                .iter()
                .map(|(vo, sv)| Locator::All(folded(vo), folded(sv))),
        )
        .collect()
}

impl Builder<'_> {
    /// [`locators`] of the statement, and the columns of the values beside a whole object
    /// among them ([`Self::versions_beside_objects`]).
    pub(super) fn locators(
        &mut self,
        version_cols: &[(String, String)],
        columns: &[ColumnSpec],
    ) -> (Vec<Locator>, Vec<(String, String)>) {
        let beside = self.versions_beside_objects(columns);
        (locators(version_cols, columns, &beside), beside)
    }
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

/// The served versions of the locator pairs of `q`, read from the facts its
/// rows carry ([`HELD`]) where they hold the version, and otherwise as
/// [`SERVED_VERSIONS`] reads it, by key (#7554); written before and after the
/// union of the locator pairs.
const HELD_VERSIONS: [&str; 2] = [
    "SELECT CASE WHEN c.vo_id IS NULL THEN p.ehr_id ELSE c.ehr_id END AS ehr_id, \
     CASE WHEN c.vo_id IS NULL THEN p.kind ELSE c.kind END AS kind, \
     CASE WHEN c.vo_id IS NULL THEN p.template_id ELSE c.template_id END AS template_id, \
     CASE WHEN c.vo_id IS NULL THEN p.origins ELSE c.origins END AS origins, \
     CASE WHEN c.vo_id IS NULL THEN p.creating_system_id ELSE c.creating_system_id END \
     AS creating_system_id, \
     CASE WHEN c.vo_id IS NULL THEN p.archetype ELSE c.archetype END AS archetype FROM (",
    ") AS served_a(vo_id, sys_version) \
     LEFT JOIN (SELECT DISTINCT q.served_vo AS vo_id, q.served_sv AS sys_version, \
     q.served_ehr AS ehr_id, q.served_kind AS kind, q.served_template AS template_id, \
     q.served_origins AS origins, q.served_creating AS creating_system_id, \
     q.served_archetype AS archetype FROM q) c \
     ON c.vo_id = served_a.vo_id AND c.sys_version = served_a.sys_version \
     LEFT JOIN LATERAL (SELECT v.ehr_id, v.kind, v.template_id, v.origins, \
     v.creating_system_id, (SELECT COALESCE(n.data->>'archetype_node_id', \
     ext.node_archetype_node_id(n.archetype, n.rm_version)) FROM node n \
     WHERE n.tier = 'hot' AND n.vo_id = v.vo_id AND n.sys_version = v.content_key \
     AND n.num = 0) AS archetype FROM version v WHERE c.vo_id IS NULL \
     AND v.tier = 'hot' AND v.vo_id = served_a.vo_id \
     AND v.sys_version = served_a.sys_version OFFSET 0) p ON true \
     WHERE c.vo_id IS NOT NULL OR p.ehr_id IS NOT NULL",
];

/// The hidden columns of `q` that carry the served facts of the version its
/// first versioned-object root binds, in the order [`HELD_VERSIONS`] reads
/// them ([`Builder::build_held_facts`]).
const HELD: [&str; 8] = [
    "served_vo",
    "served_sv",
    "served_ehr",
    "served_kind",
    "served_template",
    "served_origins",
    "served_creating",
    "served_archetype",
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
fn wrap(
    inner: &str,
    values: SqlxValues,
    locators: &[Locator],
    keys: &[(String, bool)],
    reads: &Reads<'_>,
) -> Result<(String, SqlxValues), SqlError> {
    let mut bound: Vec<Value> = values.0.0;
    let held = bound.len().saturating_add(1);
    let union = match locators {
        [one] => one.select(),
        _ => locators
            .iter()
            .map(Locator::select)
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
    let [served_head, served_tail] = if reads.held {
        HELD_VERSIONS
    } else {
        SERVED_VERSIONS
    };
    let mut sql = String::with_capacity(
        [inner, served_head, &union, served_tail, &selected, &tail]
            .iter()
            .map(|piece| piece.len())
            .sum::<usize>()
            .saturating_add(HOISTED_TEXT),
    );
    let columns = visible(reads.visible);
    if let Some(versions) = reads.versions {
        let ctes = inner.strip_suffix(HOISTED_TAIL).ok_or_else(|| {
            SqlError::Unsupported("a served statement rendered without its `q`".to_owned())
        })?;
        let served = read_served(&union, versions, reads.roots);
        let _ = write!(
            sql,
            "{ctes}, \"served_s\" AS ({served}) SELECT {columns}{selected} FROM \"q\"{tail}"
        );
    } else {
        let _ = write!(
            sql,
            "WITH \"q\" AS MATERIALIZED ({inner}), \"served_s\" AS ({served_head}{union}{served_tail}) \
             SELECT {columns}{selected} FROM \"q\"{tail}"
        );
    }
    Ok((sql, SqlxValues(Values(bound))))
}

/// The columns of `q` its rows return: those `named`, or every one.
fn visible(named: Option<&[Cow<'static, str>]>) -> String {
    let Some(named) = named else {
        return "\"q\".*".to_owned();
    };
    // NOTE: our own design (#7554), what `q` holds for the access record alone stays in it.
    let mut columns = String::with_capacity(SELECTED_TEXT);
    for (at, name) in named.iter().enumerate() {
        let _ = write!(
            columns,
            "{}\"q\".\"{name}\"",
            if at == 0 { "" } else { ", " }
        );
    }
    columns
}

/// The text and values of `statement` after `ctes`; when it selects its
/// served facts (`served`, its locators and sort keys), wrapped by [`wrap`],
/// with the CTEs hoisted beside `q` when the spine reads the version rows of
/// named EHRs once ([`Reads::versions`]), so the served versions read them in
/// memory. `numbers` writes a statement that states numbers of its own ([`with`]).
///
/// # Errors
/// [`SqlError::Unsupported`] when the hoisted text lacks its `q`, which the
/// rendering rules out.
pub(super) fn render(
    ctes: Vec<sea_query::CommonTableExpression>,
    statement: sea_query::SelectStatement,
    (served, reads): (Option<Served<'_>>, &Reads<'_>),
    numbers: Option<Numbered>,
) -> Result<Written, SqlError> {
    let Some(Served { locators, keys }) = served else {
        return Ok(with(ctes, statement, numbers));
    };
    if reads.versions.is_some() {
        let (sql, values) = hoisted(ctes, statement);
        return wrap(&sql, values, locators, keys, reads).map(Written::bound);
    }
    let inner = with(ctes, statement, numbers);
    let unread = Reads {
        versions: None,
        roots: None,
        visible: reads.visible,
        held: reads.held,
    };
    let (sql, values) = wrap(&inner.sql, inner.values, locators, keys, &unread)?;
    Ok(Written {
        sql,
        values,
        sized: inner.sized,
    })
}

/// `statement` after `ctes`, rendered through `numbers` when it states numbers of
/// its own, and with every value bound otherwise.
fn with(
    ctes: Vec<sea_query::CommonTableExpression>,
    statement: sea_query::SelectStatement,
    numbers: Option<Numbered>,
) -> Written {
    if let Some(mut written) = numbers {
        if ctes.is_empty() {
            statement.build_collect_into(PostgresQueryBuilder, &mut written);
        } else {
            after(ctes, statement).build_collect_into(PostgresQueryBuilder, &mut written);
        }
        return written.finish();
    }
    if ctes.is_empty() {
        return Written::bound(statement.build_sqlx(PostgresQueryBuilder));
    }
    Written::bound(after(ctes, statement).build_sqlx(PostgresQueryBuilder))
}

/// `statement` after `ctes`, each moved into the query.
///
/// `SelectStatement::with` copies every CTE and the statement once more, and
/// holds both trees until it returns.
fn after(
    ctes: Vec<sea_query::CommonTableExpression>,
    statement: sea_query::SelectStatement,
) -> sea_query::WithQuery {
    let mut query = sea_query::WithQuery::new();
    for cte in ctes {
        query.cte(cte);
    }
    query.query(statement);
    query
}

/// What a statement that selects its served facts names of its rows.
#[derive(Debug, Clone, Copy)]
pub(super) struct Served<'a> {
    /// The columns that name the versions a row served.
    pub(super) locators: &'a [Locator],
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
    /// The columns of `q` its rows return, when `q` carries others for the
    /// access record alone; `None` when they return every one.
    pub(super) visible: Option<&'a [Cow<'static, str>]>,
    /// Whether `q` carries the served facts of its first root's versions
    /// ([`Builder::held_facts`]).
    pub(super) held: bool,
}

/// The main query [`hoisted`] renders after its CTEs, which [`wrap`] replaces.
const HOISTED_TAIL: &str = " SELECT * FROM \"q\"";

/// `statement` as the CTE `q` after `ctes`, rendered as
/// `WITH <ctes>, "q" AS MATERIALIZED (<statement>) SELECT * FROM "q"`, so the
/// served versions [`wrap`] writes after `q` read the CTEs `q` reads.
fn hoisted(
    mut ctes: Vec<sea_query::CommonTableExpression>,
    statement: sea_query::SelectStatement,
) -> (String, SqlxValues) {
    let mut q = sea_query::CommonTableExpression::new();
    q.query(statement).table_name("q").materialized(true);
    ctes.push(q);
    let mut main = Query::select();
    main.column(Asterisk).from("q");
    after(ctes, main).build_sqlx(PostgresQueryBuilder)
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

impl Builder<'_> {
    /// The columns of the statement, when every one is named and the served
    /// facts of its first versioned-object root's version are appended after
    /// them ([`Self::build_held_facts`]); `None` leaves the statement as it is.
    pub(super) fn held_facts(&mut self) -> Option<Vec<Cow<'static, str>>> {
        let mut columns = Vec::new();
        let mut every = true;
        self.q.exprs_mut_for_each(|expr| match &expr.alias {
            Some(alias) => columns.push(alias.inner()),
            None => every = false,
        });
        (every && self.build_held_facts()).then_some(columns)
    }

    /// Appends the served facts of the version row the first
    /// versioned-object root binds as the [`HELD`] columns: its version
    /// row's, and its root archetype off the root's node row or, for a trunk
    /// head whose root the statement does not bind, off its head row, which
    /// holds the same `archetype_node_id` (#7556). `false` when it binds no
    /// root or neither row.
    fn build_held_facts(&mut self) -> bool {
        let (Some(root), Some(v)) = (self.group_roots.first(), self.group_vos.first()) else {
            return false;
        };
        let (root, v) = (root.clone(), v.clone());
        let archetype = if root != v {
            Expr::cust(format!(
                "COALESCE(\"{root}\".data->>'archetype_node_id', \
                 ext.node_archetype_node_id(\"{root}\".archetype, \"{root}\".rm_version))"
            ))
        } else if self.reads_trunk_head(&v) {
            col(&head_alias(&v), VoHead::RootArchetype)
        } else {
            return false;
        };
        let facts = [
            col(&v, VersionRow::VoId),
            col(&v, VersionRow::SysVersion),
            col(&v, VersionRow::EhrId),
            col(&v, VersionRow::Kind),
            col(&v, VersionRow::TemplateId),
            col(&v, VersionRow::Origins),
            col(&v, VersionRow::CreatingSystemId),
            archetype,
        ];
        for (name, fact) in HELD.into_iter().zip(facts) {
            self.q.expr_as(fact, iden(name));
        }
        true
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
