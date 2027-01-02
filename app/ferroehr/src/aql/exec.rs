// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! AQL execution + `RESULT_SET` assembly (our own engine).
//!
//! [`execute`] plans-to-SQL ([`super::sql::build`]), runs the one statement on
//! the `sqlx` pool, and assembles a [`QueryResult`] (column metadata + rendered
//! cells) the service writes as an ITS-REST 1.1.0 `RESULT_SET`. Every cell is
//! rendered once from the stored and typed values the statement returns
//! (`crate::aql::read`); whole-object cells reassemble their node subtree through
//! the codec ([`crate::storage::codec::reassemble`]).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 5): AQL result rows are arbitrary \
              projections by specification (QUERY 1.1)"
)]

use std::sync::Arc;

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::cell::Cell;
use super::error::{AqlError, ExecError};
use super::ir::{LeafPath, Params, QueryIr};
use super::sql::distinct::{PageRead, ROWS_READ, build_first, first_reads};
use super::sql::range::{self, Estimate};
use super::sql::shape::Shapes;
use super::sql::{CellKind, ColumnSpec, Layout, PreparedQuery, SelectedId, ServedClass, SqlCtx};
use crate::access_log::member::PartyClass;
use crate::db::acquire::lease;
use crate::ids::VoId;

/// The comment every AQL statement opens with.
///
/// `pg_stat_activity` shows it: [`execute`] runs the statement alone on a
/// connection of its own, and the statement writes nothing, no transaction id
/// taken, so the wait of the access fences passes over a session running
/// one (#7643).
pub const READ_MARK: &str = "/* ferroehr:aql-read */ ";
use crate::storage::node_repo::SubtreeAnchor;

/// One `RESULT_SET` column's metadata (`schemas/query/ResultSetColumn`).
///
/// `RESULT_SET_COLUMN.archetype_id [0..1]` is deliberately absent: the ITS-REST 1.1.0 `ResultSetColumn` examples carry the
/// archetype/node codes inline in `path` (never a separate `archetype_id`), so a
/// distinct field has no pinned semantics or golden to validate against.
#[derive(Debug, Clone)]
pub struct ColumnMeta {
    /// The column name (`AS` alias or `#{index}`).
    pub name: String,
    /// The AQL path expression, if reconstructable.
    pub path: Option<String>,
}

/// The assembled result of an AQL query: the SELECT column metadata and the rows
/// (each a vector of rendered cells, aligned to `columns`).
#[derive(Debug, Clone)]
pub struct QueryResult {
    /// The SELECT columns, in order.
    pub columns: Vec<ColumnMeta>,
    /// The rows; each is one cell per column.
    pub rows: Vec<Vec<Cell>>,
    /// The EHRs this statement actually served, each with the number of served
    /// rows that came from it, ordered by first appearance.
    ///
    /// Empty when the plan carries no per-EHR breakdown
    /// ([`crate::aql::sql::ACCESS_EHR_PREFIX`] states which shapes those are)
    /// and when the result is empty. The access log reads it to record one
    /// access per record accessed, rather than one per statement.
    pub served_ehrs: Vec<(Uuid, u64)>,
    /// The EHRs among [`Self::served_ehrs`] whose `EHR_ACCESS` carried
    /// settings when the statement ran, whose access record reads them, each
    /// with the version of those settings, or `None` where the statement does
    /// not say which.
    pub settled_ehrs: Vec<(Uuid, Option<i32>)>,
    /// Whether the rows came from EHRs [`Self::served_ehrs`] does not name: a
    /// `SELECT DISTINCT` that does not select their `ehr_id`.
    pub ehrs_unnamed: bool,
    /// The distinct origins of the version bodies the served rows came from
    /// (EHDS Annex II 3.2(e), #3212), capped at the record cap
    /// (`versioning::origins::RECORD_CAP`); empty when no row could be
    /// attributed to a version.
    pub served_origins: Vec<String>,
    /// The true number of distinct origins behind [`Self::served_origins`].
    pub origin_count: u64,
    /// The distinct `(EHR, kind, template id, root archetype id)` tuples of the
    /// served versions, which the access record's category classification
    /// reads (EHDS Annex II 3.2(c), #3621); empty when no row could be
    /// attributed to a version.
    pub served_content: Vec<crate::storage::version_repo::content::ServedContent>,
    /// The query's positive archetype and template constraints, which classify
    /// an answer that carries no version: leaf columns of a `DISTINCT` or
    /// aggregate projection, or zero rows.
    pub constraints: crate::system_log::categories::QueryConstraints,
    /// What a demographic statement served; `None` for a clinical one.
    pub served_objects: Option<Box<ServedObjects>>,
}

