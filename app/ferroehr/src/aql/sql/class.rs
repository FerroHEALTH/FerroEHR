// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a stored value compares and orders: by the class of what is stored.
//!
//! A path that ends on the value of an `ELEMENT`, or on the `value` below it,
//! may hold any data value, so the class is known per row alone, by the `_type`
//! of the data value (QUERY master03 §Dates and Times: the type of a date/time
//! string is "inferred … from the context (metadata associated with the path)").
//! This module is the one place that says which class a value has and what is
//! compared of it; `=`, `!=`, `<`, `>`, `matches`, `ORDER BY`, `MIN`, `MAX` and
//! a comparison of two paths all read a mixed-type (`Raw`) leaf through [`key`].
//!
//! | class | values | compared by |
//! |---|---|---|
//! | number | a JSON number; a whole `DV_QUANTITY`, `DV_COUNT`, `DV_PROPORTION`, `DV_ORDINAL`, `DV_SCALE`, `DV_DURATION` | its magnitude or value (RM `data_types` master06) |
//! | date | a whole `DV_DATE` or `DV_DATE_TIME`, and its `value` | its instant (RM `data_types` master07) |
//! | time | a whole `DV_TIME`, and its `value` | its instant on one day, its offset applied |
//! | text | any other JSON string; a whole text, URI, code or identifier | its text |
//! | flag | a JSON Boolean, a whole `DV_BOOLEAN` | its Boolean |
//!
//! Values of two classes have no order together: a comparison of them is
//! unknown, so it keeps no row under `=`, `!=` or `NOT`. The text defines the
//! operators for primitives and `Ordered` types only (§ORDER BY); the unknown
//! answer, and the order of the classes in `ORDER BY`, `MIN` and `MAX`, are our
//! own design. One pair is known: a number, a Boolean and a whole duration equal
//! the string they are written as ([`Texts::Written`]).
//!
//! Two whole values compare only where the RM says they do (`DV_ORDERED`
//! `is_strictly_comparable_to`): of one type, a `DV_QUANTITY` of the same units
//! and units system, a `DV_PROPORTION` of the same `type` ([`Key::Measure`]).
//! The class text names no condition for two `DV_ORDINAL`s. A bare number has no
//! unit, so a whole value compares with it by its magnitude, and `ORDER BY`,
//! `MIN` and `MAX` order by the magnitude too: no unit is converted.
//!
//! Two times that both carry an offset compare on one timeline: RM `data_types`
//! master07 §Requirements asks for the offset so that times in different
//! timezones "are comparable", and §General Approach says it places them "on the
//! same timeline". `DV_TIME.magnitude` does not name the offset. A time without
//! one is a local time of the session, as a date-time is, and none wraps at
//! midnight: our own design.
//!
//! A whole text compares by its string: our own design, for AQL says nothing of
//! it. §LIKE is the nearest text: it admits a path to data that "has a String
//! representation" and says that a pattern without a wildcard "acts like the `=`
//! (equal) operator".

use std::collections::BTreeSet;

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait as _};

use crate::aql::ir::{Coercion, PathTarget};

use super::ValueMode;
use super::coerce::{is_number, numeric_cast};
use super::expr::{binoper, call, cast};
use super::listed::{SetElement, in_hidden_set};

/// What a comparison or an order reads of a mixed-type leaf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    /// The number of a value of the number class.
    Number,
    /// The instant of a date/time of the kinds given.
    Moment(TemporalKinds),
    /// The text of the values [`Texts`] names.
    Text(Texts),
    /// The Boolean of a value of the flag class.
    Flag,
    /// What the number or the instant of a whole value measures, equal for two
    /// that are strictly comparable; `NULL` for a primitive value.
    Measure,
    /// The amount `SUM` and `AVG` add; any other value fails the statement.
    Amount,
    /// The record `MIN` and `MAX` compare, which [`extreme_answer`] reads back.
    Extreme,
}

/// Which values a text key reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Texts {
    /// The text class alone, which `<` and `>` compare.
    Strings,
    /// The text class, and a JSON number, a Boolean or a whole duration as it is
    /// written, which `=`, `!=` and `matches` compare with a string (#6090).
    Written,
    /// The text class and the flags, the last key of `ORDER BY`.
    Sorted,
}

