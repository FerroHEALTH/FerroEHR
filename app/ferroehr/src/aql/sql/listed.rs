// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The members of a value list. A long list of one class is bound as one array the
//! statement reads once.

use std::collections::BTreeSet;

use sea_query::{ArrayType, Expr, ExprTrait as _, Value};

use super::class::{
    Candidates, Key, TemporalKinds, Texts, Truth, by_class, moment, some_holds, temporal_kinds,
};
use super::expr::cast;

/// Whether `value` equals one of `members`, bound as one array of
/// `element`s and read through an initplan, so a custom plan sees the set no
/// better than the generic plan does and the statement settles on the
/// generic one (`PostgreSQL` docs, `PREPARE`, "Notes"; #6544).
pub(super) fn in_hidden_set<'a>(
    value: Expr,
    members: impl Iterator<Item = &'a str>,
    element: SetElement,
) -> Expr {
    let members = Value::Array(
        ArrayType::String,
        Some(Box::new(members.map(Value::from).collect())),
    );
    let members = Expr::val(members);
    match element {
        SetElement::Text => Expr::cust_with_exprs(
            "$1 = ANY(CAST((SELECT CAST($2 AS text[])) AS text[]))",
            [value, members],
        ),
        SetElement::Numeric => Expr::cust_with_exprs(
            "$1 = ANY(CAST((SELECT CAST($2 AS numeric[])) AS numeric[]))",
            [value, members],
        ),
        SetElement::Moment(kinds) => Expr::cust_with_exprs(
            "$1 = ANY(CAST((SELECT array_agg($3) FROM unnest(CAST($2 AS text[])) AS listed(v)) \
             AS timestamptz[]))",
            [value, members, moment(kinds, Expr::cust("listed.v"))],
        ),
    }
}

/// The element type the members of a hidden set are bound as.
#[derive(Debug, Clone, Copy)]
pub(super) enum SetElement {
    Text,
    Numeric,
    /// The date/time of these kinds that a text names, each text read once.
    Moment(TemporalKinds),
}

/// The most numbers or texts a list binds one by one; a longer list is one array,
/// so its binds do not grow with it.
const MOST_SINGLE: usize = 16;

/// Whether `value` equals one of `items`, texts of `element`s. Dates are always
/// one array, so each is read once a statement and not once a row.
fn among(value: Expr, items: &[String], element: SetElement) -> Expr {
    let sql_type = match element {
        SetElement::Text if items.len() <= MOST_SINGLE => "text",
        SetElement::Numeric if items.len() <= MOST_SINGLE => "numeric",
        SetElement::Text | SetElement::Numeric | SetElement::Moment(_) => {
            return in_hidden_set(value, items.iter().map(String::as_str), element);
        }
    };
    value.is_in(
        items
            .iter()
            .map(|item| cast(Expr::val(item.as_str()), sql_type)),
    )
}

/// The items of a `matches` list on a mixed-type leaf, by their class.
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
    pub(super) fn add(&mut self, value: Value, leaf: Candidates<'_>) {
        match value {
            Value::BigInt(Some(n)) => self.numbers.push(n.to_string()),
            Value::Double(Some(n)) => self.numbers.push(n.to_string()),
            Value::Bool(Some(b)) => {
                self.flags.insert(b);
            }
            Value::String(Some(text)) => {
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
    /// items are \"OR\""), which tells apart what `truth` names.
    ///
    /// # Errors
    /// The error of `read`.
    pub(super) fn test<E>(
        self,
        truth: Truth,
        mut read: impl FnMut(Key) -> Result<Expr, E>,
    ) -> Result<Expr, E> {
        let sought = truth == Truth::Two;
        let mut any = Vec::with_capacity(4);
        if !self.numbers.is_empty() {
            any.push(among(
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
            let texts = if sought {
                Texts::Sought
            } else {
                Texts::Written
            };
            let written = read(Key::Text(texts))?;
            let mut tests = vec![among(written, &self.texts, SetElement::Text)];
            for (kinds, items) in [
                (TemporalKinds::Date, &self.dates),
                (TemporalKinds::Time, &self.times),
            ] {
                if items.is_empty() {
                    continue;
                }
                let moment = read(Key::Moment(kinds))?;
                let test = among(moment, items, SetElement::Moment(kinds));
                // An item of another class leaves the `OR` unknown where no item is equal.
                tests.push(if sought || items.len() == self.texts.len() {
                    test
                } else {
                    test.or(Expr::cust("NULL::boolean"))
                });
            }
            any.push(if sought {
                some_holds(tests)
            } else {
                by_class(tests)
            });
        }
        if self.unknown && !sought {
            any.push(Expr::cust("NULL::boolean"));
        }
        Ok(some_holds(any))
    }
}
