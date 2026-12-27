// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement an AQL query over the access log runs (#5131), over
//! `audit.access_log_record`.
//!
//! A path the store keeps as a search column reads the column, so a condition
//! on the EHR and the time of an entry is served by the `(ehr_id,
//! time_recorded)` index; any other path reads the stored canonical form, and
//! one that crosses a list reads the element the row or the clause has opened
//! ([`super::elements`]). For the
//! person, a path the subject view leaves out reads as absent, so a condition
//! can no more test it than a column can show it (EHDS Art. 9(2),
//! `docs/law/eu/ehds/text.html`). No openEHR spec governs AQL over the access
//! log: our own design.

use jiff::Timestamp;
use openehr_query::lexer::CompOp;
use sea_query::{
    Alias, Asterisk, Expr, ExprTrait, Order, PostgresQueryBuilder, Query, SelectStatement,
    UnionType,
};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};

use super::elements::{self, Opened};
use super::part::Part;
use super::path::{Leaf, LogList, LogPath};
use super::{LogCondition, LogPlan, LogQueryError, LogValue, feature};
use crate::access_log::view::{LogReader, Restrictions, subject_withholds};
use crate::aql::error::AqlError;
use crate::aql::ir::{ParamValue, Params};
use crate::aql::sql::expr::aql_like_to_sql;
use crate::ids::EhrId;

/// The alias of the record table in the statement.
const RECORD: &str = "r";

/// Whom a statement reads the log for, and which page of it.
#[derive(Debug, Clone, Copy)]
pub struct LogScope<'a> {
    /// The reader, whose view decides what a path reaches.
    pub reader: LogReader,
    /// The access policy's restrictions of the subject view (EHDS Art. 9(3)).
    pub restrictions: &'a Restrictions,
    /// The EHRs whose entries are read; empty with no [`Self::person`] reads
    /// every entry.
    pub ehrs: &'a [EhrId],
    /// The `PERSON` whose own entries are read beside those of the EHRs: the
    /// members that name them ([`crate::access_log::member`]).
    pub person: Option<uuid::Uuid>,
    /// The most entries answered.
    pub limit: Option<i64>,
    /// The entries skipped.
    pub offset: Option<i64>,
}

/// How a value read for a path compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
    /// As text.
    Text,
    /// The text of a number in the canonical form, cast to compare.
    Number,
    /// The text of a boolean in the canonical form, cast to compare.
    Boolean,
    /// A `timestamptz` search column.
    Instant,
}

/// The search columns the record row keeps, by the entry path each holds.
const COLUMNS: &[(&[&str], &str, Typed)] = &[
    (&["uid", "value"], "uid", Typed::Text),
    (&["time_recorded", "value"], "time_recorded", Typed::Instant),
    (&["ehr_id", "value"], "ehr_id", Typed::Text),
    (
        &["action", "defining_code", "terminology_id", "value"],
        "action_terminology",
        Typed::Text,
    ),
    (
        &["action", "defining_code", "code_string"],
        "action_code",
        Typed::Text,
    ),
    (
        &[
            "outcome",
            "result",
            "defining_code",
            "terminology_id",
            "value",
        ],
        "result_terminology",
        Typed::Text,
    ),
    (
        &["outcome", "result", "defining_code", "code_string"],
        "result_code",
        Typed::Text,
    ),
    (
        &["accessor", "party", "external_ref", "id", "value"],
        "party_id",
        Typed::Text,
    ),
];

