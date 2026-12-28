// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two sides of a standard predicate (QUERY master03 §Standard predicate).
//!
//! The left one is a path, the right one a value, a parameter or "another openEHR
//! path". Both paths are read from the object the predicate stands on (`AqlParser.g4`,
//! `standardPredicate`, `pathPredicateOperand`).

use openehr_query::ast::{ObjectPath, PathPredicateOperand};

use super::analyze::{param_name, typed_lit};
use super::error::AqlError;
use super::ir::{Bind, Coercion, TypeSet, TypedLit};

/// The right-hand side of a standard predicate, whose paths are `P`s.
#[derive(Debug, Clone, PartialEq)]
pub enum Compared<P> {
    /// A literal or a parameter.
    Value(Bind),
    /// Another path of the same object.
    Path(P),
}

impl<P> Compared<P> {
    /// The side `operand` writes, a path of it resolved by `resolve`.
    ///
    /// # Errors
    /// The error of `resolve`.
    pub(super) fn of(
        operand: &PathPredicateOperand,
        resolve: impl FnOnce(&ObjectPath) -> Result<P, AqlError>,
    ) -> Result<Self, AqlError> {
        Ok(match operand {
            PathPredicateOperand::Primitive(p) => Self::Value(Bind::Literal(typed_lit(p))),
            PathPredicateOperand::Parameter(p) => Self::Value(Bind::Param(param_name(p))),
            PathPredicateOperand::Code(c) => {
                Self::Value(Bind::Literal(TypedLit::String(c.clone())))
            }
            PathPredicateOperand::Path(path) => Self::Path(resolve(path)?),
        })
    }

    /// The literal or the parameter, `None` for a path.
    #[must_use]
    pub const fn bind(&self) -> Option<&Bind> {
        match self {
            Self::Value(bind) => Some(bind),
            Self::Path(_) => None,
        }
    }
}

/// A path of a predicate, typed as the same path in `WHERE` is.
#[derive(Debug, Clone, PartialEq)]
pub struct PredicatePath {
    /// The attribute names, from the object the predicate stands on.
    pub names: Vec<String>,
    /// The types of each leading step that is a node row of its own under a
    /// node row.
    pub nodes: Vec<TypeSet>,
    /// How many of the names lead to each list the path crosses, shortest first.
    pub lists: Vec<usize>,
    /// The candidate leaf types.
    pub types: TypeSet,
    /// How the leaf is compared.
    pub coercion: Coercion,
    /// Whether the leaf is the `value` of a data value that may be a date/time
    /// ([`super::ir::LeafPath::dated`]).
    pub dated: bool,
}