/// The demographic objects a statement served.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServedObjects {
    /// The version containers its rows came from, by container and class, each
    /// once, in first appearance, an aggregate's from the arrays it carries;
    /// `None` when the statement names none (a `DISTINCT` that does not select
    /// the `uid` of each).
    pub named: Option<Vec<(Uuid, PartyClass)>>,
    /// Whether its rows came from objects [`Self::named`] does not hold every
    /// one of, which its access record says.
    pub unnamed: bool,
}

impl QueryResult {
    /// A result of `columns` and `rows` that attributes no row to an EHR, an
    /// origin or a version, and states no query constraint.
    #[must_use]
    pub fn of_rows(columns: Vec<ColumnMeta>, rows: Vec<Vec<Cell>>) -> Self {
        Self {
            columns,
            rows,
            served_ehrs: Vec::new(),
            settled_ehrs: Vec::new(),
            ehrs_unnamed: false,
            served_origins: Vec::new(),
            origin_count: 0,
            served_content: Vec::new(),
            constraints: crate::system_log::categories::QueryConstraints::default(),
            served_objects: None,
        }
    }
}

/// Plan, execute, and assemble an AQL query.
///
/// Whole-object cells pass the generation gate of `profile` before their
/// subtree is reassembled; scalar cells are not gated. `shapes` are a cached
/// plan's statement shapes, bound instead of building the SQL.
///
/// # Errors
///
/// [`AqlError::Sql`] if the IR cannot be lowered to SQL; [`AqlError::Exec`] if
/// the database rejects the query, a projected version body is outside the
/// active profile's generation set ([`ExecError::Profile`]), or a whole-object
/// cell cannot be reassembled.
pub async fn execute(
    pool: &PgPool,
    ir: &QueryIr,
    shapes: Option<&Shapes>,
    params: &Params,
    ctx: &SqlCtx,
    profile: crate::config::profile::SpecProfile,
) -> Result<QueryResult, AqlError> {
    let prepared = match (few_beside(pool, ir, params, ctx).await?, shapes) {
        (Some(leaf), _) => range::build_entered(ir, params, ctx, leaf)?,
        (None, Some(shapes)) => shapes.prepare(ir, params, ctx)?,
        (None, None) => super::sql::build_executed(ir, params, ctx)?,
    };
    let (layout, rows) = match first_page(pool, &prepared.layout, ir, params, ctx).await? {
        Some(page) => page,
        None => (Arc::clone(&prepared.layout), run(pool, prepared).await?),
    };
    // NOTE: our own design (#6320), a statement that served no row read no revision, and the
    // request confirms its copies with a read of its own after it ran.
    if (layout.revisions || layout.served_facts)
        && let Some(first) = rows.first()
    {
        crate::storage::access_projection::observe_revisions(first).map_err(ExecError::from)?;
    }
    // The facts of the served versions ride the first served row (#6839); a
    // statement that served no row served no version.
    let served = match rows.first() {
        Some(first) if layout.served_facts => {
            crate::storage::version_repo::served::facts_of(first).map_err(ExecError::from)?
        }
        _ => crate::storage::version_repo::served::ServedFacts::default(),
    };

    let columns = layout
        .columns
        .iter()
        .map(|c| ColumnMeta {
            name: c.name.clone(),
            path: c.path.clone(),
        })
        .collect();

    let Scan {
        mut out_rows,
        anchors,
        pending,
    } = scan_rows(&rows, &layout)?;

    // NOTE: our own design (#8430), whom a DISTINCT served is read off the ids it selects,
    // since a column of its own would change which rows are distinct.
    let selected = layout
        .selected_ids
        .as_deref()
        .and_then(|ids| selected_ids(&out_rows, ids));
    let ehrs = if ir.distinct && ir.domain == crate::aql::ir::QueryDomain::Clinical {
        ServedEhrs::selected(selected.as_ref(), &rows, ctx)
    } else {
        ServedEhrs {
            served: served_ehrs(&rows, &layout.access_ehr_cols, layout.access_aggregated)?,
            settled: settled_ehrs(
                &rows,
                &layout.access_ehr_cols,
                &layout.access_settled_cols,
                layout.access_aggregated,
                ctx,
            )?,
            unnamed: false,
        }
    };

    if !anchors.is_empty() {
        crate::versioning::profile::gate_result_bodies(pool, profile, &anchors)
            .await
            .map_err(ExecError::Profile)?;
        // A whole version is served as the text it was stored as; only a
        // subtree below the root is reassembled from its node rows.
        let (roots, inner): (Vec<SubtreeAnchor>, Vec<SubtreeAnchor>) =
            anchors.iter().partition(|anchor| anchor.num == 0);
        let bodies = crate::storage::node_repo::read_root_texts(pool, &roots)
            .await
            .map_err(ExecError::from)?;
        let subtrees = crate::storage::node_repo::read_subtrees_canonical(pool, &inner)
            .await
            .map_err(ExecError::from)?;
        fill_whole_object_cells(&mut out_rows, pending, bodies, &subtrees);
    }
    // NOTE: draft access control, Reading and Writing the Settings, only the subject and the
    // controller read the marking, and only the controller the exclusions.
    super::redact::strip_cells(ir, ctx.access_settings.withheld(), &mut out_rows);

    Ok(QueryResult {
        columns,
        rows: out_rows,
        served_ehrs: ehrs.served,
        settled_ehrs: ehrs.settled,
        ehrs_unnamed: ehrs.unnamed,
        served_origins: served.origins,
        origin_count: served.origin_count,
        served_content: served.content,
        constraints: super::constraints::positive_constraints(ir, params),
        served_objects: served_objects(ir, &rows, &layout, selected)?.map(Box::new),
    })
}

