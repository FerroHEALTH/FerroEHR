// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The proof that lowering drops no predicate: every bracket of the query
//! ([`written`]) is one constraint of the plan ([`applied`]).
//!
//! A predicate that reaches no constraint answers as if it were not written,
//! and nothing in the answer says so. A version predicate is not counted: its
//! three forms are lowered by one exhaustive `match`. No openEHR spec governs
//! the check: our own design.

use openehr_query::ast::{ObjectPath, PathPredicate, SelectQuery};
use openehr_query::visit::{Visit, walk_path_predicate};

use super::error::{AqlError, AqlFeatureError};
use super::ir::{EhrConstraint, NodeConstraint, PathTarget, QueryIr, Source};

/// The attribute names of `path`, none for no path, for a reader that knows a
/// path by its names alone.
///
/// # Errors
/// [`AqlFeatureError::UnsupportedPathPredicate`] for a predicate on a step,
/// which such a reader would drop.
pub(super) fn plain_names(path: Option<&ObjectPath>) -> Result<Vec<&str>, AqlError> {
    let parts = path.map_or(&[][..], |op| op.parts.as_slice());
    let mut names = Vec::with_capacity(parts.len());
    for part in parts {
        names.push(part.name.as_str());
        if part.predicate.is_some() {
            return Err(AqlFeatureError::UnsupportedPathPredicate(names.join("/")).into());
        }
    }
    Ok(names)
}

/// Checks that `ir`, lowered from `query`, holds every predicate it writes.
///
/// # Errors
/// [`AqlFeatureError::UnappliedPredicate`] when one reached no constraint.
pub(super) fn all_applied(query: &SelectQuery, ir: &QueryIr) -> Result<(), AqlError> {
    if written(query) == applied(ir) {
        Ok(())
    } else {
        Err(AqlFeatureError::UnappliedPredicate.into())
    }
}

/// The predicates `query` writes on classes, variables and path steps.
fn written(query: &SelectQuery) -> usize {
    let mut brackets = Brackets(0);
    brackets.visit_select_query(query);
    brackets.0
}

/// Counts the predicates it visits.
struct Brackets(usize);

impl<'ast> Visit<'ast> for Brackets {
    fn visit_path_predicate(&mut self, node: &'ast PathPredicate) {
        self.0 += 1;
        walk_path_predicate(self, node);
    }
}

/// The places of `ir` that hold a predicate of the query.
fn applied(ir: &QueryIr) -> usize {
    let on_classes = ir
        .sources
        .iter()
        .filter(|source| match source {
            Source::Ehr(ehr) => ehr.constraint != EhrConstraint::default(),
            Source::Rm(rm) => rm.constraint != NodeConstraint::default(),
            Source::Version(_) => false,
        })
        .count();
    let mut on_paths = 0;
    ir.for_each_path(&mut |target| {
        let leaf = match target {
            PathTarget::Data(leaf)
            | PathTarget::EhrStatus(leaf)
            | PathTarget::Attestations { leaf, .. } => leaf,
            PathTarget::Version { .. } | PathTarget::Ehr { .. } => return,
        };
        let anchor = leaf.anchor.iter().map(|step| &step.predicate);
        let fragment = leaf.fragment.iter().map(|step| &step.predicate);
        on_paths += std::iter::once(&leaf.root_predicate)
            .chain(anchor)
            .chain(fragment)
            .flatten()
            .count();
    });
    on_classes + on_paths
}