/// Where a path's values are read.
enum Reach {
    /// A search column.
    Column(&'static str, Typed),
    /// The canonical form, at one value: the part that holds it, and the
    /// path in it.
    Single(&'static str, String),
    /// The canonical form, through a list: the part that holds it.
    Many(Part),
    /// Nowhere the reader may see.
    Withheld,
}

impl LogScope<'_> {
    /// How many entries, the first in the order asked for, hold the page: all
    /// up to its end. `None` for a scope that is not limited.
    pub(super) fn page_end(&self) -> Option<i64> {
        let skipped = self.offset.filter(|offset| *offset > 0).unwrap_or(0);
        self.limit.map(|limit| limit.saturating_add(skipped))
    }
}

/// The statement `plan` runs for `scope`, its values bound from `params`.
///
/// The entries of a person's EHRs and those that name their `PERSON` are two
/// lookups, each with the order and the end of the page, whose rows are merged:
/// under one condition for both, neither index would hold the order asked for.
///
/// # Errors
/// [`AqlError::Feature`] for a value of another type than its path's, a
/// `LIKE` on a path that is no string, or an unbound parameter.
pub fn statement(
    plan: &LogPlan,
    params: &Params,
    scope: &LogScope<'_>,
) -> Result<(String, SqlxValues), AqlError> {
    let builder = Builder {
        reader: scope.reader,
        restrictions: scope.restrictions,
        params,
    };
    let ehr_id = || Expr::col((Alias::new(RECORD), Alias::new("ehr_id")));
    let ehrs = match scope.ehrs {
        [] => None,
        [one] => Some(ehr_id().eq(one.0)),
        many => Some(ehr_id().is_in(many.iter().map(|ehr| ehr.0))),
    };
    // NOTE: our own design, a member that names a PERSON has it as its subject, whose index reads
    // it; the member of an EHR has the same subject and no class.
    let person = scope.person.map(|person| {
        Expr::cust("r.member_class = 'PERSON'").and(column("member_subject").eq(person.to_string()))
    });
    let mut select = match (ehrs, person) {
        (Some(ehrs), Some(person)) => {
            let first = builder.lookup(plan, Some(ehrs), Keys::Selected)?;
            let second = builder.lookup(plan, Some(person), Keys::Selected)?;
            let page = |mut lookup: SelectStatement| {
                paged(&mut lookup, scope.page_end(), None);
                lookup
            };
            let mut merged = Query::select();
            merged
                .column(Asterisk)
                .from_subquery(page(first), Alias::new("own"))
                .union(UnionType::All, page(second));
            for (at, order) in directions(plan).into_iter().enumerate() {
                merged.order_by(Alias::new(key_name(at)), order);
            }
            for at in 0..elements::selected(plan, scope.reader, scope.restrictions).len() {
                merged.order_by(Alias::new(elements::place_column(at)), Order::Asc);
            }
            merged
        }
        (about, None) | (None, about) => builder.lookup(plan, about, Keys::Read)?,
    };
    paged(&mut select, scope.limit, scope.offset);
    Ok(select.build_sqlx(PostgresQueryBuilder))
}

/// Cuts `select` to the `limit` entries after the first `offset`.
fn paged(select: &mut SelectStatement, limit: Option<i64>, offset: Option<i64>) {
    if let Some(limit) = limit.and_then(|limit| u64::try_from(limit).ok()) {
        select.limit(limit);
    }
    if let Some(offset) = offset.and_then(|offset| u64::try_from(offset).ok()) {
        select.offset(offset);
    }
}

/// How a lookup orders its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keys {
    /// By the keys as it reads them.
    Read,
    /// By the keys it also selects, as [`key_name`] names each, so its rows
    /// merge with those of another lookup.
    Selected,
}

/// The name of the sort key at `at` of a lookup that selects its keys.
fn key_name(at: usize) -> String {
    format!("sort_{at}")
}

/// The direction of each sort key of `plan`, the entry id's last.
fn directions(plan: &LogPlan) -> Vec<Order> {
    let mut orders: Vec<Order> = plan
        .order
        .iter()
        .map(|(_, descending)| direction(*descending))
        .collect();
    if orders.is_empty() {
        orders.push(Order::Desc);
    }
    // NOTE: our own design (#5968), the entry id breaks a tie, which the (ehr_id, time_recorded,
    // id) index keeps in order, so a person's lookup by time reads the index in order.
    let tie = orders.last().cloned().unwrap_or(Order::Desc);
    orders.push(tie);
    orders
}