/// The leaf of the first range beside an archetype that a look finds few rows for.
///
/// The statement then enters by it. `None` when there is none; a statement with
/// no such range takes no look ([`range::looks`]).
///
/// A look goes unnamed, so PostgreSQL plans it for its bounds. No openEHR spec
/// governs access paths: our own design (#8473).
///
/// # Errors
/// [`AqlError::Sql`] if a condition cannot be lowered to SQL; [`AqlError::Exec`]
/// if the database rejects a look.
pub async fn few_beside(
    pool: &PgPool,
    ir: &QueryIr,
    params: &Params,
    ctx: &SqlCtx,
) -> Result<Option<LeafPath>, AqlError> {
    let looks = range::looks(ir, params, ctx)?;
    if looks.is_empty() {
        return Ok(None);
    }
    let mut lease = lease(pool).await.map_err(ExecError::from)?;
    for look in looks {
        let (sql, values) = look.estimate();
        let sqlx::types::Json(estimate): sqlx::types::Json<Estimate> = lease
            .run(|conn| crate::db::unkept::scalar(conn, sqlx::AssertSqlSafe(sql), values))
            .await
            .map_err(ExecError::from)?;
        let Some((sql, values)) = look.few(&estimate) else {
            continue;
        };
        let kept: Option<i64> = lease
            .run(|conn| crate::db::unkept::scalar(conn, sqlx::AssertSqlSafe(sql), values))
            .await
            .map_err(ExecError::from)?;
        let Some(kept) = kept else {
            continue;
        };
        let few = match look.outweighed(kept.unsigned_abs()) {
            Some((sql, values)) => lease
                .run(|conn| crate::db::unkept::scalar(conn, sqlx::AssertSqlSafe(sql), values))
                .await
                .map_err(ExecError::from)?,
            None => true,
        };
        if few {
            return Ok(Some(look.leaf));
        }
    }
    Ok(None)
}

/// Runs `prepared` alone on a connection of its own.
///
/// # Errors
/// [`ExecError`] when the database refuses it.
async fn run(pool: &PgPool, prepared: PreparedQuery) -> Result<Vec<PgRow>, AqlError> {
    let PreparedQuery {
        sql,
        values,
        shaped,
        ..
    } = prepared;
    let mut lease = lease(pool).await.map_err(ExecError::from)?;
    // The SQL is generated by our own `sea-query` builder (never client text);
    // `AssertSqlSafe` acknowledges that to the sqlx injection guard.
    // NOTE: our own design (#5884), a shape's text is a named statement that PostgreSQL may
    // plan once per connection (plan_cache_mode auto); text built once goes unnamed.
    let rows = lease
        .run(|conn| {
            // A lease: an abandoned request closes the connection and stops the
            // statement instead of holding a pool slot until it ends.
            async move {
                let sql = sqlx::AssertSqlSafe(sql);
                if shaped {
                    sqlx::query_with(sql, values).fetch_all(conn).await
                } else {
                    crate::db::unkept::rows(conn, sql, values).await
                }
            }
        })
        .await
        .map_err(ExecError::from)?;
    Ok(rows)
}

