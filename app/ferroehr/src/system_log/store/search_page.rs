// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two statements of the ITI-81 retrieval, the total and the page, read
//! so neither costs more as the log grows than the records it serves.
//!
//! `audit.audit_record` is the union of the system chain (`audit_event`) and
//! the indexed entries of the access log (`access_log_record` joined to its
//! shared parts). A union member is planned on its own, without the order or
//! the limit of the query over the union, so a page read through the view
//! sorted the whole access log (#5646). Each chain therefore gives its
//! own first records in the search's order, and the page is taken from their
//! union. No openEHR spec governs the store: our own design; the search
//! follows IHE `RESTful` ATNA (ITI-81).

use sea_query::{
    Alias, Asterisk, Cond, Expr, ExprTrait, Order, PostgresQueryBuilder, Query, SelectStatement,
    UnionType, WindowStatement,
};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};

use super::{AuditCriterion, AuditElement, AuditSearchFilter, RECORD_COLUMNS};
use crate::system_log::search::TokenMatch;

/// The schema of the audit store.
const AUDIT: &str = "audit";
/// The relation every record is read from.
const RECORD: &str = "audit_record";

/// The alias of the access log's ITI-81 index in a statement.
const ACCESS_LOG_CANDIDATES: &str = "access_log_search";

/// The ITI-81 index of the access log, which holds every column a search
/// criterion names (#5784, #7552).
fn access_log_search() -> sea_query::FunctionCall {
    sea_query::Func::cust(Alias::new("audit.access_log_search"))
}

/// The halves of [`access_log_search`], the entries and the members (#7667),
/// which a page reads each in its own time order.
const ACCESS_LOG_HALVES: [&str; 2] = [
    "audit.access_log_entry_search",
    "audit.access_log_member_search",
];
/// One access-log entry as `audit_record` holds it, read by its key (#6320).
const ACCESS_LOG_BY_KEY: &str = "access_log_by_key";
/// One member of a grouped access-log entry as `audit_record` holds it, read
/// by its key (#7667).
const ACCESS_LOG_MEMBER_BY_KEY: &str = "access_log_member_by_key";
/// The key column that says a key names a member, so a page reads each key
/// in its own half's view alone (#7667).
const MEMBER: &str = "member";
/// The ITI-81 index of the system chain, the view of the linked records'
/// search columns: a plain join the planner reads in the search's order
/// through the time index, where a member of `audit_record`'s union is
/// planned without that order (#6203).
const SYSTEM_SEARCH: &str = "system_search";

/// Builds the ITI-81 retrieval's two statements, the count and the page,
/// from a filter and the token ids its criteria resolved to, with no database
/// involved, so a test reaches the SQL.
///
/// Every identifier (the schema, the tables, every column, the sort
/// direction) is a literal of this module, and every caller-supplied value a
/// bound parameter through `Expr::val`; `limit` and `offset` are clamped
/// integers. `scripts/checks/sql-string-building.sh` cannot see an
/// `Alias::new` argument, so a test pins the closed set.
pub(super) fn build_search_statements(
    filter: &AuditSearchFilter,
    resolved: &[Option<TokenMatch>],
) -> (String, SqlxValues, String, SqlxValues) {
    build(filter, resolved, Numbers::of(filter), &carried_of(filter))
}

/// The page's counts: the records past the offset it reads, one past the
/// page, which tells the caller whether a next page exists; the offset; and
/// the records it serves whole.
#[derive(Debug, Clone, Copy)]
pub(super) struct Numbers {
    pub(super) count: u64,
    pub(super) offset: u64,
    pub(super) served: u64,
}

impl Numbers {
    /// The counts `filter` asks for.
    pub(super) fn of(filter: &AuditSearchFilter) -> Self {
        let served = u64::try_from(page_size(filter)).unwrap_or(50);
        Self {
            count: served.saturating_add(1),
            offset: u64::try_from(Ord::max(filter.offset, 0)).unwrap_or(0),
            served,
        }
    }
}

/// What the page carries beside its records: nothing, the policy revisions,
/// or those and the party store's read through the door the value names.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CarriedRead {
    Nothing,
    Policy,
    Party(Option<String>),
}

/// What `filter`'s page carries.
pub(super) fn carried_of(filter: &AuditSearchFilter) -> CarriedRead {
    if !filter.carried.policy {
        return CarriedRead::Nothing;
    }
    if filter.carried.reads_party() {
        let door = crate::party_binding::request::door();
        CarriedRead::Party(door.as_deref().map(|held| held.text().to_owned()))
    } else {
        CarriedRead::Policy
    }
}

