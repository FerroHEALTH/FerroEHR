// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A standard predicate on a node or on an object below one (QUERY master03
//! §Standard predicate), read and compared as the same comparison in `WHERE`.
//!
//! A path that crosses a list, or steps onto a node row of its own, may reach
//! several values, and the predicate holds when some of them meet it, as a
//! comparison in `WHERE` keeps a row when some element does. Two paths through
//! one list or node read one element of it, as they do there: the two of one
//! comparison, and those of the comparisons of one bracket
//! ([`Builder::one_value_conds`]). No openEHR spec governs the SQL shapes: our own
//! design.

use sea_query::{Expr, ExprTrait as _, Query, SelectStatement};

use crate::aql::compared::{Compared, PredicatePath};
use crate::aql::error::AqlError;
use crate::aql::ir::{
    Coercion, NodeConstraint, SUBJECT_IS_SELF, StdPredicate, StructureStep, TypeSet,
};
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

impl Start<'_> {
    /// The kind of it.
    const fn place(self) -> Place {
        match self {
            Self::Node(_) => Place::Row,
            Self::Object(_) => Place::Object,
        }
    }
}

/// Whether the paths of a predicate start from a node row or from a jsonb object,
/// which decides the rows and lists they go through.
#[derive(Clone, Copy)]
pub(super) enum Place {
    /// [`Start::Node`].
    Row,
    /// [`Start::Object`].
    Object,
}

impl Place {
    /// The types of the leading steps of `path` that are node rows of their own:
    /// an object below a node holds none.
    fn nodes<'p>(self, path: &'p PredicatePath) -> &'p [TypeSet] {
        match self {
            Self::Row => &path.nodes,
            Self::Object => &[],
        }
    }

    /// How many of the names of `path` lead to each node row and each list it
    /// goes through, shortest first.
    fn opened<'p>(self, path: &'p PredicatePath) -> impl Iterator<Item = usize> + use<'p> {
        let nodes = self.nodes(path).len();
        let lists = path.lists.iter().copied().filter(move |end| *end > nodes);
        (1..=nodes).chain(lists)
    }

    /// The first `end` steps of `path`: their names, and the types of the node
    /// rows among them.
    fn steps<'p>(self, path: &'p PredicatePath, end: usize) -> Steps<'p> {
        let nodes = self.nodes(path);
        Steps {
            names: path.names.get(..end).unwrap_or_default(),
            nodes: nodes.get(..end).unwrap_or(nodes),
        }
    }

    /// Whether `left` and `right` go through one node row or list, the one the
    /// first `end` steps lead to.
    fn meet_at(self, left: &PredicatePath, right: &PredicatePath, end: usize) -> bool {
        self.opened(right).any(|other| other == end)
            && self.steps(left, end) == self.steps(right, end)
    }

    /// Whether a path of `sp` goes through a node row or a list.
    fn opens(self, sp: &StdPredicate) -> bool {
        paths(sp).any(|path| self.opened(path).next().is_some())
    }

    /// Whether two of the comparisons `c` joins with `AND` go through one node row
    /// or list, so that one element of it has to meet both.
    ///
    /// The members of an `OR` group are asked one by one: a predicate has no
    /// parentheses and `AND` binds tighter (QUERY `AqlParser.g4`,
    /// `nodePredicate`), so a comparison stands beside no group.
    pub(super) fn asks_one_value(self, c: &NodeConstraint) -> bool {
        c.standard.iter().enumerate().any(|(at, sp)| {
            let mut others = c.standard.iter().skip(at + 1).flat_map(paths);
            others.any(|other| {
                paths(sp).any(|path| self.opened(path).any(|end| self.meet_at(path, other, end)))
            })
        })
    }
}

/// The leading steps of a path. Two paths go on from one row or element where
/// theirs are equal, the types included, as two `WHERE` paths share a step.
#[derive(Clone, Copy, PartialEq)]
struct Steps<'p> {
    names: &'p [String],
    nodes: &'p [TypeSet],
}

/// The paths `sp` compares.
fn paths(sp: &StdPredicate) -> impl Iterator<Item = &PredicatePath> {
    let other = match &sp.value {
        Compared::Path(other) => Some(other),
        Compared::Value(_) => None,
    };
    std::iter::once(&sp.path).chain(other)
}

/// The node rows and the list items the paths of one predicate go through,
/// each bound once.
struct Opened<'p> {
    rows: SelectStatement,
    /// The steps that lead to each, with its alias.
    steps: Vec<(Steps<'p>, String)>,
}

impl<'p> Opened<'p> {
    /// Nothing bound yet.
    fn new() -> Self {
        Self {
            rows: Query::select(),
            steps: Vec::new(),
        }
    }

    /// The alias of what `steps` lead to, if it is bound.
    fn at(&self, steps: Steps<'_>) -> Option<String> {
        self.steps
            .iter()
            .find_map(|(held, alias)| (*held == steps).then(|| alias.clone()))
    }