/// The page of a `SELECT DISTINCT` of whole objects that no order asks for, when the
/// first of its rows fill it ([`first_reads`]); `None` when the whole has to be read.
///
/// Each attempt is a statement of its own that answers the page or nothing: one
/// snapshot, one judgement of access and one set of served facts stand behind an
/// answer, whose access record names the versions that attempt compared.
///
/// # Errors
/// As [`execute`].
async fn first_page(
    pool: &PgPool,
    layout: &Layout,
    ir: &QueryIr,
    params: &Params,
    ctx: &SqlCtx,
) -> Result<Option<(Arc<Layout>, Vec<PgRow>)>, AqlError> {
    if layout.page_read == PageRead::Whole {
        return Ok(None);
    }
    for most in first_reads(ir, ctx) {
        let first = build_first(ir, params, ctx, most.unsigned_abs())?;
        let layout = Arc::clone(&first.layout);
        let rows = run(pool, first).await?;
        let read: Option<i64> = rows
            .first()
            .map(|row| row.try_get(ROWS_READ))
            .transpose()
            .map_err(ExecError::from)?;
        // An empty page past the first rows does not say how many there were.
        let whole = read.map_or(ctx.offset.unwrap_or(0) <= 0, |read| read < most);
        let full = ctx.limit == i64::try_from(rows.len()).ok();
        if full || whole {
            return Ok(Some((layout, rows)));
        }
    }
    Ok(None)
}

/// The version containers the rows of a demographic statement name in its
/// version-locator columns, an aggregate's in its container arrays, or a
/// `DISTINCT`'s in the ids it `selected`, each once with its class, in first
/// appearance; `None` for a clinical statement.
///
/// Naming what was served never decides the answer: a class or an array that
/// does not read leaves the statement answered and says so.
///
/// # Errors
/// [`ExecError`] when a version locator cannot be read back, which the judging
/// of served care relationships needs too.
fn served_objects(
    ir: &QueryIr,
    rows: &[PgRow],
    layout: &Layout,
    selected: Option<SelectedIds>,
) -> Result<Option<ServedObjects>, AqlError> {
    let (versions, arrays) = (&layout.access_version_cols, &layout.access_object_cols);
    if ir.domain != crate::aql::ir::QueryDomain::Demographic {
        return Ok(None);
    }
    if versions.is_empty() && arrays.is_empty() {
        return Ok(Some(ServedObjects {
            unnamed: selected.is_none() && !rows.is_empty(),
            named: selected.map(|ids| {
                ids.into_iter()
                    .filter_map(|(id, (class, _))| Some((id, class?)))
                    .collect()
            }),
        }));
    }
    let mut unnamed = false;
    let mut served: indexmap::IndexMap<Uuid, PartyClass> = indexmap::IndexMap::new();
    for row in rows {
        for ((vo, _), class) in versions.iter().zip(&layout.access_class_cols) {
            let object: Option<Uuid> = row.try_get(vo.as_str()).map_err(ExecError::from)?;
            let Some(object) = object else {
                continue;
            };
            let class = match class {
                ServedClass::Known(class) => *class,
                ServedClass::Column(name) => class_of(told::<&str>(row, name).unwrap_or_default()),
            };
            served.insert(object, class);
        }
        for (name, class) in arrays {
            let objects = match class {
                Some(class) => told::<Option<Vec<Uuid>>>(row, name)
                    .flatten()
                    .map(|ids| ids.into_iter().map(|id| (id, *class)).collect()),
                None => told::<Option<Vec<String>>>(row, name)
                    .flatten()
                    .and_then(|named| classed(&named)),
            };
            match objects {
                Some(objects) => served.extend(objects),
                None => unnamed = true,
            }
        }
    }
    Ok(Some(ServedObjects {
        named: Some(served.into_iter().collect()),
        unnamed,
    }))
}

