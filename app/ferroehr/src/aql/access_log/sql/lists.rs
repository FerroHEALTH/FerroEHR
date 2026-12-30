// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lists a statement over the access log opens, the predicates that hold
//! their elements, and `EXISTS` over them (#8439): the SQL of
//! [`super::elements`]. No openEHR spec governs it: our own design.

use sea_query::{Alias, Expr, ExprTrait as _, Query, SelectStatement};

use super::elements::{self, Opened};
use super::{Builder, Reach, column, element, truth, unopened};
use crate::access_log::view::OBJECT_CLASSES;
use crate::aql::access_log::LogCondition;
use crate::aql::access_log::part::Part;
use crate::aql::access_log::path::{LogList, LogPath};
use crate::aql::error::AqlError;

impl Builder<'_> {
    /// The `WHERE` clause `filter`, its tests of one list reading one element:
    /// the one the row reads when it is in `opened`, else some element of it,
    /// opened under an alias of `prefix`.
    pub(super) fn clause(
        &self,
        filter: &LogCondition,
        opened: &[Opened],
        prefix: &str,
    ) -> Result<Expr, AqlError> {
        let withheld = |path: &LogPath| matches!(self.reach(path), Reach::Withheld);
        let lists = elements::tested(filter, opened, &withheld);
        if lists.is_empty() {
            return self.condition(filter, opened);
        }
        let mut some = one_row();
        let bound = self.open(&mut some, lists, opened, (prefix, true))?;
        some.and_where(self.condition(filter, &bound)?);
        Ok(Expr::exists(some))
    }

    /// Joins to `select` an element of each list of `lists`, under an alias of
    /// the prefix given, and returns `held` with them, marked as opened by the
    /// clause alone when `tested`.
    ///
    /// The predicate of a list reads the element before it is kept, and a list
    /// below that element in an `EXISTS` of its own, so the predicate holds
    /// when some item of that list meets it.
    pub(super) fn open(
        &self,
        select: &mut SelectStatement,
        lists: Vec<LogList>,
        held: &[Opened],
        (prefix, tested): (&str, bool),
    ) -> Result<Vec<Opened>, AqlError> {
        let mut opened = held.to_vec();
        for (at, list) in lists.into_iter().enumerate() {
            let alias = format!("{prefix}{at}");
            let kept = match list.held_to() {
                Some((predicate, bare)) => {
                    // The bare list comes first, so a path of the predicate reads this element.
                    let mut within = vec![Opened {
                        list: bare,
                        alias: elements::unheld(&alias),
                        tested: false,
                    }];
                    within.extend(opened.iter().cloned());
                    Some(self.clause(predicate, &within, &format!("{alias}_"))?)
                }
                None => None,
            };
            let steps: Vec<&str> = list.steps.iter().map(String::as_str).collect();
            let kept = if self.reader.opens_by_entry(&steps) {
                let named = names_objects();
                Some(kept.map_or(named.clone(), |kept| kept.and(named)))
            } else {
                kept
            };
            let outer = elements::innermost(&opened, &list.steps, &list.predicates);
            let (data, rest) = if let Some((outer, rest)) = outer {
                (element(outer), rest)
            } else {
                let part = Part::of(list.steps.first().map(String::as_str)).sql();
                (Expr::cust(part), list.steps.as_slice())
            };
            elements::join(select, data, rest, &alias, kept);
            opened.push(Opened {
                list,
                alias,
                tested,
            });
        }
        Ok(opened)
    }

    /// `EXISTS path`: whether the reader sees a value at `path`, below the
    /// elements the row reads, and whatever the other tests of the clause read.
    ///
    /// # Errors
    /// [`AqlError`] from a predicate on a step.
    pub(super) fn exists(&self, path: &LogPath, held: &[Opened]) -> Result<Expr, AqlError> {
        let part = match self.reach(path) {
            Reach::Withheld => return Ok(truth(false)),
            Reach::Column(name, _) => return Ok(column(name).is_not_null()),
            Reach::Single(part, steps) => {
                return Ok(Expr::cust_with_values(
                    format!("({part} #> $1::text[]) IS NOT NULL"),
                    [steps],
                ));
            }
            Reach::Many(part) => part,
        };
        let row: Vec<Opened> = held.iter().filter(|o| !o.tested).cloned().collect();
        let of_row = elements::innermost(&row, &path.steps, &path.predicates);
        let depth = of_row.map_or(0, |(list, _)| list.list.steps.len());
        if path.predicates.iter().any(|(at, _)| *at > depth) {
            let mut lists: Vec<LogList> = path.crossed().collect();
            lists.retain(|list| !row.iter().any(|opened| opened.list == *list));
            let mut some = one_row();
            let bound = self.open(&mut some, lists, &row, ("x", false))?;
            let value = match elements::innermost(&bound, &path.steps, &path.predicates) {
                Some((list, [])) => element(list),
                Some((list, rest)) => Expr::cust_with_exprs(
                    "($1 #> ($2)::text[])",
                    [element(list), Expr::val(format!("{{{}}}", rest.join(",")))],
                ),
                None => return Err(unopened()),
            };
            some.and_where(value.is_not_null());
            return Ok(Expr::exists(some));
        }
        Ok(match of_row {
            Some((list, [])) => element(list).is_not_null(),
            Some((list, rest)) => Expr::cust_with_exprs(
                "coalesce(jsonb_path_exists($1, ($2)::jsonpath), FALSE)",
                [element(list), Expr::val(elements::json_path(rest))],
            ),
            None => Expr::cust_with_values(
                format!("jsonb_path_exists({}, $1::jsonpath)", part.sql()),
                [elements::json_path(&path.steps)],
            ),
        })
    }
}

/// A statement that selects `1` once, for lists to be joined to.
fn one_row() -> SelectStatement {
    let mut one = Query::select();
    one.expr(Expr::val(1));
    let mut select = Query::select();
    select
        .expr(Expr::val(1))
        .from_subquery(one, Alias::new("one"));
    select
}

/// Whether the entry a row reads names its objects, as
/// [`view::names_objects`](crate::access_log::view::names_objects) says of it.
fn names_objects() -> Expr {
    let classes: Vec<String> = OBJECT_CLASSES
        .iter()
        .map(|class| format!("@.object.type == \"{class}\""))
        .collect();
    let summed = format!(
        "$.items[*] ? (!(exists(@.version_id) || {}))",
        classes.join(" || ")
    );
    let document = Part::of(Some("items")).sql();
    Expr::cust_with_values(
        format!(
            "(jsonb_path_exists({document}, ($1)::jsonpath) \
             AND NOT jsonb_path_exists({document}, ($2)::jsonpath))"
        ),
        ["$.items[*]".to_owned(), summed],
    )
}