/// The column `name` of the record table, as the entry's path reads it: a
/// digest in lower-case hexadecimal and the uid as text, though the row keeps
/// them as bytes and a uuid (#5714).
fn column(name: &str) -> Expr {
    match name {
        "content_digest" => Expr::cust(format!("encode({RECORD}.{name}, 'hex')")),
        "uid" => Expr::cust(format!("{RECORD}.uid::text")),
        // NOTE: our own design (#5784), the uuid column keeps a canonical EHR id and the entry
        // keeps any other, so the id reads from the one that holds it.
        "ehr_id" => Expr::cust("coalesce(r.ehr_id::text, r.content::jsonb #>> '{ehr_id,value}')"),
        _ => Expr::col((Alias::new(RECORD), Alias::new(name))),
    }
}

/// The sort order `descending` names.
fn direction(descending: bool) -> Order {
    if descending { Order::Desc } else { Order::Asc }
}

/// The condition builder for one reader.
struct Builder<'a> {
    /// The reader.
    reader: LogReader,
    /// The policy's restrictions of the subject view.
    restrictions: &'a Restrictions,
    /// The bound parameters.
    params: &'a Params,
}

impl Builder<'_> {
    /// The entries `plan` selects of those `about` holds for, every entry with
    /// none, in the plan's order.
    fn lookup(
        &self,
        plan: &LogPlan,
        about: Option<Expr>,
        keys: Keys,
    ) -> Result<SelectStatement, AqlError> {
        let mut select = Query::select();
        select
            .column((Alias::new(RECORD), Alias::new("chain_seq")))
            .expr(Expr::cust(crate::access_log::store::entry_parts!()))
            .expr_as(column("content_digest"), Alias::new("content_digest"))
            .from_as(
                (Alias::new("audit"), Alias::new("access_log_record")),
                Alias::new(RECORD),
            )
            .and_where(column("record_type").eq("ACCESS_LOG_ENTRY"));
        if let Some(about) = about {
            select.and_where(about);
        }
        let opened = self.open(
            &mut select,
            elements::selected(plan, self.reader, self.restrictions),
            &[],
            ("l", false),
        )?;
        if let Some(filter) = &plan.filter {
            select.and_where(self.clause(filter, &opened, "w")?);
        }
        let mut read: Vec<Expr> = plan.order.iter().map(|(path, _)| self.key(path)).collect();
        if read.is_empty() {
            read.push(column("time_recorded"));
        }
        read.push(column("entry_id"));
        for (at, (key, order)) in read.into_iter().zip(directions(plan)).enumerate() {
            match keys {
                Keys::Read => {
                    select.order_by_expr(key, order);
                }
                Keys::Selected => {
                    let name = key_name(at);
                    select.expr_as(key, Alias::new(name.as_str()));
                    select.order_by(Alias::new(name), order);
                }
            }
        }
        // NOTE: our own design (#8439), the rows of one entry keep the order of its lists, so a
        // page ends and the next begins at the same row.
        for (at, list) in opened.iter().enumerate() {
            let name = Alias::new(elements::place_column(at));
            select.expr_as(
                Expr::col((Alias::new(&list.alias), Alias::new("n"))),
                name.clone(),
            );
            select.order_by(name, Order::Asc);
        }
        Ok(select)
    }

    /// The `WHERE` clause `filter`, its tests of one list reading one element:
    /// the one the row reads when it is in `opened`, else some element of it,
    /// opened under an alias of `prefix`.
    fn clause(
        &self,
        filter: &LogCondition,
        opened: &[Opened],
        prefix: &str,
    ) -> Result<Expr, AqlError> {
        let withheld = |path: &LogPath| matches!(self.reach(path), Reach::Withheld);
        let lists = elements::tested(filter, opened, &withheld);
        if lists.is_empty() {
            return self.condition(filter, opened);
        }
        let mut some = one_row();
        let bound = self.open(&mut some, lists, opened, (prefix, true))?;
        some.and_where(self.condition(filter, &bound)?);
        Ok(Expr::exists(some))
    }

    /// Joins to `select` an element of each list of `lists`, under an alias of
    /// the prefix given, and returns `held` with them, marked as opened by the
    /// clause alone when `tested`.
    ///
    /// The predicate of a list reads the element before it is kept, and a list
    /// below that element in an `EXISTS` of its own, so the predicate holds
    /// when some item of that list meets it.
    fn open(
        &self,
        select: &mut SelectStatement,
        lists: Vec<LogList>,
        held: &[Opened],
        (prefix, tested): (&str, bool),
    ) -> Result<Vec<Opened>, AqlError> {
        let mut opened = held.to_vec();
        for (at, list) in lists.into_iter().enumerate() {
            let alias = format!("{prefix}{at}");
            let kept = match list.held_to() {
                Some((predicate, bare)) => {
                    // The bare list comes first, so a path of the predicate reads this element.
                    let mut within = vec![Opened {
                        list: bare,
                        alias: elements::unheld(&alias),
                        tested: false,
                    }];
                    within.extend(opened.iter().cloned());
                    Some(self.clause(predicate, &within, &format!("{alias}_"))?)
                }
                None => None,
            };
            let outer = elements::innermost(&opened, &list.steps, &list.predicates);
            let (data, rest) = if let Some((outer, rest)) = outer {
                (element(outer), rest)
            } else {
                let part = Part::of(list.steps.first().map(String::as_str)).sql();
                (Expr::cust(part), list.steps.as_slice())
            };
            elements::join(select, data, rest, &alias, kept);
            opened.push(Opened {
                list,
                alias,
                tested,
            });
        }
        Ok(opened)
    }

    /// Where `path` is read for this reader.
    fn reach(&self, path: &LogPath) -> Reach {
        let names = path.names();
        if self.reader == LogReader::Person && subject_withholds(&names, self.restrictions) {
            return Reach::Withheld;
        }
        if let Some((_, name, typed)) = COLUMNS.iter().find(|(steps, ..)| *steps == names) {
            return Reach::Column(name, *typed);
        }
        let part = Part::of(path.steps.first().map(String::as_str));
        if !path.lists.is_empty() {
            return Reach::Many(part);
        }
        Reach::Single(part.sql(), format!("{{{}}}", path.steps.join(",")))
    }

    /// The SQL of `condition`, over the elements `held` has opened.
    fn condition(&self, condition: &LogCondition, held: &[Opened]) -> Result<Expr, AqlError> {
        Ok(match condition {
            LogCondition::Constant(constant) => truth(*constant),
            LogCondition::Not(inner) => self.condition(inner, held)?.not(),
            LogCondition::And(left, right) => self
                .condition(left, held)?
                .and(self.condition(right, held)?),
            LogCondition::Or(left, right) => {
                self.condition(left, held)?.or(self.condition(right, held)?)
            }
            LogCondition::Exists(path) => self.exists(path, held)?,
            LogCondition::Compare { path, op, value } => {
                self.test(path, held, |operand, typed| {
                    self.compare(path, operand, typed, *op, value)
                })?
            }
            LogCondition::Like { path, pattern } => self.test(path, held, |operand, typed| {
                self.like(path, operand, typed, pattern)
            })?,
            LogCondition::Matches { path, values } => self.test(path, held, |operand, typed| {
                values
                    .iter()
                    .map(|value| self.compare(path, operand.clone(), typed, CompOp::Eq, value))
                    .reduce(|any, next| Ok(any?.or(next?)))
                    .unwrap_or_else(|| Ok(truth(false)))
            })?,
        })
    }

    /// `EXISTS path`: whether the reader sees a value at `path`, below the
    /// elements the row reads, and whatever the other tests of the clause read.
    ///
    /// # Errors
    /// [`AqlError`] from a predicate on a step.
    fn exists(&self, path: &LogPath, held: &[Opened]) -> Result<Expr, AqlError> {
        let part = match self.reach(path) {
            Reach::Withheld => return Ok(truth(false)),
            Reach::Column(name, _) => return Ok(column(name).is_not_null()),
            Reach::Single(part, steps) => {
                return Ok(Expr::cust_with_values(
                    format!("({part} #> $1::text[]) IS NOT NULL"),
                    [steps],
                ));
            }
            Reach::Many(part) => part,
        };
        let row: Vec<Opened> = held.iter().filter(|o| !o.tested).cloned().collect();
        let of_row = elements::innermost(&row, &path.steps, &path.predicates);
        let depth = of_row.map_or(0, |(list, _)| list.list.steps.len());
        if path.predicates.iter().any(|(at, _)| *at > depth) {
            let mut lists: Vec<LogList> = path.crossed().collect();
            lists.retain(|list| !row.iter().any(|opened| opened.list == *list));
            let mut some = one_row();
            let bound = self.open(&mut some, lists, &row, ("x", false))?;
            let value = match elements::innermost(&bound, &path.steps, &path.predicates) {
                Some((list, [])) => element(list),
                Some((list, rest)) => Expr::cust_with_exprs(
                    "($1 #> ($2)::text[])",
                    [element(list), Expr::val(format!("{{{}}}", rest.join(",")))],
                ),
                None => return Err(unopened()),
            };
            some.and_where(value.is_not_null());
            return Ok(Expr::exists(some));
        }
        Ok(match of_row {
            Some((list, [])) => element(list).is_not_null(),
            Some((list, rest)) => Expr::cust_with_exprs(
                "coalesce(jsonb_path_exists($1, ($2)::jsonpath), FALSE)",
                [element(list), Expr::val(elements::json_path(rest))],
            ),
            None => Expr::cust_with_values(
                format!("jsonb_path_exists({}, $1::jsonpath)", part.sql()),
                [elements::json_path(&path.steps)],
            ),
        })
    }

    /// The test `on` builds over `path`'s value, of the element `held` has opened
    /// when the path goes through a list.
    fn test(
        &self,
        path: &LogPath,
        held: &[Opened],
        on: impl Fn(Expr, Typed) -> Result<Expr, AqlError>,
    ) -> Result<Expr, AqlError> {
        let typed = typed_leaf(path.leaf);
        Ok(match self.reach(path) {
            // NOTE: EHDS Art. 9(2), what the subject view leaves out reads as absent.
            Reach::Withheld => on(Expr::cust("NULL::text"), typed)?,
            Reach::Column(name, column_typed) => on(column(name), column_typed)?,
            Reach::Single(part, steps) => on(
                Expr::cust_with_values(format!("({part} #>> $1::text[])"), [steps]),
                typed,
            )?,
            Reach::Many(_) => {
                let Some((list, rest)) = elements::innermost(held, &path.steps, &path.predicates)
                else {
                    return Err(unopened());
                };
                on(
                    Expr::cust_with_exprs(
                        "($1 #>> ($2)::text[])",
                        [element(list), Expr::val(format!("{{{}}}", rest.join(",")))],
                    ),
                    typed,
                )?
            }
        })
    }

    /// `operand op value`, `operand` read as `typed`.
    fn compare(
        &self,
        path: &LogPath,
        operand: Expr,
        typed: Typed,
        op: CompOp,
        value: &LogValue,
    ) -> Result<Expr, AqlError> {
        let value = self.value(value)?;
        // NOTE: our own design (#5784), a canonical EHR id is only ever kept in the uuid column, so
        // equality with one reads the column and its index.
        if op == CompOp::Eq
            && matches!(self.reach(path), Reach::Column("ehr_id", _))
            && let ParamValue::Str(text) = value
            && let Some(id) = crate::access_log::stored_form::column_uuid(text)
        {
            return Ok(Expr::col((Alias::new(RECORD), Alias::new("ehr_id"))).eq(id));
        }
        // NOTE: our own design (#7552), the accessing party is keyed in the token index, so an
        // equality narrows through the index and the column decides.
        if op == CompOp::Eq
            && matches!(self.reach(path), Reach::Column("party_id", _))
            && let ParamValue::Str(text) = value
        {
            return Ok(Expr::col((Alias::new(RECORD), Alias::new("party_id")))
                .eq(text.clone())
                .and(Expr::cust_with_values(
                    format!(
                        "audit.record_keys({RECORD}.search_tokens, {RECORD}.request_id, \
                         {RECORD}.resource_id, {RECORD}.principal, {RECORD}.party_id) \
                         @> audit.search_key(4, $1)"
                    ),
                    [text.clone()],
                )));
        }
        let mismatch = |expected| {
            feature(LogQueryError::TypeMismatch {
                path: path.text.clone(),
                expected,
            })
        };
        let mut op = op;
        let (left, right) = match (typed, value) {
            (Typed::Instant, ParamValue::Str(text)) => {
                text.parse::<Timestamp>()
                    .map_err(|_unparsed: jiff::Error| {
                        mismatch("an ISO 8601 date-time with an offset")
                    })?;
                let text = match crate::stored_time::comparison(op, text) {
                    Some((exact, text)) => {
                        op = exact;
                        text
                    }
                    None => text.clone(),
                };
                (operand, Expr::cust_with_values("($1)::timestamptz", [text]))
            }
            (Typed::Instant, _) => return Err(mismatch("an ISO 8601 date-time with an offset")),
            (Typed::Number, ParamValue::Int(number)) => (cast(operand, typed), Expr::val(*number)),
            (Typed::Number, ParamValue::Real(number)) => (cast(operand, typed), Expr::val(*number)),
            (Typed::Number, _) => return Err(mismatch("a number")),
            (Typed::Boolean, ParamValue::Bool(flag)) => (cast(operand, typed), Expr::val(*flag)),
            (Typed::Boolean, _) => return Err(mismatch("true or false")),
            (Typed::Text, ParamValue::Str(text)) => (operand, Expr::val(text.clone())),
            (Typed::Text, _) => return Err(mismatch("a string")),
        };
        Ok(Expr::cust_with_exprs(comparison(op), [left, right]))
    }

    /// `operand LIKE pattern`, the AQL pattern read into SQL's.
    fn like(
        &self,
        path: &LogPath,
        operand: Expr,
        typed: Typed,
        pattern: &LogValue,
    ) -> Result<Expr, AqlError> {
        let ParamValue::Str(pattern) = self.value(pattern)? else {
            return Err(feature(LogQueryError::TypeMismatch {
                path: path.text.clone(),
                expected: "a string pattern",
            }));
        };
        if path.leaf != Leaf::Text {
            return Err(feature(LogQueryError::TypeMismatch {
                path: path.text.clone(),
                expected: "a number or boolean, never a pattern",
            }));
        }
        // NOTE: QUERY §LIKE, a date-time matches by its string representation.
        let operand = if typed == Typed::Instant {
            let part = Part::of(path.steps.first().map(String::as_str)).sql();
            Expr::cust_with_values(
                format!("({part} #>> $1::text[])"),
                [format!("{{{}}}", path.steps.join(","))],
            )
        } else {
            operand
        };
        Ok(Expr::cust_with_exprs(
            "$1 LIKE $2 ESCAPE '\\'",
            [operand, Expr::val(aql_like_to_sql(pattern))],
        ))
    }

    /// The value `value` stands for.
    fn value<'v>(&'v self, value: &'v LogValue) -> Result<&'v ParamValue, AqlError> {
        match value {
            LogValue::Literal(literal) => Ok(literal),
            LogValue::Parameter(name) => self
                .params
                .get(name)
                .ok_or_else(|| feature(LogQueryError::UnboundParameter(name.clone()))),
        }
    }

    /// The `ORDER BY` expression of `path`.
    fn key(&self, path: &LogPath) -> Expr {
        let typed = typed_leaf(path.leaf);
        match self.reach(path) {
            Reach::Column(name, _) => column(name),
            Reach::Single(part, steps) => cast(
                Expr::cust_with_values(format!("({part} #>> $1::text[])"), [steps]),
                typed,
            ),
            // NOTE: our own design, a key the reader may not see orders as an absent value.
            Reach::Withheld | Reach::Many(_) => Expr::cust("NULL::text"),
        }
    }
}

