// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! openEHR **Expression Language (EL)** — a hand-written parser over the
//! vendored normative grammar.
//!
//! [`ast::parse_expression`] reads EL text into the crate's [`ast::Expr`],
//! which [`check::check`] types over a caller's [`types::TypeEnv`] and
//! [`eval::evaluate`] evaluates over a caller's [`value::ValueEnv`].
//!
//! [`parse_expression_with`] reads one `elExpression` of any type
//! (arithmetic, relational, boolean, terminal, function call, ternary or
//! tuple) into the tree an [`ElBuilder`] constructs. The grammar is
//! openEHR-antlr4 `767ce213`, which has no boolean-only production: an
//! assertion is an `elExpression` its consumer requires to be Boolean.
//!
//! Spec oracle: `docs/specs/openehr/LANG/docs/EL/` — the terminal entities
//! (`master04-terminal_entities.adoc`), the operator tables and precedence
//! (`master05-expressions.adoc`), and the syntax appendix
//! `masterAppA-syntax.adoc`, which is an `include::` of exactly the two
//! vendored grammars `crates/openehr-lang/vendor/grammar/v1_1/{ElLexer.g4,
//! ElParser.g4}`. Where EL expressions are used in BMM models the shape is
//! fixed: "Expressions as used in BMM models to express class invariants and
//! routine pre- and post-conditions are always in the form of an
//! `BMM_ASSERTION`" (`LANG/docs/bmm3/master10-expressions.adoc` §Usage in BMM
//! Models).

pub mod ast;
pub mod check;
pub mod eval;
mod parser;
pub mod types;
pub mod value;

use crate::v1_1::lexer::Token;

/// An EL lex/parse error, located by byte offset in the source.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ElError {
    /// The lexer met a character it cannot tokenize under the EL reading.
    #[error("EL lex error at byte {at}: unrecognised input {text:?}")]
    Lex {
        /// Byte offset of the offending input.
        at: usize,
        /// The offending slice.
        text: String,
    },
    /// The parser met an unexpected token (or end of input).
    #[error("EL parse error at byte {at}: {message}")]
    Parse {
        /// Byte offset of the offending token (or the source length at EOF).
        at: usize,
        /// A human-readable description of what was expected.
        message: String,
    },
    /// A production this reader does not realize, or one the builder cannot
    /// represent.
    #[error("EL production unsupported at byte {at}: {message}")]
    Unsupported {
        /// Byte offset of the offending production.
        at: usize,
        /// Why it was refused.
        message: String,
    },
    /// Expressions nest deeper than [`crate::nesting::MAX_NESTING_DEPTH`].
    ///
    /// No openEHR specification bounds nesting; the parser refuses rather than
    /// recursing without limit.
    #[error("EL parse error at byte {at}: expression nesting exceeds the limit of {limit} levels")]
    NestingTooDeep {
        /// Byte offset of the token that crossed the bound.
        at: usize,
        /// The bound that was crossed.
        limit: usize,
    },
    /// A name the builder could not resolve against the model it materialises
    /// into.
    #[error("EL name `{name}` at byte {at} does not resolve: {message}")]
    Unresolved {
        /// Byte offset of the reference.
        at: usize,
        /// The unresolved name, as written.
        name: String,
        /// What resolution was attempted.
        message: String,
    },
}

/// A manifest literal recognised by the EL lexer, handed to
/// [`ElBuilder::literal`].
///
/// The temporal forms keep their verbatim spec text (no partial-precision
/// loss); `ElParser.g4` `elArithmeticValue` and the `primitiveObject` of the
/// imported cADL parser are their productions.
#[derive(Debug, Clone, PartialEq)]
pub enum ElLiteral {
    /// `True` / `False`.
    Boolean(bool),
    /// An integer literal.
    Integer(i64),
    /// A real literal.
    Real(f64),
    /// A decoded string literal (surrounding quotes removed, escapes decoded).
    String(String),
    /// A character literal.
    Character(char),
    /// An ISO-8601 date (verbatim).
    Date(String),
    /// An ISO-8601 time (verbatim).
    Time(String),
    /// An ISO-8601 date-time (verbatim).
    DateTime(String),
    /// An ISO-8601 duration (verbatim).
    Duration(String),
    /// A terminology-code reference (verbatim, incl. brackets).
    TermCode(String),
}

