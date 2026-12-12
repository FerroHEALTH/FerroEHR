// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The EL types, the type environment a caller supplies, and the type errors
//! the checker reports.
//!
//! LANG EL `master03-basics.adoc` §EL Foundation Types names the primitive,
//! container and interval types EL assumes from the BASE Foundation Types;
//! every other type is the caller's model ([`ElType::Model`]). No BMM3 type is
//! involved: the caller describes its model through [`TypeEnv`].

use std::fmt;

use crate::v1_1::el::ElOperator;

/// An EL type.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElType {
    /// `Any`, the root of every type.
    ///
    /// NOTE: FerroTASK #253: also the item type of an empty literal
    /// container, which conforms to any container of its kind.
    Any,
    /// `Boolean`.
    Boolean,
    /// `Integer`, the 32-bit integers of LANG EL `master04-terminal_entities.adoc`
    /// §Literals.
    Integer,
    /// `Integer64`.
    Integer64,
    /// `Real`.
    Real,
    /// `Double`.
    Double,
    /// `String`.
    String,
    /// `Character`.
    Character,
    /// `Date` (BASE `Iso8601_date`).
    Date,
    /// `Date_time` (BASE `Iso8601_date_time`).
    DateTime,
    /// `Time` (BASE `Iso8601_time`).
    Time,
    /// `Duration` (BASE `Iso8601_duration`).
    Duration,
    /// `Uri`.
    Uri,
    /// `Terminology_code`.
    TerminologyCode,
    /// `List<T>`.
    List(Box<ElType>),
    /// `Set<T>`.
    Set(Box<ElType>),
    /// `Array<T>`.
    Array(Box<ElType>),
    /// `Map<K, V>`.
    Map(Box<ElType>, Box<ElType>),
    /// `Interval<T>`.
    Interval(Box<ElType>),
    /// The type of a tuple `[a, b, …]`, item by item.
    Tuple(Vec<ElType>),
    /// A type of the caller's model, by name (an RM `DATA_VALUE` type, a Task
    /// Planning context type, …).
    Model(String),
}

impl ElType {
    /// The rank of a numeric type in the promotion order `Integer` <
    /// `Integer64` < `Real` < `Double`, or `None` for any other type.
    #[must_use]
    pub fn numeric_rank(&self) -> Option<u8> {
        match self {
            ElType::Integer => Some(0),
            ElType::Integer64 => Some(1),
            ElType::Real => Some(2),
            ElType::Double => Some(3),
            _ => None,
        }
    }

    /// Whether this is `Integer` or `Integer64`.
    #[must_use]
    pub fn is_integral(&self) -> bool {
        matches!(self, ElType::Integer | ElType::Integer64)
    }

    /// Whether this is one of the four temporal types.
    #[must_use]
    pub fn is_temporal(&self) -> bool {
        matches!(
            self,
            ElType::Date | ElType::DateTime | ElType::Time | ElType::Duration
        )
    }

    /// Whether the BASE Foundation Types make this type `Ordered`: the
    /// numerics, `String`, `Character` and the temporal types.
    #[must_use]
    pub fn is_ordered(&self) -> bool {
        self.numeric_rank().is_some()
            || self.is_temporal()
            || matches!(self, ElType::String | ElType::Character)
    }

    /// The item type of a container, or `None` for any other type.
    ///
    /// NOTE: FerroTASK #257: the item type of a `Map` is its value type.
    #[must_use]
    pub fn item_type(&self) -> Option<&ElType> {
        match self {
            ElType::List(item) | ElType::Set(item) | ElType::Array(item) => Some(item),
            ElType::Map(_, value) => Some(value),
            _ => None,
        }
    }
}

impl fmt::Display for ElType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ElType::Any => f.write_str("Any"),
            ElType::Boolean => f.write_str("Boolean"),
            ElType::Integer => f.write_str("Integer"),
            ElType::Integer64 => f.write_str("Integer64"),
            ElType::Real => f.write_str("Real"),
            ElType::Double => f.write_str("Double"),
            ElType::String => f.write_str("String"),
            ElType::Character => f.write_str("Character"),
            ElType::Date => f.write_str("Date"),
            ElType::DateTime => f.write_str("Date_time"),
            ElType::Time => f.write_str("Time"),
            ElType::Duration => f.write_str("Duration"),
            ElType::Uri => f.write_str("Uri"),
            ElType::TerminologyCode => f.write_str("Terminology_code"),
            ElType::List(item) => write!(f, "List<{item}>"),
            ElType::Set(item) => write!(f, "Set<{item}>"),
            ElType::Array(item) => write!(f, "Array<{item}>"),
            ElType::Map(key, value) => write!(f, "Map<{key},{value}>"),
            ElType::Interval(item) => write!(f, "Interval<{item}>"),
            ElType::Tuple(items) => {
                f.write_str("[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str("]")
            }
            ElType::Model(name) => f.write_str(name),
        }
    }
}

