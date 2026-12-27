// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The elements of a list inside one node's data (`participations`,
//! `mappings`, `identifiers`, `links`, …), bound one per row (#8439).
//!
//! QUERY master03 §Identified Paths says what a path addresses and is silent
//! on how many rows a path through such a list answers, so the grain is our
//! own design (#8439): the one the structure steps have. A list step is a
//! step binding as a structure step is ([`StepBinding`]): one row per
//! element, one row with an empty cell when the list is empty or absent, and
//! every path that shares the steps down to the list reads the same element.
//! A list below an element of another list is bound under that element.
//!
//! An element is an item of `jsonb_path_query` over the node row the statement
//! has bound already, so a binding reads no row of the store. The bound alias
//! has one column, of the alias's own name, as a function in FROM has
//! (PostgreSQL docs §7.2.1.4 Table Functions).
//!
//! A predicate on a step (QUERY master03 §Predicates) is a filter of the
//! jsonpath where that compares as WHERE does, and a condition on the element
//! where it does not: a date or a time, a whole data value, and a value of more
//! than one type, such as the `id/value` of a reference.

use sea_query::{Expr, ExprTrait as _, FunctionCall, JoinType, Query, SelectStatement};

use crate::aql::error::AqlError;
use crate::aql::ir::{FragmentStep, LeafPath, StructureStep};

use super::class::Stored;
use super::expr::{derived_col, extract_base, fragment_source, iden};
use super::jsonpath::filter_holds;
use super::value::path_items;
use super::{Builder, ValueMode};

/// One bound step prefix: the steps from `source` down, and the alias of the
/// node or the list element the last of them binds in this row.
#[derive(Debug, Clone)]
pub(super) struct StepBinding {
    pub(super) source: usize,
    pub(super) steps: Vec<StructureStep>,
    /// The fragment steps from that node down to a list step whose element the
    /// alias is; empty when the alias is the node.
    pub(super) list: Vec<FragmentStep>,
    pub(super) alias: String,
}

impl StepBinding {
    /// Whether `leaf` descends through this binding.
    pub(super) fn leads_to(&self, leaf: &LeafPath) -> bool {
        self.source == leaf.source.0
            && if self.list.is_empty() {
                leaf.anchor.starts_with(&self.steps)
            } else {
                leaf.anchor == self.steps && leaf.fragment.starts_with(&self.list)
            }
    }
}

/// The deepest element bound for a leaf: its alias, and how many of the leaf's
/// fragment steps lead to it.
#[derive(Debug, Clone)]
pub(super) struct BoundElement {
    alias: String,
    depth: usize,
}

impl BoundElement {
    /// The element's jsonb.
    fn value(&self) -> Expr {
        derived_col(&self.alias, &self.alias)
    }
}

/// The lengths of the fragment prefixes of `leaf` that end at a list step
/// below the first `depth` steps, shortest first.
fn lists_below(leaf: &LeafPath, depth: usize) -> Vec<usize> {
    (depth..leaf.fragment.len())
        .filter(|at| leaf.fragment.get(*at).is_some_and(|step| step.multi_valued))
        .map(|at| at + 1)
        .collect()
}