impl ElLiteral {
    /// The name of the openEHR Foundation Types class this literal instantiates.
    ///
    /// `LANG/docs/EL/master04-terminal_entities.adoc` §Literal Values: a
    /// literal's type is "a type known in the model", and the primitive
    /// spellings are the Foundation Types class names.
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        match self {
            ElLiteral::Boolean(_) => "Boolean",
            ElLiteral::Integer(_) => "Integer",
            ElLiteral::Real(_) => "Real",
            ElLiteral::String(_) => "String",
            ElLiteral::Character(_) => "Character",
            ElLiteral::Date(_) => "Date",
            ElLiteral::Time(_) => "Time",
            ElLiteral::DateTime(_) => "Date_Time",
            ElLiteral::Duration(_) => "Duration",
            ElLiteral::TermCode(_) => "Terminology_code",
        }
    }

    /// The serial form of this literal, i.e. `BMM_LITERAL_VALUE.value_literal`
    /// ("A serial representation of the value",
    /// `org.openehr.lang.bmm3.bmm_literal_value.adoc` §Attributes).
    #[must_use]
    pub fn value_literal(&self) -> String {
        match self {
            ElLiteral::Boolean(value) => value.to_string(),
            ElLiteral::Integer(value) => value.to_string(),
            ElLiteral::Real(value) => value.to_string(),
            ElLiteral::Character(value) => value.to_string(),
            ElLiteral::String(text)
            | ElLiteral::Date(text)
            | ElLiteral::Time(text)
            | ElLiteral::DateTime(text)
            | ElLiteral::Duration(text)
            | ElLiteral::TermCode(text) => text.clone(),
        }
    }
}

/// An EL operator, as the `(symbol, function name)` pair the meta-model needs.
///
/// Every EL operator IS a function on its principal operand — "where the
/// expression `100 - 5` is encountered in EL, what is really invoked is
/// `{Integer}._subtract_()`" — and the Arithmetic / Relational / Logical
/// operator tables of `LANG/docs/EL/master05-expressions.adoc` §Primitive
/// Operators give each one's function name. That name is what
/// `EL_BINARY_OPERATOR.call` / `EL_UNARY_OPERATOR.call` carry ("Function call
/// equivalent to this operator expression",
/// `org.openehr.lang.bmm3.el_binary_operator.adoc` §Attributes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElOperator {
    /// The symbol as written in the source.
    pub symbol: &'static str,
    /// The name of the function the operator invokes.
    pub function: &'static str,
}

impl ElOperator {
    /// The operator a boolean/relational/arithmetic token denotes, or `None`
    /// when the token is not an operator.
    fn of(token: &Token) -> Option<Self> {
        let (symbol, function) = match token {
            Token::SymAnd => ("and", "conjunction"),
            Token::SymOr => ("or", "disjunction"),
            Token::SymXor => ("xor", "exclusive_disjunction"),
            Token::SymImplies => ("implies", "implication"),
            Token::SymNot => ("not", "not"),
            Token::SymEq => ("=", "equal"),
            Token::SymNe => ("!=", "not_equal"),
            Token::SymLt => ("<", "less_than"),
            Token::SymLe => ("<=", "less_than_or_equal"),
            Token::SymGt => (">", "greater_than"),
            Token::SymGe => (">=", "greater_than_or_equal"),
            Token::SymPlus => ("+", "add"),
            Token::SymMinus => ("-", "subtract"),
            Token::SymStar => ("*", "multiply"),
            Token::SymSlash => ("/", "divide"),
            Token::SymPercent => ("%", "modulus"),
            Token::SymCarat => ("^", "exponent"),
            _ => return None,
        };
        Some(Self { symbol, function })
    }
}

/// The seam between the EL grammar and the tree it builds.
pub trait ElBuilder {
    /// The expression node type this builder produces.
    type Expr;

