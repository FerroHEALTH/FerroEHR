// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Behaviour on the typed query IR ([`super::ir`]): the comparison strategy of
//! what a field, a path or a function gives, and the identified-path visitors.

use openehr_query::ast::{BuiltinFunction, StringFunction};

use super::ir::{
    ArchetypeConstraint, Coercion, EhrField, Expr, LeafPath, NameConstraint, NodeConstraint,
    Operand, PathTarget, QueryIr, SelectValue, VersionField,
};

impl VersionField {
    /// The typed comparison strategy the field's column reads under: the
    /// commit instant is temporal, `is_pending` boolean, every other field
    /// text.
    #[must_use]
    pub fn coercion(self) -> Coercion {
        match self {
            VersionField::TimeCommitted => Coercion::Temporal,
            VersionField::CommitAuditIsPending => Coercion::Boolean,
            _ => Coercion::Text,
        }
    }
}

impl EhrField {
    /// The typed comparison strategy the field's column reads under: the
    /// creation instant is temporal, every other field text.
    #[must_use]
    pub fn coercion(self) -> Coercion {
        match self {
            EhrField::TimeCreated => Coercion::Temporal,
            EhrField::EhrId | EhrField::SystemId | EhrField::Whole => Coercion::Text,
        }
    }
}

impl PathTarget {
    /// The typed comparison strategy of what the path reads.
    #[must_use]
    pub fn coercion(&self) -> Coercion {
        match self {
            PathTarget::Data(leaf)
            | PathTarget::EhrStatus(leaf)
            | PathTarget::Attestations { leaf, .. } => leaf.coercion,
            PathTarget::Version { field, .. } => field.coercion(),
            PathTarget::Ehr { field, .. } => field.coercion(),
        }
    }
}

/// The kind of value `func` gives (QUERY master03 §Functions, the result type
/// of each). A date/time function gives a String of the format it names.
pub(super) const fn function_result(func: BuiltinFunction) -> Coercion {
    match func {
        BuiltinFunction::Numeric(_)
        | BuiltinFunction::String(StringFunction::Length | StringFunction::Position) => {
            Coercion::Magnitude
        }
        BuiltinFunction::String(StringFunction::Contains) => Coercion::Boolean,
        BuiltinFunction::String(
            StringFunction::Substring | StringFunction::Concat | StringFunction::ConcatWs,
        )
        | BuiltinFunction::DateTime(_) => Coercion::Text,
    }
}

/// The coercion for a comparison: a path's, the left one's of two, drives it,
/// and without a path the kind of value the function gives. Of two functions
/// the one that gives no text decides, so `a op b` reads as its mirror does.
pub(super) fn comparison_coercion(lhs: &Operand, rhs: &Operand) -> Coercion {
    match (lhs, rhs) {
        (Operand::Path(path), _) | (_, Operand::Path(path)) => path.coercion(),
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

impl NodeConstraint {
    /// Whether the constraint asks anything beside its own archetype.
    #[must_use]
    pub fn asks_beyond_archetype(&self) -> bool {
        self.name.is_some() || !self.standard.is_empty() || !self.any_of.is_empty()
    }

    /// Whether `test` holds for the constraint or a member of an `OR` group
    /// at any depth.
    pub fn any(&self, test: &impl Fn(&Self) -> bool) -> bool {
        test(self) || self.any_of.iter().flatten().any(|member| member.any(test))
    }

    /// Adds the archetype `asked` to what must hold beside what already does.
    pub(super) fn ask_archetype(&mut self, asked: ArchetypeConstraint) {
        if self.archetype.is_none() {
            self.archetype = Some(asked);
        } else if self.archetype.as_ref() != Some(&asked) {
            self.any_of.push(vec![Self {
                archetype: Some(asked),
                ..Self::default()
            }]);
        }
    }

    /// Adds the name `asked` to what must hold beside what already does.
    pub(super) fn ask_name(&mut self, asked: NameConstraint) {
        if self.name.is_none() {
            self.name = Some(asked);
        } else if self.name.as_ref() != Some(&asked) {
            self.any_of.push(vec![Self {
                name: Some(asked),
                ..Self::default()
            }]);
        }
    }
}

impl LeafPath {
    /// The path of the `_type` beside this leaf, the `value` of a data value.
    pub(super) fn kind(&self) -> Self {
        let mut kind = self.clone();
        if let Some(last) = kind.fragment.last_mut() {
            "_type".clone_into(&mut last.name);
        }
        kind
    }

    /// The path of the object this leaf is a member of.
    pub(super) fn holder(&self) -> Self {
        let mut holder = self.clone();
        holder.fragment.pop();
        holder
    }
}

// ── identified-path visitors ─────────────────────────────────────────────────

impl Operand {
    /// Calls `f` on every identified path of this operand, nested function
    /// arguments included.
    pub fn for_each_path(&self, f: &mut impl FnMut(&PathTarget)) {
        match self {
            Operand::Path(t) => f(t),
            Operand::Function { args, .. } => args.iter().for_each(|a| a.for_each_path(f)),
            Operand::Literal(_) | Operand::Param(_) => {}
        }
    }
}

impl Expr {
    /// Calls `f` on every identified path of this predicate tree.
    pub fn for_each_path(&self, f: &mut impl FnMut(&PathTarget)) {
        match self {
            Expr::Compare { lhs, rhs, .. } => {
                lhs.for_each_path(f);
                rhs.for_each_path(f);
            }
            Expr::Exists(t) | Expr::Like { path: t, .. } | Expr::Matches { path: t, .. } => f(t),
            Expr::Const(_) => {}
            Expr::And(a, b) | Expr::Or(a, b) => {
                a.for_each_path(f);
                b.for_each_path(f);
            }
            Expr::Not(a) => a.for_each_path(f),
        }
    }
}

impl SelectValue {
    /// Calls `f` on every identified path of this column: the path itself, an
    /// aggregate's argument, or a function's arguments.
    pub fn for_each_path(&self, f: &mut impl FnMut(&PathTarget)) {
        match self {
            SelectValue::Path(t) | SelectValue::Aggregate { arg: Some(t), .. } => f(t),
            SelectValue::Function { args, .. } => args.iter().for_each(|a| a.for_each_path(f)),
            SelectValue::Aggregate { arg: None, .. } | SelectValue::Literal(_) => {}
        }
    }
}

impl QueryIr {
    /// Whether a SELECT column is an aggregate, which makes the result one row:
    /// AQL 1.1 defines no grouping (QUERY master03 §Aggregate functions), and
    /// an aggregate beside a plain projection is refused at planning.
    #[must_use]
    pub fn aggregates(&self) -> bool {
        self.select
            .iter()
            .any(|column| matches!(column.value, SelectValue::Aggregate { .. }))
    }

    /// Calls `f` on every identified path the query reads: the SELECT
    /// columns, the WHERE predicate and the ORDER BY keys.
    pub fn for_each_path(&self, f: &mut impl FnMut(&PathTarget)) {
        for column in &self.select {
            column.value.for_each_path(f);
        }
        if let Some(filter) = &self.filter {
            filter.for_each_path(f);
        }
        for key in &self.order_by {
            f(&key.path);
        }
    }
}