/// The hidden column `name` of `row`; `None`, logged, when it does not read.
fn told<'r, T>(row: &'r PgRow, name: &str) -> Option<T>
where
    T: sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
{
    row.try_get(name)
        .inspect_err(|error| tracing::warn!("a query's served parties do not read: {error}"))
        .ok()
}

/// The objects `named` holds, each its class, a `/` and its id; `None` when
/// one names no id.
fn classed(named: &[String]) -> Option<Vec<(Uuid, PartyClass)>> {
    named
        .iter()
        .map(|object| {
            let (class, id) = object.split_once('/')?;
            // NOTE: an id that does not parse leaves the statement answered and the record says
            // that it does not name every party, so the failure is told and not lost.
            Some((Uuid::parse_str(id).ok()?, class_of(class)))
        })
        .collect()
}

/// The class the stored `kind` of a demographic container names.
fn class_of(kind: &str) -> PartyClass {
    // NOTE: `ck_version_kind` of the party store admits the classes `PartyClass` names and no
    // other, so the abstract class stands for none that is stored.
    PartyClass::of_name(kind).unwrap_or(PartyClass::Party)
}

/// The ids the cells of a `SELECT DISTINCT` hold, each with the class of the
/// party it names and its served-row count, in first appearance.
type SelectedIds = indexmap::IndexMap<Uuid, (Option<PartyClass>, u64)>;

/// The ids `rows` hold in the columns `ids`, or `None` when a cell holds
/// something else. A null cell is an absent object and names nothing.
fn selected_ids(rows: &[Vec<Cell>], ids: &[SelectedId]) -> Option<SelectedIds> {
    let mut selected = SelectedIds::new();
    for row in rows {
        for id in ids {
            let cell = row.get(id.column)?;
            if cell.json() == "null" {
                continue;
            }
            let text = cell.as_string()?;
            // NOTE: BASE `OBJECT_VERSION_ID`, the uid of a version opens with the id of its
            // container. An id that does not parse leaves the record saying it is unnamed.
            let named = text.split_once("::").map_or(text.as_str(), |(id, _)| id);
            let (_, count) = selected
                .entry(Uuid::parse_str(named).ok()?)
                .or_insert((id.class, 0));
            *count = count.saturating_add(1);
        }
    }
    Some(selected)
}

/// The EHRs a statement served, as [`QueryResult`] holds them.
struct ServedEhrs {
    served: Vec<(Uuid, u64)>,
    settled: Vec<(Uuid, Option<i32>)>,
    unnamed: bool,
}

impl ServedEhrs {
    /// The EHRs of a `SELECT DISTINCT` that answered `rows`, by the ids it
    /// `selected`.
    ///
    /// Its statement does not say which of them carry settings, so where a
    /// request is judged each is read as one that may.
    fn selected(selected: Option<&SelectedIds>, rows: &[PgRow], ctx: &SqlCtx) -> Self {
        let served: Vec<(Uuid, u64)> = selected
            .into_iter()
            .flatten()
            .map(|(ehr, (_, count))| (*ehr, *count))
            .collect();
        Self {
            settled: if ctx.ehr_access.groups().is_some() {
                served
                    .iter()
                    .map(|(ehr, _)| (*ehr, pinned_version(ctx, *ehr)))
                    .collect()
            } else {
                Vec::new()
            },
            served,
            unnamed: selected.is_none() && !rows.is_empty(),
        }
    }
}

/// The EHRs the served rows came from, each with its served-row count, ordered
/// by first appearance.
///
/// One row can name several EHRs (one per bound VO root in a cross-EHR join),
/// and each counts as one served row for each EHR it names — the row disclosed
/// content from all of them. A NULL column is an outer-joined absent root and
/// names no EHR.
///
/// # Errors
/// [`ExecError`] when a column the builder declared cannot be read back.
fn served_ehrs(
    rows: &[PgRow],
    access_cols: &[String],
    aggregated: bool,
) -> Result<Vec<(Uuid, u64)>, AqlError> {
    if access_cols.is_empty() {
        return Ok(Vec::new());
    }
    // NOTE: our own design (#3159, #6522), insertion-ordered for a deterministic record set, and
    // each entry keeps the last row that counted it, so one row counts an EHR once in constant time.
    let mut served: indexmap::IndexMap<Uuid, (u64, usize)> = indexmap::IndexMap::new();
    for (at, row) in rows.iter().enumerate() {
        for name in access_cols {
            for ehr in ehrs_of(row, name, aggregated)? {
                let (count, counted_in) = served.entry(ehr).or_insert((0, usize::MAX));
                if *counted_in != at {
                    *counted_in = at;
                    *count = count.saturating_add(1);
                }
            }
        }
    }
    Ok(served
        .into_iter()
        .map(|(ehr, (count, _))| (ehr, count))
        .collect())
}