/// The whole date/time values a temporal key reads (RM `data_types` master07
/// §Date/Time package).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TemporalKinds {
    /// A `DV_DATE` or a `DV_DATE_TIME`, which a date or date-time compares with.
    Date,
    /// A `DV_TIME`, which a time compares with.
    Time,
    /// All three: the ORDER BY key, and a literal that may be a date and a time.
    Any,
}

impl TemporalKinds {
    /// The `_type` of each value the kinds read.
    const fn types(self) -> &'static [&'static str] {
        match self {
            Self::Date => &["DV_DATE", "DV_DATE_TIME"],
            Self::Time => &["DV_TIME"],
            Self::Any => &DATE_TIME_TYPES,
        }
    }

    /// The kinds, each of which reads a text in its own way ([`reading`]).
    const fn each(self) -> &'static [Self] {
        match self {
            Self::Date => &[Self::Date],
            Self::Time => &[Self::Time],
            Self::Any => &[Self::Date, Self::Time],
        }
    }
}

/// The SQL that reads the text `text` as a date/time of `kinds`, `NULL` when it
/// is none.
///
/// A time is read after a `T`, which tells `1030` from a year.
pub(super) fn reading(kinds: TemporalKinds, text: &str) -> String {
    match kinds {
        TemporalKinds::Time => format!("openehr_timestamp('T' || ltrim({text}, 'Tt'))"),
        TemporalKinds::Date | TemporalKinds::Any => format!("openehr_timestamp({text})"),
    }
}

/// The date/time of `kinds` that `text` names ([`reading`]).
pub(super) fn moment(kinds: TemporalKinds, text: Expr) -> Expr {
    Expr::cust_with_exprs(reading(kinds, "$1"), [text])
}

/// The whole date/time data values (RM `data_types` master07 §Date/Time package).
pub(crate) const DATE_TIME_TYPES: [&str; 3] = ["DV_DATE", "DV_TIME", "DV_DATE_TIME"];

/// The whole `DV_ORDERED` values whose RM magnitude or value is a number and
/// which no AQL literal types as a date/time (RM `data_types` master06 §Quantity
/// package, `DV_QUANTIFIED.magnitude`, `DV_ORDINAL.value`, `DV_SCALE.value`).
const NUMERIC_TYPES: [&str; 6] = [
    "DV_QUANTITY",
    "DV_COUNT",
    "DV_PROPORTION",
    "DV_ORDINAL",
    "DV_SCALE",
    "DV_DURATION",
];

/// The whole data values `SUM` and `AVG` add: the `DV_AMOUNT` subtypes, for
/// which the RM defines `+` "unlike descendants of `DV_ABSOLUTE_QUANTITY`,
/// such as the date/time types" (RM `data_types` §`DV_AMOUNT`).
const AMOUNT_TYPES: [&str; 4] = ["DV_QUANTITY", "DV_COUNT", "DV_PROPORTION", "DV_DURATION"];

/// The primitive types whose JSON form is a number.
const NUMBERS: [&str; 4] = ["Integer", "Integer64", "Real", "Double"];

/// The candidate types of a leaf, and whether it may be the `value` of a
/// date/time ([`crate::aql::ir::LeafPath::dated`]).
#[derive(Clone, Copy)]
pub(super) struct Candidates<'a> {
    pub(super) types: &'a [String],
    pub(super) dated: bool,
}

impl<'a> Candidates<'a> {
    /// The candidates of the leaf a path target reads, none for a VERSION or
    /// EHR field.
    pub(super) fn of(target: &'a PathTarget) -> Self {
        match target {
            PathTarget::Data(leaf)
            | PathTarget::EhrStatus(leaf)
            | PathTarget::Attestations { leaf, .. } => Self {
                types: leaf.types.names(),
                dated: leaf.dated,
            },
            PathTarget::Version { .. } | PathTarget::Ehr { .. } => Self {
                types: &[],
                dated: false,
            },
        }
    }

    /// Whether some candidate type is one of `set`.
    fn any(self, set: &[&str]) -> bool {
        self.types.iter().any(|t| set.contains(&t.as_str()))
    }