    /// A new alias for what `steps` lead to.
    fn name(&mut self, steps: Steps<'p>) -> String {
        let alias = match self.steps.len() {
            0 => "part".to_owned(),
            more => format!("part{more}"),
        };
        self.steps.push((steps, alias.clone()));
        alias
    }

    /// `test` over what is bound, true when some of it meets it.
    fn some(mut self, test: Expr) -> Expr {
        if self.steps.is_empty() {
            return test;
        }
        self.rows.expr(Expr::val(1)).and_where(test);
        Expr::exists(self.rows)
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
    /// The standard predicate `sp` on `start`, alone.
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
        let beside: Vec<_> = paths(sp).collect();
        let mut opened = Opened::new();
        let test = self.opened_test(start, sp, &beside, &mut opened)?;
        Ok(opened.some(test))
    }

    /// The conditions of `c` on `start` when two of them read one element of a
    /// list or one node ([`Place::asks_one_value`]), and `None` when each holds
    /// on its own.
    ///
    /// Those that go through a list or a node are one `EXISTS` over one binding
    /// of each, as the comparisons of a `WHERE` clause are
    /// (`super::condition`).
    ///
    /// # Errors
    /// Those of [`Self::standard_test`] and of the other conditions of `c`.
    pub(super) fn one_value_conds(
        &self,
        start: Start<'_>,
        c: &NodeConstraint,
    ) -> Result<Option<Vec<Expr>>, AqlError> {
        if !start.place().asks_one_value(c) {
            return Ok(None);
        }
        let (through, closed): (Vec<_>, Vec<_>) =
            c.standard.iter().partition(|sp| start.place().opens(sp));
        let beside: Vec<_> = through.iter().copied().flat_map(paths).collect();
        let mut opened = Opened::new();
        let mut test: Option<Expr> = None;
        for sp in through {
            let one = self.opened_test(start, sp, &beside, &mut opened)?;
            test = Some(match test {
                Some(earlier) => earlier.and(one),
                None => one,
            });
        }
        let closed = NodeConstraint {
            standard: closed.into_iter().cloned().collect(),
            ..c.clone()
        };
        let mut conds = match start {
            Start::Node(node) => self.node_constraint_conds(node, &closed)?,
            Start::Object(object) => self.object_conds(object, &closed)?,
        };
        conds.extend(test.map(|test| opened.some(test)));
        Ok(Some(conds))
    }

    /// The comparison of `sp` on `start`, over what its paths bind in `opened`.
    fn opened_test<'p>(
        &self,
        start: Start<'_>,
        sp: &'p StdPredicate,
        beside: &[&PredicatePath],
        opened: &mut Opened<'p>,
    ) -> Result<Expr, AqlError> {
        match &sp.value {
            Compared::Value(bind) => {
                let value = self.bind_value(bind)?;
                match self.reach(start, &sp.path, beside, opened)? {
                    Read::VersionUid(uid) => {
                        Ok(uid.binary(binoper(sp.op), cast(Expr::val(value), "text")))
                    }
                    Read::Stored(stored) => leaf_test(stored, sp, value),
                }
            }
            Compared::Path(other) => {
                let left = self.reach(start, &sp.path, beside, opened)?;
                let right = self.reach(start, other, beside, opened)?;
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
                )
            }
        }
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
        let place = Start::Node(root).place();
        let mut node = root.to_owned();
        for (at, (name, types)) in path.names.iter().zip(&path.nodes).enumerate() {
            let steps = place.steps(path, at + 1);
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
    /// goes through in `opened`: one binding for each list a path of `beside`
    /// goes through too, and one for what the path reaches below its last.
    ///
    /// # Errors
    /// [`AqlError`] from the type condition of a node step.
    fn reach<'p>(
        &self,
        start: Start<'_>,
        path: &'p PredicatePath,
        beside: &[&PredicatePath],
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
        let place = start.place();
        let mut ends: Vec<usize> = place
            .opened(path)
            .filter(|end| *end > upto)
            .filter(|end| {
                beside
                    .iter()
                    .any(|other| !std::ptr::eq(*other, path) && place.meet_at(path, other, *end))
            })
            .collect();
        let last = path.lists.last().copied().unwrap_or_default();
        if last > ends.last().copied().unwrap_or(upto) {
            ends.push(whole);
        }
        for end in ends {
            let steps = place.steps(path, end);
            let alias = if let Some(alias) = opened.at(steps) {
                alias
            } else {
                let below = names.get(upto..end).unwrap_or_default();
                let each = format!("{}[*]", jsonpath(below));
                let data = of(item.as_ref(), below);
                let alias = opened.name(steps);
                opened
                    .rows
                    .from_function(path_items(data, &each, None), iden(&alias));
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