/// What a feature name is looked up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope<'a> {
    /// The evaluation context itself: an unscoped variable, property,
    /// constant or function (LANG EL `master02-overview.adoc` §Execution
    /// Model, the "data context").
    Context,
    /// An instance of a type, the scoper `a` of `a.name`.
    Value(&'a ElType),
    /// A type used as a scoper (`EL_TYPE_REF`), for its class features.
    Type(&'a str),
}

/// The operands of an operator, as [`TypeEnv::operator`] is asked about them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operands<'a> {
    /// The operand of a prefix operator (`not`).
    Unary(&'a ElType),
    /// The left and right operands of an infix operator.
    Binary(&'a ElType, &'a ElType),
}

/// The caller's typing of names: the data context, its model's features, the
/// conformance of its model types, and the operators and conversions its
/// model adds to the EL operator tables.
///
/// LANG EL `master04-terminal_entities.adoc` §Built-in Functions: "there are
/// no built-in functions as such"; every function, on a Foundation type as on
/// a model type, is a feature the environment answers for.
pub trait TypeEnv {
    /// The type of the feature `name` in `scope`: a variable, property or
    /// constant when `args` is `None`, else a function called with arguments
    /// of the types `args`; `None` when there is no such feature.
    fn feature(&self, scope: Scope<'_>, name: &str, args: Option<&[ElType]>) -> Option<ElType>;

    /// The type of the bound variable `$name`.
    fn bound_variable(&self, _name: &str) -> Option<ElType> {
        None
    }

    /// The type `Self` denotes, when the context has one.
    fn self_type(&self) -> Option<ElType> {
        None
    }

    /// The type `Result` denotes, inside a function.
    fn result_type(&self) -> Option<ElType> {
        None
    }

    /// Whether `name` is a type of the model, so that a plain upper-case
    /// scoper that is no constant reads as a type reference.
    fn is_type(&self, _name: &str) -> bool {
        false
    }

    /// Whether the model type `sub` conforms to the model type `sup`; a type
    /// always conforms to itself.
    fn model_conforms(&self, _sub: &str, _sup: &str) -> bool {
        false
    }

    /// The result type of `operator` over `operands`, or `None` to leave the
    /// operator to the checker's own rules.
    ///
    /// The checker asks this before its operator table, so an answer here
    /// types an operator over model operands the table refuses (`<` over two
    /// quantities) and replaces a result the table gives (`/` over two
    /// integers).
    fn operator(&self, _operator: ElOperator, _operands: Operands<'_>) -> Option<ElType> {
        None
    }

    /// The type a value of `from` converts to where another type is expected
    /// (an argument, an operand, a declared type), or `None` when it converts
    /// to none.
    ///
    /// [`conforms`](crate::v1_1::el::check::conforms) accepts `from` wherever
    /// its conversion conforms, and an operator the table refuses is typed
    /// again over the converted operands. A conversion is applied once and
    /// never chained.
    fn conversion(&self, _from: &ElType) -> Option<ElType> {
        None
    }
}

/// A type error, located by byte offset in the source.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("EL type error at byte {at}: {kind}")]
pub struct ElTypeError {
    /// Byte offset of the ill-typed node.
    pub at: usize,
    /// What is wrong.
    pub kind: ElTypeErrorKind,
}

/// What an [`ElTypeError`] found.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ElTypeErrorKind {
    /// A name the environment does not type.
    #[error("`{name}` does not resolve")]
    Unresolved {
        /// The name as written.
        name: String,
    },
    /// `Self` or `Result` where the environment has none.
    #[error("`{name}` has no type in this context")]
    NoSuchVariable {
        /// `Self` or `Result`.
        name: &'static str,
    },
    /// An operator applied to operands it is not defined on.
    #[error("`{operator}` is not defined on {operands}")]
    Operands {
        /// The operator symbol.
        operator: &'static str,
        /// The operand types, rendered.
        operands: String,
    },
    /// A condition that is not `Boolean`.
    #[error("expected a Boolean, found {found}")]
    NotBoolean {
        /// The type found.
        found: ElType,
    },
    /// A quantifier over a value that is no container.
    #[error("expected a container, found {found}")]
    NotAContainer {
        /// The type found.
        found: ElType,
    },
    /// Two results with no common type.
    #[error("{first} and {second} have no common type")]
    NoCommonType {
        /// One result type.
        first: ElType,
        /// The other.
        second: ElType,
    },
    /// A value range that does not range over the tested type.
    #[error("the value range does not range over {subject}")]
    RangeMismatch {
        /// The tested type.
        subject: ElType,
    },
}