/// The version of the settings the query of `ctx` was judged on when it is
/// pinned to `ehr`, which its statement compared with the store's.
fn pinned_version(ctx: &SqlCtx, ehr: Uuid) -> Option<i32> {
    let pinned = ctx.ehr_access.pinned().filter(|pinned| pinned.ehr == ehr)?;
    pinned.revision.settings
}

/// The served EHRs whose `EHR_ACCESS` carried settings, each with their
/// version where the statement names it, read off the hidden columns the
/// builder appended beside each access-EHR column, in order and without
/// repeats.
///
/// # Errors
/// [`ExecError`] when a column the builder declared cannot be read back.
fn settled_ehrs(
    rows: &[PgRow],
    access_cols: &[String],
    settled_cols: &[String],
    aggregated: bool,
    ctx: &SqlCtx,
) -> Result<Vec<(Uuid, Option<i32>)>, AqlError> {
    let mut settled: indexmap::IndexMap<Uuid, Option<i32>> = indexmap::IndexMap::new();
    for row in rows {
        for (name, held) in access_cols.iter().zip(settled_cols) {
            if aggregated {
                let ehrs = ehrs_of(row, held, true)?;
                settled.extend(ehrs.map(|ehr| (ehr, pinned_version(ctx, ehr))));
                continue;
            }
            let ehr: Option<Uuid> = row.try_get(name.as_str()).map_err(ExecError::from)?;
            let Some(ehr) = ehr else {
                continue;
            };
            if ctx.ehr_access.pinned().is_some() {
                let held: Option<bool> = row.try_get(held.as_str()).map_err(ExecError::from)?;
                if held == Some(true) {
                    settled.insert(ehr, pinned_version(ctx, ehr));
                }
                continue;
            }
            let version: Option<i32> = row.try_get(held.as_str()).map_err(ExecError::from)?;
            if version.is_some() {
                settled.insert(ehr, version);
            }
        }
    }
    Ok(settled.into_iter().collect())
}

/// The EHRs the access column `name` of `row` names: one id, or the array an
/// aggregate projection read when `aggregated`; none for a NULL.
///
/// # Errors
/// [`ExecError`] when the column cannot be read back.
///
/// One id is read with no allocation; only an aggregate's array is a vector.
fn ehrs_of(row: &PgRow, name: &str, aggregated: bool) -> Result<RowEhrs, AqlError> {
    if aggregated {
        let ehrs: Option<Vec<Uuid>> = row.try_get(name).map_err(ExecError::from)?;
        Ok(None.into_iter().chain(ehrs.unwrap_or_default()))
    } else {
        let ehr: Option<Uuid> = row.try_get(name).map_err(ExecError::from)?;
        Ok(ehr.into_iter().chain(Vec::new()))
    }
}

/// The EHRs one access column of a row names ([`ehrs_of`]).
type RowEhrs = std::iter::Chain<std::option::IntoIter<Uuid>, std::vec::IntoIter<Uuid>>;

/// The result of scanning the SQL rows: the rendered cells, the subtree
/// anchors to batch-load, and the whole-object cells awaiting them.
struct Scan {
    out_rows: Vec<Vec<Cell>>,
    anchors: Vec<SubtreeAnchor>,
    /// The whole-object cells to fill once the batch load resolves, by
    /// `(row, column)` position.
    pending: Vec<(usize, usize, SubtreeAnchor)>,
}

