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

use crate::aql::compared::Compared;
use crate::aql::error::{AqlError, SqlError};
use crate::aql::fragment::{Condition, conditions_text};
use crate::aql::ir::{ArchetypeConstraint, Coercion, NameConstraint, NodeConstraint, StdPredicate};

use super::Builder;
use super::expr::{any_of, call, cast};
use super::standard::{Place, Start};

impl Builder<'_> {
    /// The conditions `pred` puts on the jsonb object `item`, an element of a
    /// list or an object a step below a node reaches, all of which must hold
    /// (QUERY master03 §Predicates; `AqlParser.g4`, `nodePredicate`).
    ///
    /// What a jsonpath filter compares as WHERE does is one filter; every
    /// other comparison is made in SQL, as WHERE makes it.
    ///
    /// # Errors
    /// [`AqlError`] when a parameter is unbound or a value does not compare
    /// with the predicate's leaf.
    #[expect(
        clippy::disallowed_types,
        reason = "the jsonpath vars object is SQL/JSON wire material (the bound \
                  third argument of jsonb_path_exists), not an RM value — no \
                  generated type models it"
    )]
    pub(super) fn object_conds(
        &self,
        item: &Expr,
        pred: &NodeConstraint,
    ) -> Result<Vec<Expr>, AqlError> {
        if let Some(conds) = self.one_value_conds(Start::Object(item), pred)? {
            return Ok(conds);
        }
        let (standard, compared): (Vec<_>, Vec<_>) =
            pred.standard.iter().cloned().partition(filter_compares);
        let (alternatives, mixed): (Vec<_>, Vec<_>) = pred
            .any_of
            .iter()
            .cloned()
            .partition(|members| members.iter().all(filter_holds));
        let filtered = self.node_conditions(&NodeConstraint {
            archetype: pred.archetype.clone(),
            name: pred.name.clone(),
            standard,
            any_of: alternatives,
        })?;
        let mut conds = Vec::new();
        if !filtered.is_empty() {
            let mut vars = serde_json::Map::new();
            let jp = format!("$ ? ({})", conditions_text(&filtered, &mut vars));
            let mut args = vec![item.clone(), cast(Expr::val(jp), "jsonpath")];
            args.extend(jsonpath_vars(vars));
            conds.push(call("jsonb_path_exists", args));
        }
        for sp in &compared {
            conds.push(self.standard_test(Start::Object(item), sp)?);
        }
        for members in &mixed {
            conds.push(any_of(
                members
                    .iter()
                    .map(|member| self.object_conds(item, member))
                    .collect::<Result<_, _>>()?,
            ));
        }
        Ok(conds)
    }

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
                let Compared::Value(value) = &sp.value else {
                    return Err(unfiltered_leaf(sp));
                };
                Ok(Condition::Compare {
                    path: sp.path.names.clone(),
                    op: sp.op,
                    value: jsonpath_scalar(jsonpath_operand(sp, self.bind_value(value)?)?)?,
                })
            })
            .collect()
    }
}

/// Whether a jsonpath filter decides `pred` as WHERE does: each path of a filter
/// reads any element of a list, so it joins no two conditions on one.
pub(super) fn filter_holds(pred: &NodeConstraint) -> bool {
    pred.standard.iter().all(filter_compares)
        && !Place::Object.asks_one_value(pred)
        && pred.any_of.iter().flatten().all(filter_holds)
}

/// Whether a jsonpath filter compares the leaf of `sp` as WHERE does: a
/// primitive, whose JSON form is its value, with a literal or a parameter. It
/// would compare a date or a time, a whole data value and a mixed-type leaf by
/// the serialized JSON.
fn filter_compares(sp: &StdPredicate) -> bool {
    matches!(sp.value, Compared::Value(_))
        && matches!(
            sp.path.coercion,
            Coercion::Text | Coercion::Magnitude | Coercion::Boolean
        )
        && sp
            .path
            .types
            .names()
            .iter()
            .all(|t| PRIMITIVES.contains(&t.as_str()))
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
/// compare with, and [`SqlError::Unsupported`] for a leaf no filter compares
/// ([`filter_compares`]), which is compared in SQL.
fn jsonpath_operand(
    sp: &StdPredicate,
    value: sea_query::Value,
) -> Result<sea_query::Value, AqlError> {
    use sea_query::Value;
    if !filter_compares(sp) {
        return Err(unfiltered_leaf(sp));
    }
    let refuse = |value: &'static str, compared: &'static str| -> Result<Value, AqlError> {
        Err(SqlError::UncoercibleComparison { value, compared }.into())
    };
    match (sp.path.coercion, value) {
        (Coercion::Text, Value::Bool(Some(b))) => Ok(Value::from(b.to_string())),
        (Coercion::Text, Value::BigInt(Some(i))) => Ok(Value::from(i.to_string())),
        (Coercion::Text, Value::Int(Some(i))) => Ok(Value::from(i.to_string())),
        (Coercion::Text, Value::Double(Some(r))) => Ok(Value::from(r.to_string())),
        (Coercion::Text, v)
        | (Coercion::Magnitude, v @ (Value::BigInt(_) | Value::Int(_) | Value::Double(_)))
        | (Coercion::Boolean, v @ Value::Bool(_)) => Ok(v),
        (Coercion::Magnitude, _) => refuse("not a number", "a number"),
        (Coercion::Boolean, _) => refuse("not a Boolean", "a Boolean"),
        (Coercion::Temporal | Coercion::Raw, _) => Err(unfiltered_leaf(sp)),
    }
}

/// The refusal of a jsonpath filter over a leaf it does not compare, a
/// lowering defect.
fn unfiltered_leaf(sp: &StdPredicate) -> AqlError {
    SqlError::Unsupported(format!(
        "a jsonpath filter on `{}`",
        sp.path.names.join("/")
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
