// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The members of a value list, bound as one array the statement reads once.

use sea_query::{ArrayType, Expr, Value};

use super::class::{TemporalKinds, reading};

/// Whether `value` equals one of `members`, bound as one array of
/// `element`s and read through an initplan, so a custom plan sees the set no
/// better than the generic plan does and the statement settles on the
/// generic one (`PostgreSQL` docs, `PREPARE`, "Notes"; #6544).
pub(super) fn in_hidden_set<'a>(
    value: Expr,
    members: impl Iterator<Item = &'a str>,
    element: SetElement,
) -> Expr {
    let template = match element {
        SetElement::Text => "$1 = ANY(CAST((SELECT CAST($2 AS text[])) AS text[]))".to_owned(),
        SetElement::Numeric => {
            "$1 = ANY(CAST((SELECT CAST($2 AS numeric[])) AS numeric[]))".to_owned()
        }
        SetElement::Moment(kinds) => format!(
            "$1 = ANY(CAST((SELECT array_agg({}) FROM unnest(CAST($2 AS text[])) AS listed(v)) \
             AS timestamptz[]))",
            reading(kinds, "listed.v")
        ),
    };
    let members = Value::Array(
        ArrayType::String,
        Some(Box::new(members.map(Value::from).collect())),
    );
    Expr::cust_with_exprs(template, [value, Expr::val(members)])
}

/// The element type the members of a hidden set are bound as.
#[derive(Debug, Clone, Copy)]
pub(super) enum SetElement {
    Text,
    Numeric,
    /// The date/time of these kinds that a text names, each text read once.
    Moment(TemporalKinds),
}