    /// Whether the leaf may hold a date/time of `kinds`.
    fn moments(self, kinds: TemporalKinds) -> bool {
        self.dated || self.any(kinds.types())
    }

    /// The kinds of date/time that a text of `named` compares with on this leaf.
    fn kinds(self, named: Option<TemporalKinds>) -> impl Iterator<Item = TemporalKinds> {
        named
            .map_or(&[][..], TemporalKinds::each)
            .iter()
            .copied()
            .filter(move |kind| self.moments(*kind))
    }
}

/// A stored value as a statement reads it.
#[derive(Clone)]
pub(super) struct Stored {
    /// The jsonb the path reaches.
    pub(super) value: Expr,
    /// The `_type` of the data value the jsonb is the `value` of, as text, for
    /// a leaf that may be the `value` of a date/time.
    pub(super) kind: Option<Expr>,
}

impl Stored {
    /// The value `value`, whose own `_type` says what it is.
    pub(super) const fn whole(value: Expr) -> Self {
        Self { value, kind: None }
    }

    /// The `value` member of the data value `whole`.
    pub(super) fn below(whole: Expr) -> Self {
        Self {
            value: Expr::cust_with_exprs("($1 -> 'value')", [whole.clone()]),
            kind: Some(Expr::cust_with_exprs("($1 ->> '_type')", [whole])),
        }
    }

    /// `CASE <arms> END`, an arm naming the value `$1` and the kind `$2`.
    fn case(self, arms: &[String]) -> Expr {
        let sql = format!("CASE {} END", arms.join(" "));
        match self.kind {
            Some(kind) if sql.contains("$2") => Expr::cust_with_exprs(sql, [self.value, kind]),
            _ => Expr::cust_with_exprs(sql, [self.value]),
        }
    }
}