/// The two statements of [`build_search_statements`] from the page's counts
/// and what it carries.
pub(super) fn build(
    filter: &AuditSearchFilter,
    resolved: &[Option<TokenMatch>],
    numbers: Numbers,
    carried: &CarriedRead,
) -> (String, SqlxValues, String, SqlxValues) {
    let condition = crate::system_log::search::condition::search_condition(filter, resolved);
    let (count_sql, count_values) = total(&condition).build_sqlx(PostgresQueryBuilder);
    // NOTE: our own design (#6320), the revisions ride on the page's first record alone, which
    // the confirmation reads, so the other records carry a NULL over the wire.
    let first = |carried: Expr| -> Expr {
        sea_query::CaseStatement::new()
            .case(
                Expr::col((Alias::new("page_key"), Alias::new("position"))).eq(1),
                carried,
            )
            .into()
    };
    let carried = match carried {
        CarriedRead::Nothing => None,
        CarriedRead::Policy => Some(first(Expr::cust(super::carried::POLICY))),
        CarriedRead::Party(door) => Some(first(Expr::cust_with_values(
            super::carried::PARTY,
            [door.clone()],
        ))),
    };
    let page = page(condition, numbers, carried);
    let (sql, values) = page.build_sqlx(PostgresQueryBuilder);
    (count_sql, count_values, sql, values)
}

/// The page statement [`super::AuditStore::search`] runs for `filter`, with
/// its values, its token criteria resolved on `pool`; `None` when a token
/// criterion names no stored token.
///
/// # Errors
/// [`crate::system_log::AuditError`] when the token resolution fails.
pub async fn page_statement(
    pool: &sqlx::PgPool,
    filter: &AuditSearchFilter,
) -> Result<Option<(String, SqlxValues)>, crate::system_log::AuditError> {
    let Some(resolved) = crate::system_log::search::resolve_criteria(pool, filter).await? else {
        return Ok(None);
    };
    let (_, _, sql, values) = build_search_statements(filter, &resolved);
    Ok(Some((sql, values)))
}

/// Whether the statements of `filter` are of a bounded shape set, which runs
/// as named statements: each criterion of its own kind, with one value.
///
/// Every value binds, so the text of such a filter is decided by its date
/// bounds and the kinds of its criteria in their order, a set finite in
/// size, and the connection's statement cache bounds what it keeps of it. A
/// criterion with several values, or a kind named twice, writes text of its
/// own, which goes unnamed. No openEHR spec governs this: our own design.
pub(super) fn shaped(filter: &AuditSearchFilter) -> bool {
    let mut kinds = Vec::with_capacity(filter.criteria.len());
    filter.criteria.iter().all(|criterion| {
        let (kind, values) = criterion_kind(criterion);
        let fresh = !kinds.contains(&kind);
        kinds.push(kind);
        fresh && values == 1
    })
}

/// The kind of `criterion`, the token parameter's element among them, and
/// the number of its values.
pub(super) fn criterion_kind(criterion: &AuditCriterion) -> (CriterionKind, usize) {
    match criterion {
        AuditCriterion::Patient(values) => (CriterionKind::Patient, values.len()),
        AuditCriterion::Agent(values) => (CriterionKind::Agent, values.len()),
        AuditCriterion::Entity(values) => (CriterionKind::Entity, values.len()),
        AuditCriterion::Outcome(values) => (CriterionKind::Outcome, values.len()),
        AuditCriterion::Action(values) => (CriterionKind::Action, values.len()),
        AuditCriterion::Address(values) => (CriterionKind::Address, values.len()),
        AuditCriterion::Element(element, tokens) => {
            (CriterionKind::Element(*element), tokens.len())
        }
    }
}

/// What a criterion filters on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CriterionKind {
    Patient,
    Agent,
    Entity,
    Outcome,
    Action,
    Address,
    Element(AuditElement),
}

/// The records a page serves: `_count`, between 1 and 1000.
pub(super) fn page_size(filter: &AuditSearchFilter) -> usize {
    usize::try_from(filter.count.clamp(1, 1000)).unwrap_or(50)
}

