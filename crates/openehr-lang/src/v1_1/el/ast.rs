// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The crate's own tree for an EL expression, which the type checker and the
//! evaluator read.
//!
//! The BMM3 `expression` package is the normative EL meta-model
//! (`LANG/docs/EL/master02-overview.adoc` §Overview), but its generation is on
//! hold, so this tree carries no BMM3 type; each node names the meta-type it
//! stands for. [`parse_expression`] builds it through [`AstBuilder`].

use crate::nesting::MAX_NESTING_DEPTH;
use crate::v1_1::el::{ElBuilder, ElError, ElLiteral, ElMatcher, ElOperator, ElPrimitive};

/// One node of an EL expression, located by byte offset in its source.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    /// What the node is.
    pub kind: ExprKind,
    /// Byte offset of the node in the source.
    pub at: usize,
    depth: usize,
}

impl Expr {
    /// The height of the tree under this node, `1` for a leaf.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.depth
    }
}

/// The kind of an [`Expr`].
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    /// A literal (`EL_LITERAL`).
    Literal(ElLiteral),
    /// A structured literal (`EL_LITERAL` over a container or interval).
    Structure(ElPrimitive),
    /// `Self` (`EL_READONLY_VARIABLE`).
    SelfRef,
    /// `Result` (`EL_WRITABLE_VARIABLE`).
    ResultRef,
    /// `$name`, a variable bound to a data source.
    BoundVariable(String),
    /// A generic or value-constrained type used as a scoper (`EL_TYPE_REF`).
    TypeRef(String),
    /// A variable, property, constant or function call, optionally scoped
    /// (`EL_FEATURE_REF`, `EL_FUNCTION_CALL`); `args` is `Some` for a call.
    Feature {
        /// The scoping expression.
        scoper: Option<Box<Expr>>,
        /// The feature name, as written.
        name: String,
        /// The call's arguments.
        args: Option<Vec<Expr>>,
    },
    /// A binary operator (`EL_BINARY_OPERATOR`).
    Binary {
        /// The operator.
        operator: ElOperator,
        /// The left operand.
        left: Box<Expr>,
        /// The right operand.
        right: Box<Expr>,
    },
    /// A unary operator (`EL_UNARY_OPERATOR`).
    Unary {
        /// The operator.
        operator: ElOperator,
        /// The operand.
        operand: Box<Expr>,
    },
    /// `∃ x`, the non-null test (`EL_ATTACHED`).
    Attached(Box<Expr>),
    /// `for_all` or `there_exists` over a container.
    Quantified {
        /// `true` for `for_all`.
        universal: bool,
        /// The bound variable.
        variable: String,
        /// The container.
        collection: Box<Expr>,
        /// The condition over the variable.
        condition: Box<Expr>,
    },
    /// `[a, b, …]` (`EL_TUPLE`).
    Tuple(Vec<Expr>),
    /// `condition ? then : otherwise`.
    Conditional {
        /// The condition.
        condition: Box<Expr>,
        /// The result when it holds.
        then: Box<Expr>,
        /// The result when it does not.
        otherwise: Box<Expr>,
    },
    /// `subject matches { … }`.
    Matches {
        /// The tested value.
        subject: Box<Expr>,
        /// The value range.
        matcher: ElMatcher,
    },
    /// A condition chain (`EL_CONDITION_CHAIN`).
    ConditionTable {
        /// Each condition with its result, in order.
        branches: Vec<(Expr, Expr)>,
        /// The `*` result.
        otherwise: Option<Box<Expr>>,
    },
    /// A case table (`EL_CASE_TABLE`).
    CaseTable {
        /// The tested value.
        subject: Box<Expr>,
        /// Each value range with its result, in order.
        branches: Vec<(ElPrimitive, Expr)>,
        /// The `*` result.
        otherwise: Option<Box<Expr>>,
    },
}

/// Parses `src` as one EL expression into an [`Expr`].
///
/// # Errors
/// Returns [`ElError`] as [`crate::v1_1::el::parse_expression_with`] does,
/// and [`ElError::NestingTooDeep`] when the tree, operator chains included,
/// is taller than [`MAX_NESTING_DEPTH`].
pub fn parse_expression(src: &str) -> Result<Expr, ElError> {
    let tokens = crate::v1_1::el::lex(src)?;
    crate::v1_1::el::parser::Parser::new(src, &tokens, &mut AstBuilder).parse_whole_expression()
}

/// The [`ElBuilder`] that builds an [`Expr`].
///
/// Every node records the height of its tree and the builder refuses one
/// taller than [`MAX_NESTING_DEPTH`]: a left-associative chain such as
/// `a + a + …` nests in the tree without nesting in the source, and the walks
/// over the tree, its drop included, recurse.
#[derive(Debug, Clone, Copy, Default)]
pub struct AstBuilder;

impl ElBuilder for AstBuilder {
    type Expr = Expr;

    fn literal(&mut self, literal: ElLiteral, at: usize) -> Result<Expr, ElError> {
        Self::leaf(ExprKind::Literal(literal), at)
    }

    fn self_ref(&mut self, at: usize) -> Result<Expr, ElError> {
        Self::leaf(ExprKind::SelfRef, at)
    }