/// The SQL list of `types`, each a quoted literal of the model's own names.
fn type_list(types: &[&str]) -> String {
    types
        .iter()
        .map(|t| format!("'{t}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The arm that answers `then` for a whole value of one of `types`.
fn whole_arm(types: &[&str], then: &str) -> String {
    format!(
        "WHEN ($1 ->> '_type') IN ({}) THEN {then}",
        type_list(types)
    )
}

/// What `key` reads of `stored`, a leaf of `types`; `NULL` for a value the key
/// does not read, so a comparison with it is unknown.
pub(super) fn key(stored: Stored, key: Key, types: &[String]) -> Expr {
    match key {
        Key::Number => stored.case(&[
            "WHEN jsonb_typeof($1) = 'number' THEN ($1 #>> '{}'::text[])::numeric".to_owned(),
            whole_arm(&NUMERIC_TYPES, "openehr_magnitude($1)"),
        ]),
        Key::Moment(kinds) => {
            let mut arms = Vec::with_capacity(4);
            for kind in kinds.each() {
                if stored.kind.is_some() {
                    arms.push(format!(
                        "WHEN $2 IN ({}) THEN {}",
                        type_list(kind.types()),
                        reading(*kind, "($1 #>> '{}'::text[])")
                    ));
                }
                arms.push(whole_arm(kind.types(), &reading(*kind, "($1 ->> 'value')")));
            }
            stored.case(&arms)
        }
        Key::Text(Texts::Strings) => text(stored, "'string'", &TEXTS, types),
        Key::Text(Texts::Written) => {
            let valued = [&TEXTS[..], &["DV_DURATION"]].concat();
            text(stored, "'string', 'number', 'boolean'", &valued, types)
        }
        Key::Text(Texts::Sorted) => {
            let valued = [&TEXTS[..], &["DV_BOOLEAN"]].concat();
            text(stored, "'string', 'boolean'", &valued, types)
        }
        Key::Flag => stored.case(&[
            "WHEN jsonb_typeof($1) = 'boolean' THEN ($1 #>> '{}'::text[])::boolean".to_owned(),
            whole_arm(&["DV_BOOLEAN"], "($1 ->> 'value')::boolean"),
        ]),
        // NOTE: RM `data_types` `is_strictly_comparable_to`: a `DV_QUANTITY` goes by its units and
        // units system, UCUM where it is not set, a `DV_PROPORTION` by its `type`, any other by
        // its class alone.
        Key::Measure => stored.case(&["WHEN jsonb_typeof($1) = 'object' THEN \
             jsonb_build_array($1 -> '_type', $1 -> 'units', \
             coalesce($1 ->> 'units_system', 'http://unitsofmeasure.org'), $1 -> 'type')"
            .to_owned()]),
        Key::Amount => stored.case(&[
            "WHEN jsonb_typeof($1) = 'number' THEN ($1 #>> '{}'::text[])::numeric".to_owned(),
            "WHEN jsonb_typeof($1) = 'null' THEN NULL".to_owned(),
            whole_arm(&AMOUNT_TYPES, "openehr_magnitude($1)"),
            "ELSE aql_not_an_amount(coalesce($1 ->> '_type', jsonb_typeof($1)))".to_owned(),
        ]),
        Key::Extreme => extreme(stored, types),
    }
}

/// The whole values whose string is their `value`.
const TEXTS: [&str; 5] = [
    "DV_TEXT",
    "DV_CODED_TEXT",
    "DV_URI",
    "DV_EHR_URI",
    "DV_PARSABLE",
];

/// The member that is the string of a whole text, code or identifier of any of
/// `types`, or `None` when one of them has no such member (RM `data_types`
/// §`DV_TEXT`, §`CODE_PHRASE`, §`DV_IDENTIFIER`).
pub(crate) fn text_member(types: &[String]) -> Option<&'static str> {
    let all = |set: &[&str]| !types.is_empty() && types.iter().all(|t| set.contains(&t.as_str()));
    if all(&TEXTS) {
        Some("value")
    } else if all(&["CODE_PHRASE"]) {
        Some("code_string")
    } else if all(&["DV_IDENTIFIER"]) {
        Some("id")
    } else {
        None
    }
}

/// The arms that read the string of a whole value of `types`: the `value` of
/// one of `valued`, the code of a code and the id of an identifier.
fn string_arms(valued: &[&str], types: &[String]) -> Vec<String> {
    let of = |t: &str| types.iter().any(|candidate| candidate == t);
    let valued: Vec<&str> = valued.iter().copied().filter(|t| of(t)).collect();
    let mut arms = Vec::with_capacity(3);
    if !valued.is_empty() {
        arms.push(whole_arm(&valued, "$1 ->> 'value'"));
    }
    for (class, member) in [("CODE_PHRASE", "code_string"), ("DV_IDENTIFIER", "id")] {
        if of(class) {
            arms.push(whole_arm(&[class], &format!("$1 ->> '{member}'")));
        }
    }
    arms
}

/// The text of a JSON scalar of one of the JSON types `scalars` that is no
/// date/time, and of a whole value ([`string_arms`]).
fn text(stored: Stored, scalars: &str, valued: &[&str], types: &[String]) -> Expr {
    let undated = if stored.kind.is_some() {
        format!(" AND ($2 IN ({})) IS NOT TRUE", type_list(&DATE_TIME_TYPES))
    } else {
        String::new()
    };
    let mut arms = vec![format!(
        "WHEN jsonb_typeof($1) IN ({scalars}){undated} THEN $1 #>> '{{}}'::text[]"
    )];
    arms.extend(string_arms(valued, types));
    stored.case(&arms)
}

/// The string representation of a leaf that may hold a whole value: a JSON
/// scalar as it is written, the ISO 8601 text of a date/time or a duration, and
/// the string of a text, a code or an identifier; `NULL` for any other object
/// (QUERY master03 §LIKE, §String functions).
pub(super) fn rendition(value: Expr, types: &[String]) -> Expr {
    let valued = [&TEXTS[..], &DATE_TIME_TYPES, &["DV_DURATION"]].concat();
    text(
        Stored::whole(value),
        "'string', 'number', 'boolean'",
        &valued,
        types,
    )
}

/// The record `MIN` and `MAX` compare of a mixed-type leaf: its `ORDER BY` keys
/// and then the value to answer; `NULL` for a value no key reads, which both
/// leave out. A date/time answers as it is stored, a whole number its
/// magnitude, a whole text its string: the input type "will also determine the
/// return type" (QUERY master03 §MIN, §MAX).
///
/// `OFFSET 0` keeps the planner from pulling the subqueries up, which would
/// read the value once a key.
fn extreme(stored: Stored, types: &[String]) -> Expr {
    let kind = stored
        .kind
        .clone()
        .unwrap_or_else(|| Expr::cust("NULL::text"));
    let held = Stored {
        value: Expr::cust("held_value.v"),
        kind: stored.kind.map(|_| Expr::cust("held_value.kind")),
    };
    let read = |by| key(held.clone(), by, types);
    Expr::cust_with_exprs(
        "(SELECT CASE WHEN ranked.moment IS NOT NULL OR ranked.number IS NOT NULL \
           OR ranked.written IS NOT NULL \
           THEN ROW(ranked.moment, ranked.number, ranked.written, \
             CASE WHEN jsonb_typeof(ranked.v) <> 'object' THEN ranked.v \
               WHEN ranked.number IS NOT NULL THEN to_jsonb(trim_scale(ranked.number)) \
               WHEN ranked.v ->> '_type' = 'CODE_PHRASE' THEN ranked.v -> 'code_string' \
               WHEN ranked.v ->> '_type' = 'DV_IDENTIFIER' THEN ranked.v -> 'id' \
               ELSE ranked.v -> 'value' END) END \
         FROM (SELECT held_value.v, $3 AS moment, $4 AS number, $5 AS written \
               FROM (SELECT $1 AS v, $2 AS kind OFFSET 0) held_value OFFSET 0) ranked)",
        [
            stored.value,
            kind,
            read(Key::Moment(TemporalKinds::Any)),
            read(Key::Number),
            read(Key::Text(Texts::Sorted)),
        ],
    )
}

/// The value the record `record` answers, the `MIN` or `MAX` of
/// [`Key::Extreme`] records.
pub(super) fn extreme_answer(record: Expr) -> Expr {
    Expr::cust_with_exprs("(to_jsonb($1) -> 'f4')", [record])
}

/// The keys an ORDER BY on a mixed-type leaf sorts by, most significant first:
/// the instant of a date/time, then the number, then the text. A key no
/// candidate type can carry is left out. Keys of different classes never meet,
/// and the order between classes is our own design (QUERY master03 §ORDER BY
/// orders comparable data only).
pub(super) fn order_keys(leaf: Candidates<'_>) -> Vec<Key> {
    let mut keys = Vec::with_capacity(3);
    if leaf.moments(TemporalKinds::Any) {
        keys.push(Key::Moment(TemporalKinds::Any));
    }
    if leaf.any(&NUMERIC_TYPES) || leaf.any(&NUMBERS) {
        keys.push(Key::Number);
    }
    keys.push(Key::Text(Texts::Sorted));
    keys
}

/// The shape of an ISO 8601 date or date-time, reduced precision and compact
/// forms included (BASE `foundation_types` master06 §Time Types); the space
/// before a time is the form PostgreSQL's own parser accepts.
///
/// Rust and PostgreSQL both read this pattern and [`TIME_SHAPE`], so a literal
/// and a text a function gives are dates and times by one rule.
const DATE_SHAPE: &str = "[0-9]{4}(?:-[0-9]{2}(?:-[0-9]{2})?|[0-9]{2}(?:[0-9]{2})?)?\
    (?:[Tt ][0-9]{2}(?::[0-9]{2}(?::[0-9]{2}(?:[.,][0-9]+)?)?\
    |[0-9]{2}(?:[0-9]{2}(?:[.,][0-9]+)?)?)?(?:[Zz]|[+-][0-9]{2}(?::?[0-9]{2})?)?)?";

/// The shape of an ISO 8601 time of the day, whose fields a day has, so `1299`
/// is none.
const TIME_SHAPE: &str = "[Tt]?(?:[01][0-9]|2[0-4])\
    (?::[0-5][0-9](?::[0-5][0-9](?:[.,][0-9]+)?)?\
    |[0-5][0-9](?:[0-5][0-9](?:[.,][0-9]+)?)?)?(?:[Zz]|[+-][0-9]{2}(?::?[0-9]{2})?)?";

/// The date/time of `kind` that the text a statement computes names, `NULL`
/// for a text that has another shape.
fn computed_moment(kind: TemporalKinds, text: Expr) -> Expr {
    let shape = match kind {
        TemporalKinds::Time => TIME_SHAPE,
        TemporalKinds::Date | TemporalKinds::Any => DATE_SHAPE,
    };
    let shaped = Expr::cust_with_exprs(format!("substring($1, '^({shape})$')"), [text]);
    moment(kind, shaped)
}

/// Whether `s` is an ISO-8601 date, time, or date-time literal in the shapes
/// the temporal floor accepts ([`DATE_SHAPE`], [`TIME_SHAPE`]). The whole values
/// it compares with: a date or a date-time names an instant on the calendar, a
/// time one on no date. A string that has both shapes, as `2026` and `104500`
/// do, is of both kinds, and the class of the value it meets decides. `None` for
/// a string that is no date/time at all.
pub(super) fn temporal_kinds(s: &str) -> Option<TemporalKinds> {
    static ISO_TEMPORAL: std::sync::LazyLock<(regex::Regex, regex::Regex)> =
        std::sync::LazyLock::new(|| {
            #[expect(
                clippy::expect_used,
                reason = "a hardcoded regex literal should always compile; covered by \
                          the temporal planner tests"
            )]
            let shapes = (
                regex::Regex::new(&format!("^(?:{DATE_SHAPE})$"))
                    .expect("hardcoded ISO-8601 date shape regex should be valid"),
                regex::Regex::new(&format!("^(?:{TIME_SHAPE})$"))
                    .expect("hardcoded ISO-8601 time shape regex should be valid"),
            );
            shapes
        });
    let (date, time) = &*ISO_TEMPORAL;
    match (date.is_match(s), time.is_match(s)) {
        (true, true) => Some(TemporalKinds::Any),
        (true, false) => Some(TemporalKinds::Date),
        (false, true) => Some(TemporalKinds::Time),
        (false, false) => None,
    }
}

