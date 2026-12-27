// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How the operands of a comparison, a pattern and a function are typed: a path
//! to a whole text stands for its string in a pattern, a function and an order,
//! and the type of the path decides how the two sides of a comparison compare
//! (QUERY master03 §Comparison operators, §LIKE).

use super::analyze::{all_date_time, leaf_coercion};
use super::ir::{Coercion, FragmentStep, Operand, PathTarget, TypeSet, TypedLit};
use super::ir_impl::function_result;
use super::sql::class::{comparison, text_member};

/// The path of the string `target` stands for in a pattern, a function or an
/// order when it names a whole text, code or identifier ([`text_member`]), as
/// `c/name/value` for `c/name`; any other path unchanged.
///
/// With `rendition`, for `LIKE` and the string functions, a whole date/time or
/// duration stands for its ISO 8601 text too: QUERY master03 §LIKE takes data
/// that "has a String representation", as in its own example
/// `c/context/start_time LIKE '2019-0?-*'`.
pub(crate) fn as_text(mut target: PathTarget, rendition: bool) -> PathTarget {
    let (PathTarget::Data(leaf)
    | PathTarget::EhrStatus(leaf)
    | PathTarget::Attestations { leaf, .. }) = &mut target
    else {
        return target;
    };
    let iso = rendition && (all_date_time(&leaf.types) || leaf.types.names() == ["DV_DURATION"]);
    let Some(member) = text_member(leaf.types.names()).or(iso.then_some("value")) else {
        return target;
    };
    let string = TypeSet::single("String");
    leaf.coercion = leaf_coercion(&leaf.types, Some(member), &string);
    leaf.types = string;
    leaf.fragment.push(FragmentStep {
        name: member.to_owned(),
        predicate: None,
        multi_valued: false,
    });
    target
}

/// The operand `op` as a string function reads it: a path to a whole text or
/// date/time by its string ([`as_text`]).
pub(super) fn read_as_text(op: Operand) -> Operand {
    match op {
        Operand::Path(target) => Operand::Path(as_text(target, true)),
        other => other,
    }
}

/// The coercion for a comparison: a path's, the left one's of two, drives it,
/// and without a path the kind of value the function gives. Of two functions
/// the one that gives no text decides, so `a op b` reads as its mirror does.
pub(super) fn comparison_coercion(lhs: &Operand, rhs: &Operand) -> Coercion {
    match (lhs, rhs) {
        (Operand::Path(path), _) | (_, Operand::Path(path)) => comparison(path),
        (Operand::Function { func, .. }, Operand::Function { func: other, .. })
            if function_result(*func) == Coercion::Text =>
        {
            function_result(*other)
        }
        (Operand::Function { func, .. }, _) | (_, Operand::Function { func, .. }) => {
            function_result(*func)
        }
        (Operand::Literal(_) | Operand::Param(_), Operand::Literal(_) | Operand::Param(_)) => {
            Coercion::Raw
        }
    }
}

/// Retype a string literal operand as a temporal when the comparison context is
/// temporal (QUERY §Built-in Types/Dates and Times: a quoted value is typed
/// from its identified-path context, not the literal).
pub(super) fn retype_temporal(op: &mut Operand) {
    if let Operand::Literal(TypedLit::String(s)) = op {
        *op = Operand::Literal(TypedLit::Temporal(std::mem::take(s)));
    }
}