/// A statement that selects `1` once, for lists to be joined to.
fn one_row() -> SelectStatement {
    let mut one = Query::select();
    one.expr(Expr::val(1));
    let mut select = Query::select();
    select
        .expr(Expr::val(1))
        .from_subquery(one, Alias::new("one"));
    select
}

/// The refusal of a read of a list the statement has not opened, a lowering
/// defect.
fn unopened() -> AqlError {
    feature(LogQueryError::Unsupported(
        "test of a list its clause has not opened",
    ))
}

/// The element `list` opened, as jsonb.
fn element(list: &Opened) -> Expr {
    Expr::col((Alias::new(&list.alias), Alias::new("v")))
}

/// The comparison type of a path read from the canonical form.
fn typed_leaf(leaf: Leaf) -> Typed {
    match leaf {
        Leaf::Number => Typed::Number,
        Leaf::Boolean => Typed::Boolean,
        Leaf::Text | Leaf::Object => Typed::Text,
    }
}

/// `operand`, text of the canonical form, cast to the type it compares as.
fn cast(operand: Expr, typed: Typed) -> Expr {
    match typed {
        Typed::Number => Expr::cust_with_exprs("($1)::numeric", [operand]),
        Typed::Boolean => Expr::cust_with_exprs("($1)::boolean", [operand]),
        Typed::Text | Typed::Instant => operand,
    }
}