/// The first of `tests` that is known. Each reads a key of another class, at
/// most one of which a value has, so the answer is that one's, `NULL` included.
pub(super) fn by_class(mut tests: Vec<Expr>) -> Expr {
    match tests.len() {
        0 => Expr::cust("NULL::boolean"),
        1 => tests.remove(0),
        _ => call("COALESCE", tests),
    }
}

/// What a mixed-type leaf is compared with, by its class.
pub(super) enum Partner {
    /// A number.
    Number(Expr),
    /// A Boolean.
    Flag(Expr),
    /// A string and, for an ISO 8601 date/time where the leaf can be one, each
    /// kind it compares with and what it names as that kind.
    Text {
        /// The string.
        text: Expr,
        /// Each kind and the date/time of it.
        moments: Vec<(TemporalKinds, Expr)>,
    },
}

impl Partner {
    /// The partner a bound value makes for `leaf`.
    pub(super) fn of(value: sea_query::Value, leaf: Candidates<'_>) -> Self {
        if is_number(&value) {
            return Self::Number(numeric_cast(value));
        }
        if matches!(value, sea_query::Value::Bool(Some(_))) {
            return Self::Flag(cast(Expr::val(value), "boolean"));
        }
        let kinds = match &value {
            sea_query::Value::String(Some(s)) => temporal_kinds(s),
            _ => None,
        };
        Self::text(cast(Expr::val(value), "text"), kinds, leaf, moment)
    }