/// The number of records `condition` selects: the system records and the
/// indexed entries of the access log no write holds, those a page can return
/// (#6000, #6203, #6242), each counted from its index columns alone.
fn total(condition: &Cond) -> SelectStatement {
    // NOTE: our own design (#6242), system_search holds no record a write still holds.
    let system = count_of(
        Query::select()
            .expr(Expr::col(Asterisk).count())
            .from((Alias::new(AUDIT), Alias::new(SYSTEM_SEARCH)))
            .cond_where(condition.clone())
            .to_owned(),
    );
    let indexed = || {
        Query::select()
            .expr(Expr::col(Asterisk).count())
            .from_function(access_log_search(), Alias::new(ACCESS_LOG_CANDIDATES))
            .cond_where(condition.clone())
            .to_owned()
    };
    // NOTE: our own design (#6242), access_log_search holds no entry a write still holds.
    let access_log = count_of(indexed());
    Query::select().expr(system.add(access_log)).to_owned()
}

/// A scalar subquery of `count`.
fn count_of(count: SelectStatement) -> Expr {
    Expr::SubQuery(None, Box::new(count.into()))
}

/// The columns that order the records and name each one: the keys a page
/// is taken by before any record is read whole.
const KEYS: [&str; 4] = ["chain", "chain_seq", "recorded_at", "stored_at"];

/// The shared part of an access-log entry, in `audit_record`.
const SHARED_PART: &str = "shared_part";

/// The digest that names an access-log entry's shared part, in
/// `audit_record`.
const SHARED_DIGEST: &str = "shared_digest";

/// The digest of the policy a record is rendered under, in `audit_record`.
const RENDER_POLICY: &str = "render_policy";

/// The id of an access-log record's render policy, in its by-key view; NULL
/// for a system record, which names its policy by digest.
const RENDER_POLICY_ID: &str = "render_policy_id";

/// A page record's shared part, carried only by the first record of the page
/// that names it, so a part many entries share crosses the wire once a page
/// (#6244); the server reuses it for the records after. It is read only for
/// that first record (#7722).
const FIRST_NAMING: &str = "CASE WHEN row_number() OVER (PARTITION BY \"page_record\".\"shared_digest\" \
     ORDER BY \"page_key\".\"position\") = 1 THEN coalesce(\"page_record\".\"shared_part\", \
     (SELECT sh.content FROM audit.access_log_shared sh \
     WHERE sh.digest = \"page_record\".\"shared_digest\")) END";

/// The column of a page row that holds its render policy's digest when it is
/// the first record of the page naming that policy, or a system record.
const FIRST_POLICY_COLUMN: &str = "first_policy";

/// A page record's render policy digest: a system record's own, and for an
/// access-log record the digest read once, for the first record of the page
/// naming its policy (#7722).
const FIRST_POLICY: &str = "CASE WHEN \"page_record\".\"render_policy_id\" IS NULL \
     THEN \"page_record\".\"render_policy\" \
     WHEN row_number() OVER (PARTITION BY \"page_record\".\"render_policy_id\" \
     ORDER BY \"page_key\".\"position\") = 1 \
     THEN (SELECT p.digest FROM audit.audit_render_policy p \
     WHERE p.id = \"page_record\".\"render_policy_id\") END";

/// Every page record's render policy digest: its own [`FIRST_POLICY`], or
/// the one the first record naming its policy read.
const EVERY_POLICY: &str = "CASE WHEN \"page_row\".\"render_policy_id\" IS NULL \
     THEN \"page_row\".\"first_policy\" \
     ELSE first_value(\"page_row\".\"first_policy\") OVER (PARTITION BY \
     \"page_row\".\"render_policy_id\" ORDER BY \"page_row\".\"position\") END";

