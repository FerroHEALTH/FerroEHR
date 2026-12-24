// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SQL/JSON path text the emitter writes for a fragment path and its
//! filter expressions (PostgreSQL 18 docs §9.16.2, "The SQL/JSON Path
//! Language").
//!
//! Member names come from lexer-restricted identifiers and every compared
//! value travels in the bound `vars` jsonb (`$p0`, `$p1`, …), never in the
//! path text. No openEHR spec governs the lowering: our own design.

use std::fmt::Write as _;

use openehr_query::lexer::CompOp;
use sea_query::Expr;

use crate::aql::error::{AqlError, SqlError};
use crate::aql::fragment::Condition;
use crate::aql::ir::{ArchetypeConstraint, Coercion, NameConstraint, NodeConstraint, StdPredicate};

use super::Builder;
use super::expr::cast;

impl Builder<'_> {
    /// The filter conditions of a node predicate on a step below a node
    /// (QUERY master03 §Node predicate). An archetype constraint is plain
    /// equality on `archetype_node_id`: a fragment object is no `node` row, so
    /// the subsumption columns do not exist there, and an HRID compares as the
    /// written string.
    ///
    /// # Errors
    /// [`AqlError`] when a parameter is unbound or a value is no scalar.
    pub(super) fn node_conditions(
        &self,
        pred: &NodeConstraint,
    ) -> Result<Vec<Condition>, AqlError> {
        let text = |path: &[&str], value: String| Condition::Compare {
            path: path.iter().map(|p| (*p).to_owned()).collect(),
            op: CompOp::Eq,
            value: value.into(),
        };
        let mut conditions = Vec::new();
        if let Some(archetype) = &pred.archetype {
            let value = match archetype {
                ArchetypeConstraint::NodeCode(c) | ArchetypeConstraint::Archetype(c) => c.clone(),
                ArchetypeConstraint::Param(p) => self.param_str(p)?,
            };
            conditions.push(text(&["archetype_node_id"], value));
        }
        match &pred.name {
            Some(NameConstraint::Value(s)) => conditions.push(text(&["name", "value"], s.clone())),
            Some(NameConstraint::Param(p)) => {
                conditions.push(text(&["name", "value"], self.param_str(p)?));
            }
            Some(NameConstraint::TermCode { terminology, code }) => {
                conditions.push(text(
                    &["name", "defining_code", "code_string"],
                    code.clone(),
                ));
                conditions.push(text(
                    &["name", "defining_code", "terminology_id", "value"],
                    terminology.clone(),
                ));
            }
            None => {}
        }
        conditions.extend(self.standard_conditions(&pred.standard)?);
        for members in &pred.any_of {
            conditions.push(Condition::AnyOf(
                members
                    .iter()
                    .map(|member| self.node_conditions(member))
                    .collect::<Result<_, _>>()?,
            ));
        }
        Ok(conditions)
    }

    /// The filter conditions of standard predicates relative to the current
    /// item (QUERY master03 §Standard predicate), each with its compared
    /// JSON scalar.
    ///
    /// # Errors
    /// [`AqlError`] when a parameter is unbound or a value is no scalar.
    fn standard_conditions(&self, preds: &[StdPredicate]) -> Result<Vec<Condition>, AqlError> {
        preds
            .iter()
            .map(|sp| {
                Ok(Condition::Compare {
                    path: sp.path.clone(),
                    op: sp.op,
                    value: jsonpath_scalar(jsonpath_operand(sp, self.bind_value(&sp.value)?)?)?,
                })
            })
            .collect()
    }
}

/// The leaf types a jsonpath filter compares as the same comparison in WHERE
/// does: the primitives, whose JSON form is their value.
const PRIMITIVES: [&str; 6] = [
    "String",
    "Integer",
    "Integer64",
    "Real",
    "Double",
    "Boolean",
];