/// Renders every cell of the result page.
///
/// Every other cell is rendered off its row ([`super::read`]); whole-object
/// cells contribute a subtree anchor that is batch-loaded in ONE round trip
/// after the scan — never one follow-up SELECT per candidate row.
///
/// # Errors
/// [`AqlError::Exec`] if a projected column is missing from the result row.
fn scan_rows(rows: &[PgRow], layout: &Layout) -> Result<Scan, AqlError> {
    let mut out_rows: Vec<Vec<Cell>> = Vec::with_capacity(rows.len());
    let mut anchors: Vec<SubtreeAnchor> = Vec::new();
    let mut pending: Vec<(usize, usize, SubtreeAnchor)> = Vec::new();
    let Some(first) = rows.first() else {
        return Ok(Scan {
            out_rows,
            anchors,
            pending,
        });
    };
    let plan = super::read::Plan::of(first, layout)?;
    for (ri, row) in rows.iter().enumerate() {
        for (ci, spec) in layout.columns.iter().enumerate() {
            // A null vo-id locator (an outer-joined absent object) is a null
            // cell with nothing to load.
            if matches!(spec.kind, CellKind::WholeObject | CellKind::DistinctObject)
                && let Some(anchor) = whole_object_anchor(row, spec)?
            {
                anchors.push(anchor);
                pending.push((ri, ci, anchor));
            }
        }
        out_rows.push(plan.cells(row, layout)?);
    }
    Ok(Scan {
        out_rows,
        anchors,
        pending,
    })
}

/// Writes each reassembled document into the cell that projected it; an
/// anchor with no stored subtree (a logical delete) stays a null cell.
///
/// A whole version goes into the last cell that shows it as the text that was
/// read, and is copied only for a cell before that.
fn fill_whole_object_cells(
    out_rows: &mut [Vec<Cell>],
    pending: Vec<(usize, usize, SubtreeAnchor)>,
    mut bodies: std::collections::HashMap<SubtreeAnchor, String>,
    subtrees: &std::collections::HashMap<SubtreeAnchor, Value>,
) {
    let mut uses: std::collections::HashMap<SubtreeAnchor, usize> =
        std::collections::HashMap::with_capacity(bodies.len());
    for (_, _, anchor) in &pending {
        let count = uses.entry(*anchor).or_default();
        *count = count.saturating_add(1);
    }
    for (ri, ci, anchor) in pending {
        // `(ri, ci)` was recorded while building `out_rows`, so the cell
        // exists; fetched rather than indexed so a future refactor cannot turn
        // a bookkeeping slip into a panic on a request path.
        let Some(cell) = out_rows.get_mut(ri).and_then(|row| row.get_mut(ci)) else {
            continue;
        };
        let last = uses.get_mut(&anchor).is_none_or(|left| {
            *left = left.saturating_sub(1);
            *left == 0
        });
        let text = if last {
            bodies.remove(&anchor)
        } else {
            bodies.get(&anchor).cloned()
        };
        if let Some(text) = text {
            *cell = Cell::of_text(text);
        } else if let Some(value) = subtrees.get(&anchor) {
            *cell = Cell::of_value(value);
        }
    }
}

/// The `index`-th generated SQL alias of a `RESULT_SET` column, as a typed
/// reject rather than a panic when the lowering did not emit it.
///
/// # Errors
/// [`ExecError::MissingColumnAlias`] when `spec.sql_cols` is shorter than the
/// column's [`CellKind`] declares.
fn sql_col(spec: &ColumnSpec, index: usize) -> Result<&str, AqlError> {
    spec.sql_cols.get(index).map(String::as_str).ok_or_else(|| {
        ExecError::MissingColumnAlias {
            column: spec.name.clone(),
            index,
        }
        .into()
    })
}

/// Extract the [`SubtreeAnchor`] for a whole-object cell from its
/// four locator columns (`vo_id`, `sys_version`, `num`, `num_cap`). Returns
/// `None` when the `vo_id` locator is SQL NULL (an outer-joined absent object) —
/// the cell is then a JSON `null` with no subtree to load.
fn whole_object_anchor(row: &PgRow, spec: &ColumnSpec) -> Result<Option<SubtreeAnchor>, AqlError> {
    let vo_id: Option<VoId> = row.try_get(sql_col(spec, 0)?).map_err(ExecError::from)?;
    let Some(vo_id) = vo_id else {
        return Ok(None);
    };
    let sys_version: i32 = row.try_get(sql_col(spec, 1)?).map_err(ExecError::from)?;
    let num: i32 = row.try_get(sql_col(spec, 2)?).map_err(ExecError::from)?;
    let num_cap: i32 = row.try_get(sql_col(spec, 3)?).map_err(ExecError::from)?;
    Ok(Some(SubtreeAnchor {
        vo_id,
        sys_version,
        num,
        num_cap,
    }))
}

#[cfg(test)]
mod tests;