/// The page: the `count` records after the first `offset` of those
/// `condition` selects, newest first, the first `served` of them read whole
/// and the rest by their keys alone.
///
/// The order is total (a position is unique within its chain), so the page
/// lies within the first `offset + count` records of each chain, and each
/// chain gives only the keys of those. The page is taken by the keys, and
/// only then is each record it serves read through `audit_record`, where an
/// access-log entry's document is rendered (#5965). A record past `served`,
/// the one that says another page follows, keeps its keys and no record.
/// Each policy and shared part is read once, for the first record naming it
/// (#7722); `carried` is the first record's [`super::carried::CARRIED`].
fn page(
    condition: Cond,
    Numbers {
        count,
        offset,
        served,
    }: Numbers,
    carried: Option<Expr>,
) -> SelectStatement {
    let with_revisions = carried.is_some();
    let first = offset.saturating_add(count);
    let mut system = Query::select();
    system
        .columns(KEYS.map(Alias::new))
        .expr_as(Expr::val(false), Alias::new(MEMBER))
        .from((Alias::new(AUDIT), Alias::new(SYSTEM_SEARCH)))
        .cond_where(condition.clone());
    within_chain(&mut system, None).limit(first);
    let mut chains = Query::select();
    chains
        .column(Asterisk)
        .from_subquery(system, Alias::new("system_page"))
        .union(UnionType::All, access_log_page(condition, first));
    let page_keys = newest_first_of(
        Query::select()
            .columns(KEYS.map(Alias::new))
            .column(Alias::new(MEMBER))
            .from_subquery(chains, Alias::new("chains")),
    )
    .limit(count)
    .offset(offset)
    .to_owned();
    let mut in_order = WindowStatement::new();
    for column in ["recorded_at", "stored_at", "chain", "chain_seq"] {
        in_order.order_by(Alias::new(column), Order::Desc);
    }
    let keys = Query::select()
        .columns(KEYS.map(Alias::new))
        .column(Alias::new(MEMBER))
        .expr_window_as(Expr::cust("row_number()"), in_order, Alias::new("position"))
        .from_subquery(page_keys, Alias::new("page_keys"))
        .to_owned();
    let key = Alias::new("page_key");
    let record = Alias::new("page_record");
    let by_key = records_by_key(&key, served);
    let row = Alias::new("page_row");
    let mut rows = Query::select();
    rows.columns(KEYS.map(|column| (key.clone(), Alias::new(column))))
        .column((key.clone(), Alias::new("position")))
        .columns(
            record_columns()
                .filter(|column| ![SHARED_PART, RENDER_POLICY].contains(column))
                .map(|column| (record.clone(), Alias::new(column))),
        )
        .column((record.clone(), Alias::new(SHARED_DIGEST)))
        .column((record.clone(), Alias::new(RENDER_POLICY_ID)))
        .expr_as(Expr::cust(FIRST_NAMING), Alias::new(SHARED_PART))
        .expr_as(Expr::cust(FIRST_POLICY), Alias::new(FIRST_POLICY_COLUMN))
        .from_subquery(keys, key.clone())
        .join_lateral(
            sea_query::JoinType::LeftJoin,
            by_key,
            record,
            Expr::val(true),
        );
    if let Some(carried) = carried {
        rows.expr_as(carried, Alias::new(super::carried::CARRIED));
    }
    let mut page = Query::select();
    page.columns(KEYS.map(|column| (row.clone(), Alias::new(column))))
        .columns(
            record_columns()
                .filter(|column| *column != RENDER_POLICY)
                .map(|column| (row.clone(), Alias::new(column))),
        )
        .column((row.clone(), Alias::new(SHARED_DIGEST)))
        .expr_as(Expr::cust(EVERY_POLICY), Alias::new(RENDER_POLICY));
    if with_revisions {
        page.column((row.clone(), Alias::new(super::carried::CARRIED)));
    }
    page.from_subquery(rows, row.clone());
    for column in ["recorded_at", "stored_at", "chain", "chain_seq"] {
        page.order_by((row.clone(), Alias::new(column)), Order::Desc);
    }
    page
}

/// The lateral read of one page key's record, in its own chain's relation,
/// when its position is within the `served` records.
fn records_by_key(key: &Alias, served: u64) -> SelectStatement {
    // NOTE: our own design (#5965, #6320), `OFFSET 0` keeps the read lateral, one key read per
    // served record in its own chain's relation.
    let in_chain = |relation: &str, chain: &str, member: bool| {
        let mut select = Query::select();
        for column in record_columns() {
            match (chain, column) {
                // NOTE: our own design (#7722), the page reads an entry's policy and shared part
                // once each by the ids it names, so the views' joins of them are left out.
                ("access_log", RENDER_POLICY) => {
                    select.expr_as(Expr::cust("NULL::bytea"), Alias::new(column))
                }
                ("access_log", SHARED_PART) => {
                    select.expr_as(Expr::cust("NULL::text"), Alias::new(column))
                }
                _ => select.column(Alias::new(column)),
            };
        }
        if chain == "system" {
            select.expr_as(Expr::cust("NULL::integer"), Alias::new(RENDER_POLICY_ID));
        } else {
            select.column(Alias::new(RENDER_POLICY_ID));
        }
        select
            .column(Alias::new(SHARED_DIGEST))
            .from((Alias::new(AUDIT), Alias::new(relation)))
            .and_where(Expr::col((key.clone(), Alias::new("chain"))).eq(chain))
            .and_where(
                Expr::col(Alias::new("chain_seq"))
                    .eq(Expr::col((key.clone(), Alias::new("chain_seq")))),
            )
            .and_where(Expr::col((key.clone(), Alias::new("position"))).lte(served))
            .and_where(Expr::col((key.clone(), Alias::new(MEMBER))).eq(member))
            .to_owned()
    };
    let mut by_key = in_chain(RECORD, "system", false)
        .and_where(Expr::col(Alias::new("chain")).eq("system"))
        .to_owned();
    by_key
        .union(
            UnionType::All,
            in_chain(ACCESS_LOG_BY_KEY, "access_log", false),
        )
        .union(
            UnionType::All,
            in_chain(ACCESS_LOG_MEMBER_BY_KEY, "access_log", true),
        )
        .offset(0);
    by_key
}