/// The SQL comparison of `op` between the expressions `$1` and `$2`.
fn comparison(op: CompOp) -> &'static str {
    match op {
        CompOp::Eq => "$1 = $2",
        CompOp::Ne => "$1 <> $2",
        CompOp::Gt => "$1 > $2",
        CompOp::Ge => "$1 >= $2",
        CompOp::Lt => "$1 < $2",
        CompOp::Le => "$1 <= $2",
    }
}

/// The constant `value`.
fn truth(value: bool) -> Expr {
    Expr::cust(if value { "TRUE" } else { "FALSE" })
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;
    use uuid::Uuid;

    use super::*;
    use crate::aql::access_log::plan;

    fn sql(aql: &str, reader: LogReader, ehrs: &[EhrId]) -> String {
        let plan = plan(&parse_str(aql).expect("parses"))
            .expect("plans")
            .expect("a log query");
        let scope = LogScope {
            reader,
            restrictions: &Restrictions::default(),
            ehrs,
            person: None,
            limit: Some(10),
            offset: None,
        };
        statement(&plan, &Params::default(), &scope)
            .expect("builds")
            .0
    }

    /// A selected list is opened once, its rows in the order of the list, and
    /// the condition reads the element the row shows (#8439).
    #[test]
    fn a_selected_list_is_opened_once() {
        let text = sql(
            "SELECT l/items/version_id/value, l/items/rm_type FROM ACCESS_LOG_ENTRY l \
             WHERE l/items/rm_type = 'COMPOSITION'",
            LogReader::Reviewer,
            &[],
        );
        assert_eq!(text.matches("jsonb_path_query(").count(), 1, "{text}");
        assert!(!text.contains("EXISTS"), "{text}");
        assert!(text.contains(r#""list_0" ASC"#), "{text}");
    }

    /// The tests of a list no column reads hold for one element together, and
    /// add no row (#8439).
    #[test]
    fn the_tests_of_an_unselected_list_read_one_element() {
        let text = sql(
            "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l \
             WHERE l/items/rm_type = 'COMPOSITION' AND l/items/was_delivered = true",
            LogReader::Reviewer,
            &[],
        );
        assert_eq!(text.matches("jsonb_path_query(").count(), 1, "{text}");
        assert_eq!(text.matches("EXISTS").count(), 1, "{text}");
        assert!(!text.contains("list_0"), "{text}");
    }

    #[test]
    fn the_ehr_and_time_read_the_indexed_columns() {
        let ehr = EhrId(Uuid::nil());
        let text = sql(
            "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value >= \
             '2026-11-01T00:00:00Z'",
            LogReader::Person,
            &[ehr],
        );
        assert!(text.contains(r#""r"."ehr_id" = $2"#), "{text}");
        assert!(
            text.contains(r#""r"."time_recorded" >= ($3)::timestamptz"#),
            "{text}"
        );
        assert!(
            text.contains(r#"ORDER BY "r"."time_recorded" DESC"#),
            "{text}"
        );
    }

    /// A person with an EHR and a `PERSON` has a lookup for each, with the order
    /// and the end of the page in both, merged into the page.
    #[test]
    fn a_person_and_their_ehr_are_two_lookups_of_one_page() {
        let aql = "SELECT l FROM ACCESS_LOG_ENTRY l";
        let plan = plan(&parse_str(aql).expect("parses"))
            .expect("plans")
            .expect("a log query");
        let ehrs = [EhrId(Uuid::from_u128(1))];
        let scope = LogScope {
            reader: LogReader::Person,
            restrictions: &Restrictions::default(),
            ehrs: &ehrs,
            person: Some(Uuid::from_u128(2)),
            limit: Some(10),
            offset: Some(20),
        };
        let (text, values) = statement(&plan, &Params::default(), &scope).expect("builds");
        let order = r#"ORDER BY "sort_0" DESC, "sort_1" DESC LIMIT"#;
        assert_eq!(text.matches(order).count(), 3, "{text}");
        assert_eq!(text.matches(" OFFSET ").count(), 1, "{text}");
        let (own, named) = text.split_once("UNION ALL").expect("two lookups");
        assert!(own.contains(r#""r"."ehr_id" = $"#), "{text}");
        assert!(!own.contains("member_class = 'PERSON'"), "{text}");
        assert!(named.contains("r.member_class = 'PERSON'"), "{text}");
        assert!(!named.contains(r#""r"."ehr_id" = $"#), "{text}");
        let ends = values
            .0
            .0
            .iter()
            .filter(|value| **value == sea_query::Value::from(30_u64))
            .count();
        assert_eq!(ends, 2, "each lookup reads to the end of the page: {text}");
    }

    #[test]
    fn a_withheld_path_reads_as_absent_for_the_person() {
        let aql = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/accessor/credential/subject = 'dr'";
        let person = sql(aql, LogReader::Person, &[EhrId(Uuid::nil())]);
        assert!(person.contains("NULL::text = $"), "{person}");
        let reviewer = sql(aql, LogReader::Reviewer, &[]);
        assert!(reviewer.contains("#>> $"), "{reviewer}");
    }

    #[test]
    fn a_list_is_tested_member_by_member() {
        let text = sql(
            "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/items/rm_type = 'COMPOSITION'",
            LogReader::Reviewer,
            &[],
        );
        assert!(text.contains("jsonb_path_query"), "{text}");
    }

    #[test]
    fn a_value_of_another_type_is_refused() {
        let plan = plan(
            &parse_str("SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value > 3")
                .expect("parses"),
        )
        .expect("plans")
        .expect("a log query");
        let scope = LogScope {
            reader: LogReader::Reviewer,
            restrictions: &Restrictions::default(),
            ehrs: &[],
            person: None,
            limit: None,
            offset: None,
        };
        assert!(statement(&plan, &Params::default(), &scope).is_err());
    }
}
