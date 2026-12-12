// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! EL runtime values, the value environment a caller supplies, and the
//! evaluation errors.
//!
//! LANG EL `master02-overview.adoc` §Execution Model: "EL statements are
//! evaluated by an _evaluator_ against a _data context_". The data context is
//! the caller's [`ValueEnv`]; an absent value (`Void`, or data the context
//! does not hold) is `None` wherever an [`ElValue`] is expected.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// An EL runtime value.
///
/// NOTE: FerroTASK #266: the numbers have the sizes BASE
/// `foundation_types` gives them (`master03-primitive_types.adoc`).
#[derive(Debug, Clone, PartialEq)]
pub enum ElValue {
    /// A `Boolean`.
    Boolean(bool),
    /// An `Integer`, 32-bit.
    Integer(i32),
    /// An `Integer64`, 64-bit.
    Integer64(i64),
    /// A `Real`, 32-bit (IEEE 754 binary32).
    Real(f32),
    /// A `Double`, 64-bit (IEEE 754 binary64).
    Double(f64),
    /// A `String`.
    String(String),
    /// A `Character`.
    Character(char),
    /// A `Date`, as its ISO 8601 text.
    Date(String),
    /// A `Time`, as its ISO 8601 text.
    Time(String),
    /// A `Date_time`, as its ISO 8601 text.
    DateTime(String),
    /// A `Duration`, as its ISO 8601 text.
    Duration(String),
    /// A `Terminology_code`, as written.
    TerminologyCode(String),
    /// A `List<T>`.
    List(Vec<ElValue>),
    /// A `Set<T>`, without repeats.
    Set(Vec<ElValue>),
    /// An `Array<T>`.
    Array(Vec<ElValue>),
    /// A `Map<K, V>`, in insertion order.
    Map(Vec<(ElValue, ElValue)>),
    /// An `Interval<T>`.
    Interval(ElIntervalValue),
    /// A tuple.
    Tuple(Vec<ElValue>),
    /// An instance of a model type the environment owns.
    Object(ElObject),
}

/// An interval value; an absent bound is unbounded.
#[derive(Debug, Clone, PartialEq)]
pub struct ElIntervalValue {
    /// The lower bound and whether it is included.
    pub lower: Option<(Box<ElValue>, bool)>,
    /// The upper bound and whether it is included.
    pub upper: Option<(Box<ElValue>, bool)>,
}

/// An instance of a model type, opaque to the evaluator, which hands it back
/// to the environment as the scope of a feature.
///
/// Equality is identity: LANG EL `master05-expressions.adoc` §Equality
/// Operator gives "reference comparison" for every non-primitive type.
#[derive(Clone)]
pub struct ElObject {
    type_name: String,
    inner: Arc<dyn Any + Send + Sync>,
}

impl ElObject {
    /// Wraps `inner` as an instance of the model type `type_name`.
    pub fn new(type_name: impl Into<String>, inner: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            type_name: type_name.into(),
            inner,
        }
    }

    /// The model type name.
    #[must_use]
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    /// The wrapped instance, when it is a `T`.
    #[must_use]
    pub fn downcast<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.inner.downcast_ref()
    }
}

impl PartialEq for ElObject {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl fmt::Debug for ElObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ElObject")
            .field("type_name", &self.type_name)
            .finish_non_exhaustive()
    }
}

/// What a feature name is looked up in at run time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueScope<'a> {
    /// The data context itself.
    Context,
    /// A value, the scoper `a` of `a.name`.
    Value(&'a ElValue),
    /// A type used as a scoper, for its class features.
    Type(&'a str),
}

/// The caller's data context: the values of names and the features of its
/// model.
///
/// As with [`crate::v1_1::el::types::TypeEnv`], every function is a feature
/// the environment answers for; an argument that is absent is passed as
/// `None`, so the feature decides what an unknown argument means.
pub trait ValueEnv {
    /// The value of the feature `name` in `scope`: a variable, property or
    /// constant when `args` is `None`, else a function call; `Ok(None)` when
    /// the value is absent.
    ///
    /// # Errors
    /// An [`ElEvalError`] when the name does not resolve or the call fails.
    fn feature(
        &self,
        scope: ValueScope<'_>,
        name: &str,
        args: Option<&[Option<ElValue>]>,
        at: usize,
    ) -> Result<Option<ElValue>, ElEvalError>;

    /// The value of the bound variable `$name`; absent unless overridden.
    ///
    /// # Errors
    /// An [`ElEvalError`] when the environment cannot read it.
    fn bound_variable(&self, _name: &str, _at: usize) -> Result<Option<ElValue>, ElEvalError> {
        Ok(None)
    }

    /// The value of `Self`; absent unless overridden.
    fn self_value(&self) -> Option<ElValue> {
        None
    }

    /// The value of `Result`; absent unless overridden.
    fn result_value(&self) -> Option<ElValue> {
        None
    }

    /// Whether `name` is a type of the model (see
    /// [`crate::v1_1::el::types::TypeEnv::is_type`]).
    fn is_type(&self, _name: &str) -> bool {
        false
    }
}

/// An evaluation error, located by byte offset in the source.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("EL evaluation error at byte {at}: {kind}")]
pub struct ElEvalError {
    /// Byte offset of the node that failed.
    pub at: usize,
    /// What failed.
    pub kind: ElEvalErrorKind,
}

/// What an [`ElEvalError`] found.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ElEvalErrorKind {
    /// A name the environment does not hold.
    #[error("`{name}` does not resolve")]
    Unresolved {
        /// The name as written.
        name: String,
    },
    /// An operator over values it is not defined on (an expression the type
    /// checker would refuse).
    #[error("`{operator}` is not defined on {operands}")]
    Operands {
        /// The operator symbol.
        operator: &'static str,
        /// The operand kinds, rendered.
        operands: String,
    },
    /// A division or modulo by zero.
    #[error("`{operator}` by zero")]
    DivisionByZero {
        /// The operator symbol.
        operator: &'static str,
    },
    /// An integer result outside its type, 32 bits for `Integer` and 64 bits
    /// for `Integer64`.
    #[error("`{operator}` overflows")]
    Overflow {
        /// The operator symbol.
        operator: &'static str,
    },
    /// A real result that is not a finite number.
    #[error("`{operator}` has no finite result")]
    NotFinite {
        /// The operator symbol.
        operator: &'static str,
    },
    /// A BASE function with no result for these values (a partial date, a
    /// year out of range, an unparseable ISO 8601 text).
    ///
    /// NOTE: FerroTASK #272: no result is this typed error.
    #[error("`{function}` is undefined for these values")]
    Undefined {
        /// The BASE function name.
        function: &'static str,
    },
    /// Two values the Foundation Types do not order against each other.
    #[error("the values are not ordered against each other")]
    Incomparable,
    /// A quantifier over a value that is no container.
    #[error("expected a container")]
    NotAContainer,
    /// A condition that is not a Boolean.
    #[error("expected a Boolean")]
    NotBoolean,
    /// A regular expression that does not compile.
    #[error("invalid regular expression: {message}")]
    InvalidRegex {
        /// The compiler's message.
        message: String,
    },
    /// A failure the environment reports.
    #[error("{message}")]
    Environment {
        /// The environment's message.
        message: String,
    },
}