impl Builder<'_> {
    /// The deepest element the step bindings hold for `leaf`.
    pub(super) fn bound_element(&self, leaf: &LeafPath) -> Option<BoundElement> {
        self.step_bindings
            .iter()
            .filter(|binding| !binding.list.is_empty() && binding.leads_to(leaf))
            .max_by_key(|binding| binding.list.len())
            .map(|binding| BoundElement {
                alias: binding.alias.clone(),
                depth: binding.list.len(),
            })
    }

    /// Whether `leaf` crosses a list no element is bound for.
    pub(super) fn crosses_unbound_list(&self, leaf: &LeafPath) -> bool {
        let depth = self.bound_element(leaf).map_or(0, |element| element.depth);
        !lists_below(leaf, depth).is_empty()
    }

    /// Binds an element of every list `leaf` crosses that is not bound yet,
    /// off the node `at` its anchor reaches, and returns whether it bound one.
    ///
    /// In the statement itself without `host`, else in `host`'s FROM, where
    /// the WHERE clause binds its steps.
    ///
    /// # Errors
    /// [`AqlError`] from a predicate on a fragment step.
    pub(super) fn bind_elements(
        &mut self,
        leaf: &LeafPath,
        at: &str,
        mut host: Option<&mut SelectStatement>,
    ) -> Result<bool, AqlError> {
        let mut under = self.bound_element(leaf);
        let lists = lists_below(leaf, under.as_ref().map_or(0, |element| element.depth));
        let bound = !lists.is_empty();
        for end in lists {
            let prefix = if host.is_some() { "w" } else { "b" };
            let alias = format!("{prefix}{}", self.next_ctr());
            let inner = format!("{alias}_n");
            let mut rows = Query::select();
            rows.expr_as(derived_col(&inner, &inner), iden(&alias));
            self.open_list(leaf, at, under.as_ref(), end, (&mut rows, &inner))?;
            if let Some(host) = host.as_deref_mut() {
                host.from_function(one_or_empty(rows, &alias), iden(&alias));
            } else if self.streaming {
                self.q
                    .join_lateral(JoinType::LeftJoin, rows, iden(&alias), Expr::val(true));
            } else {
                self.q
                    .from_function(one_or_empty(rows, &alias), iden(&alias));
            }
            under = Some(self.hold_element(leaf, end, alias));
        }
        Ok(bound)
    }

    /// Adds to the FROM of the walk `sub` an element of every list `leaf`
    /// crosses that is not bound, off the node `at`, and returns the jsonb the
    /// leaf reads of the last of them with the bindings it made; `None` when
    /// the leaf crosses no unbound list.
    ///
    /// A walk adds no row for an empty list, as it adds none for a structure
    /// step that matches nothing.
    ///
    /// # Errors
    /// [`AqlError`] from a predicate on a fragment step.
    pub(super) fn walk_elements(
        &mut self,
        leaf: &LeafPath,
        mode: ValueMode,
        at: &str,
        sub: &mut SelectStatement,
    ) -> Result<Option<(Stored, Vec<StepBinding>)>, AqlError> {
        let mut under = self.bound_element(leaf);
        let lists = lists_below(leaf, under.as_ref().map_or(0, |element| element.depth));
        let mark = self.step_bindings.len();
        for end in lists {
            let alias = format!("f{}", self.next_ctr());
            self.open_list(leaf, at, under.as_ref(), end, (&mut *sub, &alias))?;
            under = Some(self.hold_element(leaf, end, alias));
        }
        // The read sees the elements bound, so it is made before they are let go.
        let read = under
            .filter(|_| self.step_bindings.len() > mark)
            .map(|element| self.with_kind(leaf, mode, |leaf| self.below_element(leaf, &element)))
            .transpose();
        let elements = self.step_bindings.split_off(mark);
        Ok(read?.map(|read| (read, elements)))
    }

    /// The value `leaf` reads in `mode` of the element bound for it, `None` without one.
    /// A list below that element which is not bound reads its first match.
    ///
    /// # Errors
    /// [`AqlError`] from a predicate on a fragment step.
    pub(super) fn element_read(
        &self,
        leaf: &LeafPath,
        mode: ValueMode,
    ) -> Result<Option<Stored>, AqlError> {
        self.bound_element(leaf)
            .map(|element| self.with_kind(leaf, mode, |leaf| self.below_element(leaf, &element)))
            .transpose()
    }

    /// Registers `alias` as the element of the list the first `end` fragment
    /// steps of `leaf` reach.
    fn hold_element(&mut self, leaf: &LeafPath, end: usize, alias: String) -> BoundElement {
        self.step_bindings.push(StepBinding {
            source: leaf.source.0,
            steps: leaf.anchor.clone(),
            list: leaf.fragment.iter().take(end).cloned().collect(),
            alias: alias.clone(),
        });
        BoundElement { alias, depth: end }
    }

    /// The jsonb the steps of `leaf` below `element` reach.
    fn below_element(&self, leaf: &LeafPath, element: &BoundElement) -> Result<Expr, AqlError> {
        let steps: &[FragmentStep] = leaf.fragment.get(element.depth..).unwrap_or_default();
        self.first_item(element.value(), steps)
    }

    /// The first item `steps` reach from the jsonb `data`, `data` itself
    /// without a step.
    ///
    /// # Errors
    /// [`AqlError`] from a step predicate's lowering.
    pub(super) fn first_item(&self, data: Expr, steps: &[FragmentStep]) -> Result<Expr, AqlError> {
        let Some(at) = steps.iter().position(|step| !filtered(step)) else {
            let (jp, vars) = self.steps_path(steps)?.unzip();
            return Ok(extract_base(data, jp.as_deref(), vars.flatten()));
        };
        let (upto, below) = steps.split_at(at + 1);
        let alias = format!("item{}", steps.len());
        let read = self.first_item(derived_col(&alias, &alias), below)?;
        let mut sub = Query::select();
        sub.expr(read.clone());
        self.open_items(&mut sub, data, upto, &alias)?;
        if !below.is_empty() {
            sub.and_where(read.is_not_null());
        }
        // NOTE: PostgreSQL docs §9.16.2, jsonb_path_query answers the items of a path in the
        // order of the document, so the one row is the first match.
        sub.limit(1);
        Ok(Expr::from(sub))
    }

    /// Adds to the FROM of `rows`, under `alias`, the items `steps` reach from
    /// the jsonb `data`, a predicate no jsonpath filter decides being a condition
    /// of `rows`.
    ///
    /// # Errors
    /// [`AqlError`] from a step predicate's lowering.
    pub(super) fn open_items(
        &self,
        rows: &mut SelectStatement,
        data: Expr,
        steps: &[FragmentStep],
        alias: &str,
    ) -> Result<(), AqlError> {
        let before = steps.len().saturating_sub(1);
        let (data, steps) = match steps.iter().take(before).rposition(|s| !filtered(s)) {
            Some(at) => {
                let (upto, below) = steps.split_at(at + 1);
                (self.first_item(data, upto)?, below)
            }
            None => (data, steps),
        };
        let mut steps = steps.to_vec();
        let held = steps
            .last_mut()
            .filter(|step| !filtered(step))
            .and_then(|step| step.predicate.take());
        let (jp, vars) = self
            .steps_path(&steps)?
            .unwrap_or_else(|| ("$".to_owned(), None));
        rows.from_function(path_items(data, &jp, vars), iden(alias));
        if let Some(pred) = held {
            for cond in self.object_conds(&derived_col(alias, alias), &pred)? {
                rows.and_where(cond);
            }
        }
        Ok(())
    }

    /// Opens in `rows`, under the alias beside it, the list the fragment steps of
    /// `leaf` up to `end` reach, from the element `under`, or from the data of
    /// the node `at` without one.
    fn open_list(
        &self,
        leaf: &LeafPath,
        at: &str,
        under: Option<&BoundElement>,
        end: usize,
        (rows, alias): (&mut SelectStatement, &str),
    ) -> Result<(), AqlError> {
        let from = under.map_or(0, |element| element.depth);
        let steps: &[FragmentStep] = leaf.fragment.get(from..end).unwrap_or_default();
        let data = match under {
            Some(element) => element.value(),
            None => self.node_data(leaf, at),
        };
        self.open_items(rows, data, steps, alias)
    }

    /// The jsonb of the node `at` that the fragment steps of `leaf` start in.
    pub(super) fn node_data(&self, leaf: &LeafPath, at: &str) -> Expr {
        let first = leaf.fragment.first().map(|step| format!("$.{}", step.name));
        let root = self.root_version_alias(at);
        let refs = self.folder_refs();
        fragment_source(at, first.as_deref(), root.as_deref(), refs.as_ref())
    }
}

/// Whether a jsonpath filter decides the predicate of `step`, or it has none.
pub(super) fn filtered(step: &FragmentStep) -> bool {
    step.predicate.as_ref().is_none_or(filter_holds)
}

/// The `LATERAL` FROM item of `rows`, whose one column is `alias`: its rows,
/// or one row of `NULL` when it has none, for a FROM list no join can be
/// written over ([`super::from::binding_rows`]).
fn one_or_empty(rows: SelectStatement, alias: &str) -> FunctionCall {
    let held = format!("{alias}_r");
    let mut one = Query::select();
    one.expr(Expr::val(1));
    let mut bound = Query::select();
    bound
        .expr_as(derived_col(&held, alias), iden(alias))
        .from_subquery(one, iden(&format!("{alias}_one")))
        .join_lateral(JoinType::LeftJoin, rows, iden(&held), Expr::val(true));
    sea_query::Func::cust(iden("LATERAL")).arg(Expr::from(bound))
}