    /// The partner the string a function gives makes for `leaf`: each row's own
    /// text says whether it is a date or a time, as a literal of it would.
    pub(super) fn computed(text: Expr, leaf: Candidates<'_>) -> Self {
        Self::text(text, Some(TemporalKinds::Any), leaf, computed_moment)
    }

    /// The partner the string `text` makes for `leaf`, a date/time of `kinds` as
    /// `named` reads it.
    fn text(
        text: Expr,
        kinds: Option<TemporalKinds>,
        leaf: Candidates<'_>,
        named: fn(TemporalKinds, Expr) -> Expr,
    ) -> Self {
        let moments = leaf
            .kinds(kinds)
            .map(|kind| (kind, named(kind, text.clone())))
            .collect();
        Self::Text { text, moments }
    }

    /// The comparison `leaf op partner`, or `partner op leaf` when the leaf is
    /// on the right, over the keys `read` answers.
    ///
    /// # Errors
    /// The error of `read`.
    pub(super) fn compare<E>(
        self,
        op: CompOp,
        leaf_left: bool,
        mut read: impl FnMut(Key) -> Result<Expr, E>,
    ) -> Result<Expr, E> {
        let pairs = match self {
            Self::Number(n) => vec![(Key::Number, n)],
            Self::Flag(b) => vec![(Key::Flag, b)],
            Self::Text { text, moments } => {
                let texts = if matches!(op, CompOp::Eq | CompOp::Ne) {
                    Texts::Written
                } else {
                    Texts::Strings
                };
                std::iter::once((Key::Text(texts), text))
                    .chain(
                        moments
                            .into_iter()
                            .map(|(kind, instant)| (Key::Moment(kind), instant)),
                    )
                    .collect()
            }
        };
        let mut tests = Vec::with_capacity(pairs.len());
        for (by, value) in pairs {
            let read = read(by)?;
            tests.push(if leaf_left {
                read.binary(binoper(op), value)
            } else {
                value.binary(binoper(op), read)
            });
        }
        Ok(by_class(tests))
    }
}

