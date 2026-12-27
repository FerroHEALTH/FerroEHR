// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a mixed-type leaf is compared with, a literal, a parameter, a function
//! or the text of another path, and how it is read for the leaf: by the class of
//! each value the leaf may hold ([`super::class`]).

use openehr_query::lexer::CompOp;
use sea_query::{Expr, ExprTrait as _};

use crate::aql::ir::PathTarget;

use super::class::{Candidates, Key, TemporalKinds, Texts, Truth, moment};
use super::coerce::{is_number, numeric_cast};
use super::expr::{binoper, call, cast};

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
///
/// `2026-05` is a month and never 20:26 five hours behind UTC: our own design,
/// for a query that names a month asks for dates. With a `T` or the minutes of
/// the offset (`T2026-05`, `2026-05:00`) it is that time.
const TIME_SHAPE: &str = "[Tt](?:[01][0-9]|2[0-4])\
    (?::[0-5][0-9](?::[0-5][0-9](?:[.,][0-9]+)?)?\
    |[0-5][0-9](?:[0-5][0-9](?:[.,][0-9]+)?)?)?(?:[Zz]|[+-][0-9]{2}(?::?[0-9]{2})?)?\
    |(?:[01][0-9]|2[0-4])\
    (?::[0-5][0-9](?::[0-5][0-9](?:[.,][0-9]+)?)?\
    |[0-5][0-9][0-5][0-9](?:[.,][0-9]+)?)?(?:[Zz]|[+-][0-9]{2}(?::?[0-9]{2})?)?\
    |(?:[01][0-9]|2[0-4])[0-5][0-9]\
    (?:[Zz]|[+][0-9]{2}(?::?[0-9]{2})?|-[0-9]{2}:?[0-9]{2})?";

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

/// The text `text` a statement computes where it has the shape of no date/time,
/// `NULL` for one that has.
fn computed_undated(text: Expr) -> Expr {
    Expr::cust_with_exprs(
        format!("substring($1, '^(?!(?:{DATE_SHAPE}|{TIME_SHAPE})$).*$')"),
        [text],
    )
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

/// Whether one of `tests` holds, asked in their order; `false` without one.
pub(super) fn some_holds(tests: Vec<Expr>) -> Expr {
    tests
        .into_iter()
        .reduce(sea_query::ExprTrait::or)
        .unwrap_or_else(|| Expr::val(false))
}

/// What a mixed-type leaf is compared with, by its class.
pub(super) enum Partner {
    /// A number.
    Number(Expr),
    /// A Boolean.
    Flag(Expr),
    /// A string, by each of the readings it has for the leaf.
    Text {
        /// The string, which a value the leaf writes itself compares with: every
        /// one, or, with `moments`, those that are no date/time.
        text: Option<Expr>,
        /// Each kind of date/time the leaf can be and the string names, with
        /// what it names as that kind.
        moments: Vec<(TemporalKinds, Expr)>,
        /// The string where it names no date/time, which the `value` of one
        /// compares with by its text, for a string only the row tells.
        undated: Option<Expr>,
    },
    /// A value of another kind than any the leaf can hold.
    Unknown,
}

impl Partner {
    /// The partner a bound value makes for `leaf`.
    pub(super) fn of(value: sea_query::Value, leaf: Candidates<'_>) -> Self {
        if is_number(&value) {
            return Self::number(numeric_cast(value), leaf);
        }
        if matches!(value, sea_query::Value::Bool(Some(_))) {
            return Self::flag(cast(Expr::val(value), "boolean"), leaf);
        }
        let kinds = match &value {
            sea_query::Value::String(Some(s)) => temporal_kinds(s),
            _ => None,
        };
        let text = cast(Expr::val(value), "text");
        Self::Text {
            moments: leaf
                .kinds(kinds)
                .map(|kind| (kind, moment(kind, text.clone())))
                .collect(),
            text: leaf.writes().then_some(text),
            undated: None,
        }
    }

    /// The partner the number `number` makes for `leaf`.
    pub(super) fn number(number: Expr, leaf: Candidates<'_>) -> Self {
        if leaf.counts() {
            Self::Number(number)
        } else {
            Self::Unknown
        }
    }

    /// The partner the Boolean `flag` makes for `leaf`.
    pub(super) fn flag(flag: Expr, leaf: Candidates<'_>) -> Self {
        if leaf.writes() {
            Self::Flag(flag)
        } else {
            Self::Unknown
        }
    }

    /// The partner the string a function gives makes for `leaf`: each row's own
    /// text says whether it is a date or a time, as a literal of it would.
    pub(super) fn computed(text: Expr, leaf: Candidates<'_>) -> Self {
        Self::Text {
            text: leaf.writes().then(|| text.clone()),
            moments: leaf
                .kinds(Some(TemporalKinds::Any))
                .map(|kind| (kind, computed_moment(kind, text.clone())))
                .collect(),
            undated: leaf.dated.then(|| computed_undated(text)),
        }
    }

    /// The partner the string `text` of another path makes for the date/times
    /// of `target`, which are of `kinds`, as the literal of it would.
    pub(super) fn of_dates(text: Expr, target: &PathTarget, kinds: Vec<TemporalKinds>) -> Self {
        Self::Text {
            text: None,
            moments: kinds
                .into_iter()
                .map(|kind| (kind, computed_moment(kind, text.clone())))
                .collect(),
            undated: Candidates::of(target)
                .dated_string(target.coercion())
                .then(|| computed_undated(text)),
        }
    }

    /// The comparison `leaf op partner`, or `partner op leaf` when the leaf is
    /// on the right, over the keys `read` answers, which tells apart what
    /// `truth` names.
    ///
    /// # Errors
    /// The error of `read`.
    pub(super) fn compare<E>(
        self,
        op: CompOp,
        leaf_left: bool,
        truth: Truth,
        mut read: impl FnMut(Key) -> Result<Expr, E>,
    ) -> Result<Expr, E> {
        // A date written as the text sought is equal, and needs no reading of either.
        let sought = truth == Truth::Two && op == CompOp::Eq;
        let pairs = match self {
            Self::Unknown => Vec::new(),
            Self::Number(n) => vec![(Key::Number, n)],
            Self::Flag(b) => vec![(Key::Flag, b)],
            Self::Text {
                text,
                moments,
                undated,
            } => {
                let equality = matches!(op, CompOp::Eq | CompOp::Ne);
                let texts = match (equality, sought || moments.is_empty()) {
                    (true, true) => Texts::Written,
                    (true, false) => Texts::UndatedWritten,
                    (false, true) => Texts::Strings,
                    (false, false) => Texts::UndatedStrings,
                };
                // The text sought already read every date by its text.
                let undated = undated.filter(|_| !sought || text.is_none());
                text.map(|text| (Key::Text(texts), text))
                    .into_iter()
                    .chain(
                        moments
                            .into_iter()
                            .map(|(kind, instant)| (Key::Moment(kind), instant)),
                    )
                    .chain(undated.map(|text| (Key::Text(Texts::Strings), text)))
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
        Ok(if sought {
            some_holds(tests)
        } else {
            by_class(tests)
        })
    }
}