    fn result_ref(&mut self, at: usize) -> Result<Expr, ElError> {
        Self::leaf(ExprKind::ResultRef, at)
    }

    fn bound_variable(&mut self, name: &str, at: usize) -> Result<Expr, ElError> {
        Self::leaf(ExprKind::BoundVariable(name.to_owned()), at)
    }

    fn type_ref(&mut self, type_id: &str, at: usize) -> Result<Expr, ElError> {
        Self::leaf(ExprKind::TypeRef(type_id.to_owned()), at)
    }

    fn feature_ref(
        &mut self,
        scoper: Option<Expr>,
        name: &str,
        args: Option<Vec<Expr>>,
        at: usize,
    ) -> Result<Expr, ElError> {
        let children: Vec<usize> = scoper
            .iter()
            .chain(args.iter().flatten())
            .map(Expr::depth)
            .collect();
        let kind = ExprKind::Feature {
            scoper: scoper.map(Box::new),
            name: name.to_owned(),
            args,
        };
        Self::sized(kind, at, children)
    }

    fn binary(
        &mut self,
        operator: ElOperator,
        left: Expr,
        right: Expr,
        at: usize,
    ) -> Result<Expr, ElError> {
        let children = [left.depth, right.depth];
        Self::sized(
            ExprKind::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            },
            at,
            children,
        )
    }

    fn unary(&mut self, operator: ElOperator, operand: Expr, at: usize) -> Result<Expr, ElError> {
        let children = [operand.depth];
        Self::sized(
            ExprKind::Unary {
                operator,
                operand: Box::new(operand),
            },
            at,
            children,
        )
    }

    fn attached(&mut self, operand: Expr, at: usize) -> Result<Expr, ElError> {
        let children = [operand.depth];
        Self::sized(ExprKind::Attached(Box::new(operand)), at, children)
    }

    fn quantified(
        &mut self,
        universal: bool,
        variable: &str,
        collection: Expr,
        condition: Expr,
        at: usize,
    ) -> Result<Expr, ElError> {
        let children = [collection.depth, condition.depth];
        Self::sized(
            ExprKind::Quantified {
                universal,
                variable: variable.to_owned(),
                collection: Box::new(collection),
                condition: Box::new(condition),
            },
            at,
            children,
        )
    }

    fn conditional(
        &mut self,
        condition: Expr,
        then: Expr,
        otherwise: Expr,
        at: usize,
    ) -> Result<Expr, ElError> {
        let children = [condition.depth, then.depth, otherwise.depth];
        Self::sized(
            ExprKind::Conditional {
                condition: Box::new(condition),
                then: Box::new(then),
                otherwise: Box::new(otherwise),
            },
            at,
            children,
        )
    }

    fn tuple(&mut self, items: Vec<Expr>, at: usize) -> Result<Expr, ElError> {
        let children: Vec<usize> = items.iter().map(Expr::depth).collect();
        Self::sized(ExprKind::Tuple(items), at, children)
    }

    fn structure(&mut self, value: ElPrimitive, at: usize) -> Result<Expr, ElError> {
        Self::leaf(ExprKind::Structure(value), at)
    }

    fn matches(&mut self, subject: Expr, matcher: ElMatcher, at: usize) -> Result<Expr, ElError> {
        let children = [subject.depth];
        Self::sized(
            ExprKind::Matches {
                subject: Box::new(subject),
                matcher,
            },
            at,
            children,
        )
    }

    fn condition_table(
        &mut self,
        branches: Vec<(Expr, Expr)>,
        otherwise: Option<Expr>,
        at: usize,
    ) -> Result<Expr, ElError> {
        let children: Vec<usize> = branches
            .iter()
            .flat_map(|(condition, result)| [condition.depth, result.depth])
            .chain(otherwise.iter().map(Expr::depth))
            .collect();
        Self::sized(
            ExprKind::ConditionTable {
                branches,
                otherwise: otherwise.map(Box::new),
            },
            at,
            children,
        )
    }

    fn case_table(
        &mut self,
        subject: Expr,
        branches: Vec<(ElPrimitive, Expr)>,
        otherwise: Option<Expr>,
        at: usize,
    ) -> Result<Expr, ElError> {
        let children: Vec<usize> = std::iter::once(subject.depth)
            .chain(branches.iter().map(|(_, result)| result.depth))
            .chain(otherwise.iter().map(Expr::depth))
            .collect();
        Self::sized(
            ExprKind::CaseTable {
                subject: Box::new(subject),
                branches,
                otherwise: otherwise.map(Box::new),
            },
            at,
            children,
        )
    }
}

impl AstBuilder {
    /// A leaf node.
    fn leaf(kind: ExprKind, at: usize) -> Result<Expr, ElError> {
        Self::sized(kind, at, [])
    }

    /// A node whose children have the heights `children`, refused when it
    /// would pass the bound.
    fn sized(
        kind: ExprKind,
        at: usize,
        children: impl IntoIterator<Item = usize>,
    ) -> Result<Expr, ElError> {
        let depth = children.into_iter().max().unwrap_or(0) + 1;
        if depth > MAX_NESTING_DEPTH {
            return Err(ElError::NestingTooDeep {
                at,
                limit: MAX_NESTING_DEPTH,
            });
        }
        Ok(Expr { kind, at, depth })
    }
}
