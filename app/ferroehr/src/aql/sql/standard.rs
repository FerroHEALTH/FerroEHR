// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A standard predicate on a node or on an object below one (QUERY master03
//! §Standard predicate), read and compared as the same comparison in `WHERE`.
//!
//! A path that crosses a list, or steps onto a node row of its own, may reach
//! several values, and the predicate holds when some of them meet it, as a
//! comparison in `WHERE` keeps a row when some element does. Two paths through
//! one list or node read one element of it, as they do there. No openEHR spec
//! governs the SQL shapes: our own design.

use sea_query::{Expr, ExprTrait as _, Query, SelectStatement};

use crate::aql::compared::{Compared, PredicatePath};
use crate::aql::error::AqlError;
use crate::aql::ir::{Coercion, SUBJECT_IS_SELF, StdPredicate, StructureStep};
use crate::db::iden::Node;

use super::class::{self, Side, Stored, Truth};
use super::coerce::{coerce_rhs, coerce_value};
use super::compact::{subject_is_self, version_uid_text};
use super::expr::{binoper, cast, derived_col, fragment_source, iden, jsonb_path};
use super::jsonpath::jsonpath;
use super::pair::{At, compare_paths};
use super::partner::Partner;
use super::value::path_items;
use super::{Builder, ValueMode};

