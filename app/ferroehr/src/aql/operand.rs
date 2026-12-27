// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How the operands of a comparison, a pattern and a function are typed: a path
//! to a whole text stands for its string, and the type of the path decides how
//! the two sides compare (QUERY master03 §Comparison operators, §LIKE).

use super::analyze::{all_date_time, leaf_coercion};
use super::ir::{Coercion, EhrField, FragmentStep, Operand, PathTarget, TypeSet, TypedLit};
use super::sql::class::text_member;

/// The path of the string `target` stands for in a comparison or an order when
/// it names a whole text, code or identifier ([`text_member`]), as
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

/// The operand `op` as it is compared, or read as a string with `rendition`: a
/// path to a whole text by its string ([`as_text`]).
pub(super) fn compared(op: Operand, rendition: bool) -> Operand {
    match op {
        Operand::Path(target) => Operand::Path(as_text(target, rendition)),
        other => other,
    }
}

/// The coercion for a comparison: the data-leaf operand's coercion drives it
/// (left preferred, then right); non-path/scalar pairs fall back to
/// [`Coercion::Raw`].
pub(super) fn comparison_coercion(lhs: &Operand, rhs: &Operand) -> Coercion {
    if let Operand::Path(t) = lhs {
        return target_coercion(t);
    }
    if let Operand::Path(t) = rhs {
        return target_coercion(t);
    }
    Coercion::Raw
}

pub(super) fn target_coercion(t: &PathTarget) -> Coercion {
    match t {
        PathTarget::Data(l)
        | PathTarget::EhrStatus(l)
        | PathTarget::Attestations { leaf: l, .. } => l.coercion,
        PathTarget::Version { field, .. } => field.coercion(),
        PathTarget::Ehr { field, .. } => {
            if *field == EhrField::TimeCreated {
                Coercion::Temporal
            } else {
                Coercion::Text
            }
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