/// The columns of a record past its keys.
fn record_columns() -> impl Iterator<Item = &'static str> {
    RECORD_COLUMNS
        .into_iter()
        .filter(|column| !KEYS.contains(column))
}

/// The keys of the first `first` access-log records `condition` selects,
/// newest first, read from each half of `access_log_search` through its time
/// index: a record is stored at the instant it records, so the search's
/// order is its instant and then its position.
fn access_log_page(condition: Cond, first: u64) -> SelectStatement {
    let half = |function: &str, member: bool, condition: Cond| {
        // NOTE: our own design (#5968), a page reads only the entries the chainer linked.
        let linked = Expr::col(Alias::new("chain_seq")).is_not_null();
        Query::select()
            .column(Alias::new("chain_seq"))
            .column(Alias::new("recorded_at"))
            .expr_as(Expr::val(member), Alias::new(MEMBER))
            .from_function(
                sea_query::Func::cust(Alias::new(function)),
                Alias::new(ACCESS_LOG_CANDIDATES),
            )
            .cond_where(condition)
            .and_where(linked)
            .order_by(Alias::new("recorded_at"), Order::Desc)
            .order_by(Alias::new("chain_seq"), Order::Desc)
            .limit(first)
            .to_owned()
    };
    let candidate = Alias::new("access_log_candidate");
    let [entries, members] = ACCESS_LOG_HALVES;
    let mut halves = Query::select();
    halves
        .column(Asterisk)
        .from_subquery(half(entries, false, condition.clone()), candidate.clone())
        .union(
            UnionType::All,
            Query::select()
                .column(Asterisk)
                .from_subquery(half(members, true, condition), candidate.clone())
                .to_owned(),
        );
    let candidates = Query::select()
        .column(Alias::new("chain_seq"))
        .column(Alias::new("recorded_at"))
        .column(Alias::new(MEMBER))
        .from_subquery(halves, candidate.clone())
        .order_by(Alias::new("recorded_at"), Order::Desc)
        .order_by(Alias::new("chain_seq"), Order::Desc)
        .limit(first)
        .to_owned();
    // NOTE: our own design (#6320), an entry is stored at the instant it records.
    let mut page = Query::select();
    page.expr_as(Expr::cust("'access_log'::text"), Alias::new("chain"))
        .column((candidate.clone(), Alias::new("chain_seq")))
        .column((candidate.clone(), Alias::new("recorded_at")))
        .expr_as(
            Expr::col((candidate.clone(), Alias::new("recorded_at"))),
            Alias::new("stored_at"),
        )
        .column((candidate.clone(), Alias::new(MEMBER)))
        .from_subquery(candidates, candidate.clone());
    within_chain(&mut page, None).limit(first);
    page
}

/// `select` ordered as the search orders the records of one chain, its
/// columns those of `relation`.
fn within_chain<'a>(
    select: &'a mut SelectStatement,
    relation: Option<&Alias>,
) -> &'a mut SelectStatement {
    for column in ["recorded_at", "stored_at", "chain_seq"] {
        match relation {
            Some(relation) => select.order_by((relation.clone(), Alias::new(column)), Order::Desc),
            None => select.order_by(Alias::new(column), Order::Desc),
        };
    }
    select
}

/// `select` ordered as the search orders its records, newest first.
pub(super) fn newest_first_of(select: &mut SelectStatement) -> &mut SelectStatement {
    select
        .order_by(Alias::new("recorded_at"), Order::Desc)
        .order_by(Alias::new("stored_at"), Order::Desc)
        .order_by(Alias::new("chain"), Order::Desc)
        .order_by(Alias::new("chain_seq"), Order::Desc)
}