/// What the paths of a predicate start from.
#[derive(Clone, Copy)]
pub(super) enum Start<'a> {
    /// The node row of this alias.
    Node(&'a str),
    /// A jsonb object below a node.
    Object(&'a Expr),
}

/// The node rows and the list items the paths of one predicate go through,
/// each bound once.
struct Opened<'p> {
    rows: SelectStatement,
    /// The steps that lead to each, with its alias.
    steps: Vec<(&'p [String], String)>,
}

impl<'p> Opened<'p> {
    /// The alias of what `steps` lead to, if it is bound.
    fn at(&self, steps: &[String]) -> Option<String> {
        self.steps
            .iter()
            .find_map(|(held, alias)| (*held == steps).then(|| alias.clone()))
    }

    /// A new alias for what `steps` lead to.
    fn name(&mut self, steps: &'p [String]) -> String {
        let alias = match self.steps.len() {
            0 => "part".to_owned(),
            more => format!("part{more}"),
        };
        self.steps.push((steps, alias.clone()));
        alias
    }
}

/// What a path reads.
enum Read {
    /// The identifier of the bound version, a text the fragment does not hold.
    VersionUid(Expr),
    /// A stored value.
    Stored(Stored),
}

impl Read {
    /// The value in `mode`, a leaf of `path`.
    fn value(&self, mode: ValueMode, path: &PredicatePath) -> Expr {
        match self {
            Self::VersionUid(uid) => uid.clone(),
            Self::Stored(stored) => coerce_value(stored.clone(), mode, path.types.names()),
        }
    }
}

impl Builder<'_> {
    /// The standard predicate `sp` on `start`.
    ///
    /// # Errors
    /// [`crate::aql::error::SqlError::UnboundParameter`] for an unbound
    /// parameter, and the [`coerce_rhs`] refusals of a value the leaf's type
    /// cannot compare with.
    pub(super) fn standard_test(
        &self,
        start: Start<'_>,
        sp: &StdPredicate,
    ) -> Result<Expr, AqlError> {
        let mut opened = Opened {
            rows: Query::select(),
            steps: Vec::new(),
        };
        let test = match &sp.value {
            Compared::Value(bind) => {
                let value = self.bind_value(bind)?;
                match self.reach(start, &sp.path, 0, &mut opened)? {
                    Read::VersionUid(uid) => {
                        uid.binary(binoper(sp.op), cast(Expr::val(value), "text"))
                    }
                    Read::Stored(stored) => leaf_test(stored, sp, value)?,
                }
            }
            Compared::Path(other) => {
                let shared = shared_list(&sp.path, other);
                let left = self.reach(start, &sp.path, shared, &mut opened)?;
                let right = self.reach(start, other, shared, &mut opened)?;
                compare_paths(
                    Side::of_path(&sp.path),
                    sp.op,
                    Side::of_path(other),
                    |at, mode| {
                        Ok(match at {
                            At::Left => left.value(mode, &sp.path),
                            At::Right => right.value(mode, other),
                        })
                    },
                )?
            }
        };
        if opened.steps.is_empty() {
            return Ok(test);
        }
        let mut rows = opened.rows;
        rows.expr(Expr::val(1)).and_where(test);
        Ok(Expr::exists(rows))
    }

    /// The alias of the node row the leading steps of `path` reach from the node
    /// `root`, each step of them bound in `opened`.
    ///
    /// # Errors
    /// [`AqlError`] from the type condition of a step.
    fn last_node<'p>(
        &self,
        root: &str,
        path: &'p PredicatePath,
        opened: &mut Opened<'p>,
    ) -> Result<String, AqlError> {
        let mut node = root.to_owned();
        for (at, (name, types)) in path.names.iter().zip(&path.nodes).enumerate() {
            let steps = path.names.get(..=at).unwrap_or_default();
            if let Some(alias) = opened.at(steps) {
                node = alias;
                continue;
            }
            let alias = opened.name(steps);
            let step = StructureStep {
                attribute: name.clone(),
                node_types: types.clone(),
                predicate: None,
                multi_valued: false,
            };
            let conds = self.step_conds(&alias, &node, &step)?;
            opened.rows.from_as(Node::Table, iden(&alias));
            for cond in conds {
                opened.rows.and_where(cond);
            }
            node = alias;
        }
        Ok(node)
    }

    /// What `path` reads from `start`, with the node rows and the list items it
    /// goes through in `opened`. The first `shared` steps lead to the last list
    /// the other path goes through too.
    ///
    /// # Errors
    /// [`AqlError`] from the type condition of a node step.
    fn reach<'p>(
        &self,
        start: Start<'_>,
        path: &'p PredicatePath,
        shared: usize,
        opened: &mut Opened<'p>,
    ) -> Result<Read, AqlError> {
        let names = path.names.as_slice();
        let mut upto = 0;
        let mut node = String::new();
        let mut item = None;
        match start {
            Start::Object(object) => item = Some(object.clone()),
            Start::Node(root) => {
                node = self.last_node(root, path, opened)?;
                upto = path.nodes.len();
                let below = names.get(upto..).unwrap_or_default();
                if below == [SUBJECT_IS_SELF] {
                    return Ok(Read::Stored(Stored::whole(subject_is_self(&node))));
                }
                if upto == 0
                    && is_version_uid(below)
                    && let Some(voa) = self.root_version_alias(&node)
                {
                    return Ok(Read::VersionUid(version_uid_text(&voa)));
                }
            }
        }
        // The `value` of a data value of any type is read off the data value,
        // whose `_type` says how it compares.
        let (whole, stored): (usize, fn(Expr) -> Stored) = if path.dated {
            (names.len().saturating_sub(1), Stored::below)
        } else {
            (names.len(), Stored::whole)
        };
        let of = |item: Option<&Expr>, steps: &[String]| match item {
            Some(item) => item.clone(),
            None => fragment_source(
                &node,
                Some(&jsonpath(steps)),
                self.root_version_alias(&node).as_deref(),
                self.folder_refs().as_ref(),
            ),
        };
        let mut listed = false;
        let last = path.lists.last().copied().unwrap_or_default();
        let ends = [
            (shared > upto).then_some(shared),
            (last > shared.max(upto)).then_some(whole),
        ];
        for end in ends.into_iter().flatten() {
            let steps = names.get(..end).unwrap_or_default();
            let alias = if let Some(alias) = opened.at(steps) {
                alias
            } else {
                let below = names.get(upto..end).unwrap_or_default();
                let list = format!("{}[*]", jsonpath(below));
                let items = path_items(of(item.as_ref(), below), &list, None);
                let alias = opened.name(steps);
                opened.rows.from_function(items, iden(&alias));
                alias
            };
            item = Some(derived_col(&alias, &alias));
            upto = end;
            listed = true;
        }
        let below = names.get(upto..whole).unwrap_or_default();
        let reached = of(item.as_ref(), below);
        Ok(Read::Stored(stored(if listed && below.is_empty() {
            reached
        } else {
            jsonb_path(reached, &jsonpath(below), None)
        })))
    }
}

/// How many steps lead to the last list both paths go through, 0 without one.
fn shared_list(left: &PredicatePath, right: &PredicatePath) -> usize {
    left.lists
        .iter()
        .copied()
        .rfind(|end| right.lists.contains(end) && left.names.get(..*end) == right.names.get(..*end))
        .unwrap_or_default()
}

/// The comparison of `sp` with `value` on the value its path reads.
fn leaf_test(leaf: Stored, sp: &StdPredicate, value: sea_query::Value) -> Result<Expr, AqlError> {
    let side = Side::of_path(&sp.path);
    let types = side.leaf.types;
    if side.coercion == Coercion::Raw {
        return Partner::of(value, side.leaf).compare(sp.op, true, Truth::Two, |key| {
            Ok(class::key(leaf.clone(), key, types))
        });
    }
    let lhs = coerce_value(leaf, ValueMode::Value(side.coercion), types);
    Ok(lhs.binary(binoper(sp.op), coerce_rhs(value, side.coercion)?))
}

/// Whether a standard predicate's path is a versioned object's `uid/value`.
pub(super) fn is_version_uid(names: &[String]) -> bool {
    matches!(names, [uid, value] if uid == "uid" && value == "value")
}