/// The items of a `matches` list on a mixed-type leaf, by their class. Each
/// class is bound as one array, which the statement reads once.
#[derive(Default)]
pub(super) struct Members {
    numbers: Vec<String>,
    flags: BTreeSet<bool>,
    texts: Vec<String>,
    dates: Vec<String>,
    times: Vec<String>,
    /// Whether the list names a `NULL`, which no value is known to equal.
    unknown: bool,
}

impl Members {
    /// Adds the item `value` of a list on `leaf`: a number, a Boolean, a string
    /// or a `NULL`, which are all a query binds (`Builder::bind_value`).
    pub(super) fn add(&mut self, value: sea_query::Value, leaf: Candidates<'_>) {
        match value {
            sea_query::Value::BigInt(Some(n)) => self.numbers.push(n.to_string()),
            sea_query::Value::Double(Some(n)) => self.numbers.push(n.to_string()),
            sea_query::Value::Bool(Some(b)) => {
                self.flags.insert(b);
            }
            sea_query::Value::String(Some(text)) => {
                for kind in leaf.kinds(temporal_kinds(&text)) {
                    match kind {
                        TemporalKinds::Time => self.times.push(text.clone()),
                        TemporalKinds::Date | TemporalKinds::Any => self.dates.push(text.clone()),
                    }
                }
                self.texts.push(text);
            }
            _ => self.unknown = true,
        }
    }

    /// The `OR` of the equalities with the items, over the keys `read` answers
    /// (QUERY master03 §matches: "The relationships among these value list
    /// items are \"OR\"").
    ///
    /// # Errors
    /// The error of `read`.
    pub(super) fn test<E>(self, mut read: impl FnMut(Key) -> Result<Expr, E>) -> Result<Expr, E> {
        let listed = |value: Expr, items: &[String], element| {
            in_hidden_set(value, items.iter().map(String::as_str), element)
        };
        let mut any = Vec::with_capacity(4);
        if !self.numbers.is_empty() {
            any.push(listed(
                read(Key::Number)?,
                &self.numbers,
                SetElement::Numeric,
            ));
        }
        if !self.flags.is_empty() {
            let flags = self
                .flags
                .into_iter()
                .map(|b| cast(Expr::val(b), "boolean"));
            any.push(read(Key::Flag)?.is_in(flags));
        }
        if !self.texts.is_empty() {
            let written = read(Key::Text(Texts::Written))?;
            let mut tests = vec![listed(written, &self.texts, SetElement::Text)];
            for (kinds, items) in [
                (TemporalKinds::Date, &self.dates),
                (TemporalKinds::Time, &self.times),
            ] {
                if items.is_empty() {
                    continue;
                }
                let moment = read(Key::Moment(kinds))?;
                let test = listed(moment, items, SetElement::Moment(kinds));
                // An item of another class leaves the `OR` unknown where no item is equal.
                tests.push(if items.len() == self.texts.len() {
                    test
                } else {
                    test.or(Expr::cust("NULL::boolean"))
                });
            }
            any.push(by_class(tests));
        }
        if self.unknown {
            any.push(Expr::cust("NULL::boolean"));
        }
        Ok(any
            .into_iter()
            .reduce(sea_query::ExprTrait::or)
            .unwrap_or_else(|| Expr::val(false)))
    }
}