    /// Builds a manifest-literal leaf (`ElParser.g4` `elArithmeticValue`,
    /// `booleanValue`, `primitiveObject`).
    ///
    /// # Errors
    /// Returns [`ElError`] when the literal's type cannot be resolved.
    fn literal(&mut self, literal: ElLiteral, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds the `Self` reference (`ElParser.g4` `elValueGenerator`).
    ///
    /// # Errors
    /// Returns [`ElError`] when the enclosing type is unknown.
    fn self_ref(&mut self, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds the `Result` reference (`ElParser.g4` `elInstantiableRef`).
    ///
    /// # Errors
    /// Returns [`ElError`] when there is no enclosing routine result.
    fn result_ref(&mut self, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds a bound-variable reference `$name` (`elBoundVariableId`).
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent it.
    fn bound_variable(&mut self, name: &str, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds a type reference `{TypeName}` used as a scoper (`elScoper`).
    ///
    /// # Errors
    /// Returns [`ElError`] when the type name is not in the model.
    fn type_ref(&mut self, type_id: &str, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds a feature reference: a lower-case `elFunctionCall` (with `args`
    /// when the call has an argument list) or an upper-case `elConstantId`,
    /// optionally scoped by `scoper` (`elScopedFeatureRef`).
    ///
    /// # Errors
    /// Returns [`ElError`] when the name does not resolve.
    fn feature_ref(
        &mut self,
        scoper: Option<Self::Expr>,
        name: &str,
        args: Option<Vec<Self::Expr>>,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds a binary-operator node.
    ///
    /// # Errors
    /// Returns [`ElError`] when the equivalent call cannot be constructed.
    fn binary(
        &mut self,
        operator: ElOperator,
        left: Self::Expr,
        right: Self::Expr,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds a unary-operator node.
    ///
    /// # Errors
    /// Returns [`ElError`] when the equivalent call cannot be constructed.
    fn unary(
        &mut self,
        operator: ElOperator,
        operand: Self::Expr,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds the `exists` non-null assertion over a value generator
    /// (`ElParser.g4` `elBooleanLeaf`; `ElLexer.g4` calls `SYM_EXISTS` the
    /// "Non-null assertion operator").
    ///
    /// # Errors
    /// Returns [`ElError`] when the operand is not a value generator.
    fn attached(&mut self, operand: Self::Expr, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds a quantified expression (`elForAllExpr`/`elThereExistsExpr`);
    /// `universal` distinguishes `for_all` from `there_exists`.
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent the quantifier.
    fn quantified(
        &mut self,
        universal: bool,
        variable: &str,
        collection: Self::Expr,
        condition: Self::Expr,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds a ternary (`ElParser.g4` `elExprTernary`, `condition ? then :
    /// otherwise`), the binary choice of LANG EL `master06-decision_tables.adoc`
    /// §Condition Chain.
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent a ternary.
    fn conditional(
        &mut self,
        condition: Self::Expr,
        then: Self::Expr,
        otherwise: Self::Expr,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds a tuple (`ElParser.g4` `elTuple`).
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent a tuple.
    fn tuple(&mut self, items: Vec<Self::Expr>, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds a structured literal (`PrimitiveValuesParser.g4`
    /// `primitiveStructure`: a list, array, set, interval or map).
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent the structure.
    fn structure(&mut self, value: ElPrimitive, at: usize) -> Result<Self::Expr, ElError>;

    /// Builds a `matches` test (`ElParser.g4` `elExprMatches`): whether
    /// `subject` lies in the value range `matcher` gives, the `∈` "is in" of
    /// LANG EL `master06-decision_tables.adoc` §Case Table.
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent the test.
    fn matches(
        &mut self,
        subject: Self::Expr,
        matcher: ElMatcher,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds a condition chain (`ElParser.g4` `dlConditionTable`, LANG EL
    /// `master06-decision_tables.adoc` §Condition Chain, the BMM
    /// `EL_CONDITION_CHAIN`): the result of the first branch whose condition
    /// holds, else `otherwise`.
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent the table.
    fn condition_table(
        &mut self,
        branches: Vec<(Self::Expr, Self::Expr)>,
        otherwise: Option<Self::Expr>,
        at: usize,
    ) -> Result<Self::Expr, ElError>;

    /// Builds a case table (`ElParser.g4` `dlGeneralCaseTable` and its
    /// `dlSimpleCaseTable` subset, LANG EL `master06-decision_tables.adoc`
    /// §Case Table, the BMM `EL_CASE_TABLE`): the result of the first branch
    /// whose value range holds `subject`, else `otherwise`.
    ///
    /// # Errors
    /// Returns [`ElError`] when the builder cannot represent the table.
    fn case_table(
        &mut self,
        subject: Self::Expr,
        branches: Vec<(ElPrimitive, Self::Expr)>,
        otherwise: Option<Self::Expr>,
        at: usize,
    ) -> Result<Self::Expr, ElError>;
}

/// A primitive object (`PrimitiveValuesParser.g4` `primitiveObject`): one
/// literal value or a structure of them.
///
/// The value lists of a structure are homogeneous, as `primitiveValues`
/// requires (all `stringValues`, all `integerValues`, …).
#[derive(Debug, Clone, PartialEq)]
pub enum ElPrimitive {
    /// One value (`primitiveValue`).
    Value(ElLiteral),
    /// `( v, … )` (`primitiveList`), a `List<T>`.
    List(Vec<ElLiteral>),
    /// `[ v, … ]` (`primitiveArray`), an `Array<T>`.
    Array(Vec<ElLiteral>),
    /// `{ v, … }` (`primitiveSet`), a `Set<T>`.
    Set(Vec<ElLiteral>),
    /// `| … |` (`primitiveInterval`).
    Interval(ElInterval),
    /// `{[ key: object, … ]}` (`primitiveMap`), keyed by strings, integers or
    /// reals.
    Map(Vec<(ElLiteral, ElPrimitive)>),
}

/// An interval (`PrimitiveValuesParser.g4` `*Interval`), over integers,
/// reals, dates, times, date-times or durations.
#[derive(Debug, Clone, PartialEq)]
pub enum ElInterval {
    /// `|a..b|`, `|>a..<b|`, `|<b|`, `|>=a|` or the point `|a|`; an absent
    /// bound is unbounded.
    Bounded {
        /// The lower bound.
        lower: Option<ElBound>,
        /// The upper bound.
        upper: Option<ElBound>,
    },
    /// `|centre +/- margin|`; a temporal centre takes a duration margin.
    Tolerance {
        /// The centre value.
        centre: ElLiteral,
        /// The distance either side.
        margin: ElLiteral,
    },
}

/// One bound of an [`ElInterval`].
#[derive(Debug, Clone, PartialEq)]
pub struct ElBound {
    /// The bound value.
    pub value: ElLiteral,
    /// Whether the bound value itself is inside the interval.
    pub included: bool,
}

/// The value range on the right of `matches`
/// (`Cadl2PrimitiveConstraintsParser.g4` `primitiveObjectMatcher`).
#[derive(Debug, Clone, PartialEq)]
pub enum ElMatcher {
    /// A list of values of one type (`integerValues`, `stringValues`,
    /// `termCodeValues`, …); a `[acN]` value-set reference is one
    /// terminology-code value.
    Values(Vec<ElLiteral>),
    /// A list of intervals of one type (`integerIntervals`, …).
    Intervals(Vec<ElInterval>),
    /// A delimited regular expression (`DELIMITED_REGEX`), with its `/…/` or
    /// `^…^` delimiters.
    Regex(String),
    /// A date, time, date-time or duration constraint pattern
    /// (`DATE_CONSTRAINT_PATTERN`, …, `DURATION_CONSTRAINT_PATTERN`), with the
    /// range a duration pattern may add after `/`.
    Pattern {
        /// The pattern, as written (`yyyy-mm-dd`, `PYMD`).
        pattern: String,
        /// The duration range after `/`, a point interval for a single value.
        range: Option<ElInterval>,
    },
}

/// Parses `src` as one EL `elExpression`, driving `builder`, and requires the
/// whole input to be consumed.
///
/// An `elExpression` is a ternary over an operator expression of any result
/// type, or a tuple: a Task Planning `DECISION_GROUP.value` as well as an
/// assertion. Precedence follows the EL operator tables
/// (`LANG/docs/EL/master05-expressions.adoc` §Primitive Operators and
/// §Precedence and Parentheses): arithmetic, one relational level, then `NOT`
/// > `AND` > `OR` > `XOR` > `IMPLIES`, and the ternary loosest. `ElParser.g4`
/// at `767ce213` shares one level for `or` and `xor`, binds `not` tightest and
/// puts equality below comparison, so `a xor b or c` reads here as `a xor (b
/// or c)` and `not a = b` as `not (a = b)`.
///
/// # Errors
/// Returns [`ElError`] on a lex failure, a parse failure (including empty or
/// trailing input), an unsupported production, nesting past
/// [`crate::nesting::MAX_NESTING_DEPTH`], or a builder rejection.
pub fn parse_expression_with<B: ElBuilder>(src: &str, builder: &mut B) -> Result<B::Expr, ElError> {
    let tokens = lex(src)?;
    parser::Parser::new(src, &tokens, builder).parse_whole_expression()
}

/// Lexes `src` under the EL reading.
fn lex(src: &str) -> Result<Vec<crate::v1_1::lexer::Spanned>, ElError> {
    crate::v1_1::lexer::lex(crate::v1_1::lexer::Language::El, src).map_err(|failure| ElError::Lex {
        at: failure.span.start,
        text: failure.text,
    })
}