/// The bound value as the JSON scalar a jsonpath filter compares with the
/// predicate's leaf to the same answer as the comparison in WHERE (QUERY
/// master03 §Standard predicate, §Comparison operators): a number with a
/// numeric leaf, the text of any scalar with a String leaf, a Boolean with a
/// Boolean leaf.
///
/// # Errors
/// [`SqlError::UncoercibleComparison`] for a value the leaf's type does not
/// compare with, and [`SqlError::Unsupported`] for a date/time, a whole data
/// value or a mixed-type leaf, which a jsonpath filter would compare by its
/// serialized JSON.
fn jsonpath_operand(
    sp: &StdPredicate,
    value: sea_query::Value,
) -> Result<sea_query::Value, AqlError> {
    use sea_query::Value;
    let primitive = sp
        .types
        .names()
        .iter()
        .all(|t| PRIMITIVES.contains(&t.as_str()));
    if !primitive {
        return Err(unsupported_leaf(sp));
    }
    let refuse = |value: &'static str, compared: &'static str| -> Result<Value, AqlError> {
        Err(SqlError::UncoercibleComparison { value, compared }.into())
    };
    match (sp.coercion, value) {
        (Coercion::Text, Value::Bool(Some(b))) => Ok(Value::from(b.to_string())),
        (Coercion::Text, Value::BigInt(Some(i))) => Ok(Value::from(i.to_string())),
        (Coercion::Text, Value::Int(Some(i))) => Ok(Value::from(i.to_string())),
        (Coercion::Text, Value::Double(Some(r))) => Ok(Value::from(r.to_string())),
        (Coercion::Text, v)
        | (Coercion::Magnitude, v @ (Value::BigInt(_) | Value::Int(_) | Value::Double(_)))
        | (Coercion::Boolean, v @ Value::Bool(_)) => Ok(v),
        (Coercion::Magnitude, _) => refuse("not a number", "a number"),
        (Coercion::Boolean, _) => refuse("not a Boolean", "a Boolean"),
        (Coercion::Temporal | Coercion::Raw, _) => Err(unsupported_leaf(sp)),
    }
}

/// The refusal of a predicate whose leaf a jsonpath filter cannot compare as
/// WHERE does.
fn unsupported_leaf(sp: &StdPredicate) -> AqlError {
    SqlError::Unsupported(format!(
        "a comparison of `{}` in a predicate on a path step below a node (move it to WHERE)",
        sp.path.join("/")
    ))
    .into()
}

/// The bound `vars` jsonb argument of a jsonpath call, `None` when the path
/// compares nothing.
#[expect(
    clippy::disallowed_types,
    reason = "the jsonpath vars object is SQL/JSON wire material (the bound \
              third argument of jsonb_path_query*), not an RM value — no \
              generated type models it"
)]
pub(super) fn jsonpath_vars(vars: serde_json::Map<String, serde_json::Value>) -> Option<Expr> {
    (!vars.is_empty()).then(|| {
        cast(
            Expr::val(serde_json::Value::Object(vars).to_string()),
            "jsonb",
        )
    })
}

/// The jsonpath filter-expression operator for an AQL comparison operator
/// (PostgreSQL docs §9.16.2 — the SQL/JSON path comparison operators).
pub(crate) fn jsonpath_op(op: CompOp) -> &'static str {
    match op {
        CompOp::Eq => "==",
        CompOp::Ne => "!=",
        CompOp::Lt => "<",
        CompOp::Le => "<=",
        CompOp::Gt => ">",
        CompOp::Ge => ">=",
    }
}

/// A bound predicate value as the JSON scalar a jsonpath `vars` object
/// carries. A non-scalar bind cannot appear in a filter comparison and is a
/// typed reject.
#[expect(
    clippy::disallowed_types,
    reason = "the jsonpath vars object is SQL/JSON wire material (the bound \
              third argument of jsonb_path_query*), not an RM value — no \
              generated type models it"
)]
fn jsonpath_scalar(value: sea_query::Value) -> Result<serde_json::Value, AqlError> {
    Ok(match value {
        sea_query::Value::String(Some(s)) => serde_json::Value::String(s),
        sea_query::Value::Bool(Some(b)) => serde_json::Value::Bool(b),
        sea_query::Value::BigInt(Some(i)) => serde_json::Value::from(i),
        sea_query::Value::Int(Some(i)) => serde_json::Value::from(i),
        sea_query::Value::Double(Some(f)) => serde_json::Value::from(f),
        other => {
            return Err(SqlError::Unsupported(format!(
                "a fragment-step predicate compares against a non-scalar value ({other:?})"
            ))
            .into());
        }
    })
}

/// Build a jsonpath from a relative object path (`[a, b]` → `$.a.b`) — a node
/// standard-predicate sub-path (QUERY master03 §Standard predicate).
pub(super) fn jsonpath(parts: &[String]) -> String {
    let mut jp = String::from("$");
    for p in parts {
        let _ = write!(jp, ".{p}");
    }
    jp
}