/// A class of values that have an order together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Number,
    Date,
    Time,
    Text,
    Flag,
}

/// The classes the values of `target` may have, each with the mode that reads
/// a value of it and `NULL` for any other.
fn readings(target: &PathTarget) -> Vec<(Class, ValueMode)> {
    let coercion = target.coercion();
    let one = |class| vec![(class, ValueMode::Value(coercion))];
    match coercion {
        Coercion::Magnitude => one(Class::Number),
        Coercion::Temporal => one(Class::Date),
        Coercion::Text => one(Class::Text),
        Coercion::Boolean => one(Class::Flag),
        Coercion::Raw => {
            let leaf = Candidates::of(target);
            [
                (
                    Class::Number,
                    Key::Number,
                    leaf.any(&NUMBERS) || leaf.any(&NUMERIC_TYPES),
                ),
                (
                    Class::Date,
                    Key::Moment(TemporalKinds::Date),
                    leaf.moments(TemporalKinds::Date),
                ),
                (
                    Class::Time,
                    Key::Moment(TemporalKinds::Time),
                    leaf.moments(TemporalKinds::Time),
                ),
                (
                    Class::Text,
                    Key::Text(Texts::Strings),
                    leaf.any(&["String", "CODE_PHRASE", "DV_IDENTIFIER"]) || leaf.any(&TEXTS),
                ),
                (Class::Flag, Key::Flag, leaf.any(&["Boolean", "DV_BOOLEAN"])),
            ]
            .into_iter()
            .filter(|(_, _, may)| *may)
            .map(|(class, by, _)| (class, ValueMode::Raw(by)))
            .collect()
        }
    }
}

/// How two paths are read to compare them as one class both may have.
pub(super) struct Shared {
    /// The mode of the path on the left.
    pub(super) left: ValueMode,
    /// The mode of the path on the right.
    pub(super) right: ValueMode,
    /// Whether both may be whole values that the RM does not compare
    /// ([`Key::Measure`]).
    pub(super) measured: bool,
}

/// The readings two paths compare by, one for each class both may have; `None`
/// for two paths of one known class, which compare as that class does.
pub(super) fn shared_readings(left: &PathTarget, right: &PathTarget) -> Option<Vec<Shared>> {
    // Whether a path may reach a whole value the RM orders.
    let whole = |target: &PathTarget| {
        let leaf = Candidates::of(target);
        leaf.any(&NUMERIC_TYPES) || leaf.any(&DATE_TIME_TYPES)
    };
    let (one, other) = (Candidates::of(left).types, Candidates::of(right).types);
    let alike = matches!(one, [only] if one == other
        && !matches!(only.as_str(), "DV_QUANTITY" | "DV_PROPORTION"));
    let measured = whole(left) && whole(right) && !alike;
    let coercion = left.coercion();
    if coercion != Coercion::Raw && coercion == right.coercion() && !measured {
        return None;
    }
    let right = readings(right);
    Some(
        readings(left)
            .into_iter()
            .filter_map(|(class, mode)| {
                let (_, other) = right.iter().find(|(other, _)| *other == class)?;
                Some(Shared {
                    left: mode,
                    right: *other,
                    measured: measured && matches!(class, Class::Number | Class::Date),
                })
            })
            .collect(),
    )
}

/// `test` of two values whose [`Key::Measure`] are `left` and `right`; unknown
/// for two whole values that are not strictly comparable.
pub(super) fn where_comparable(left: Expr, right: Expr, test: Expr) -> Expr {
    Expr::cust_with_exprs(
        "CASE WHEN ($1 = $2) IS NOT FALSE THEN $3 END",
        [left, right, test],
    )
}
