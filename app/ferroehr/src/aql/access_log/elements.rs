// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lists of an entry an access-log query opens into rows (#8439).
//!
//! A `SELECT` path through a list of the entry (`items`, `authorisations`)
//! answers a row per element, one row with an empty cell when the list is
//! empty, and the paths over one list read one element, in `SELECT`, `WHERE`
//! and `EXISTS`, as a list inside an entry of the record does
//! (`crate::aql::sql`). QUERY `master03-syntax.adoc` §Identified paths does not
//! say how many rows such a path answers: our own design (#8439).
//!
//! The statement opens each list once and answers, beside the record, the
//! place of the element a row reads, by which the row's cells are read out of
//! the record ([`super::project::cell`]).

use sea_query::{Alias, Expr, Func, JoinType, Query, SelectStatement};

use super::path::LogPath;
use super::{LogCell, LogCondition, LogPlan};
use crate::access_log::view::{LogReader, Restrictions, subject_withholds};

/// A list opened, and the alias its element is read under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Opened {
    /// The steps from the entry to the list.
    pub(super) steps: Vec<String>,
    /// The alias of its element, `v`, and the element's place, `n`.
    pub(super) alias: String,
}

/// The place of the element a row reads of one list a path crosses: the number
/// of steps to the list, and the place, `None` in an empty list.
pub type Place = (usize, Option<usize>);

/// The lists the `SELECT` paths of `plan` open for `reader`, each after the
/// list it lies in. A path the subject view leaves out opens none.
#[must_use]
pub fn selected(
    plan: &LogPlan,
    reader: LogReader,
    restrictions: &Restrictions,
) -> Vec<Vec<String>> {
    let mut lists: Vec<Vec<String>> = Vec::new();
    for column in &plan.columns {
        let LogCell::Path(path) = &column.value else {
            continue;
        };
        if reader == LogReader::Person && subject_withholds(&path.names(), restrictions) {
            continue;
        }
        for list in path.crossed() {
            if !lists.iter().any(|held| held == list) {
                lists.push(list.to_vec());
            }
        }
    }
    lists
}

/// The name of the output column with the place of the element a row reads of
/// the list at `at` of [`selected`].
#[must_use]
pub fn place_column(at: usize) -> String {
    format!("list_{at}")
}

/// The place of the element `path` reads of each list it crosses, when a row
/// reads the elements at `places` of `lists` ([`selected`]).
#[must_use]
pub fn places_of(path: &LogPath, lists: &[Vec<String>], places: &[Option<i64>]) -> Vec<Place> {
    path.crossed()
        .map(|list| {
            let place = lists
                .iter()
                .position(|held| held == list)
                .and_then(|at| places.get(at).copied().flatten())
                .and_then(|place| usize::try_from(place).ok())
                .and_then(|place| place.checked_sub(1));
            (list.len(), place)
        })
        .collect()
}

/// The lists the paths of `filter` cross that are not among `held`, each after
/// the list it lies in, without the paths `withheld` holds for. An `EXISTS`
/// asks for its path's existence and opens no list of the clause.
pub(super) fn tested(
    filter: &LogCondition,
    held: &[Opened],
    withheld: &impl Fn(&LogPath) -> bool,
) -> Vec<Vec<String>> {
    fn collect(
        condition: &LogCondition,
        held: &[Opened],
        withheld: &impl Fn(&LogPath) -> bool,
        lists: &mut Vec<Vec<String>>,
    ) {
        match condition {
            LogCondition::Constant(_) | LogCondition::Exists(_) => {}
            LogCondition::Not(inner) => collect(inner, held, withheld, lists),
            LogCondition::And(left, right) | LogCondition::Or(left, right) => {
                collect(left, held, withheld, lists);
                collect(right, held, withheld, lists);
            }
            LogCondition::Compare { path, .. }
            | LogCondition::Like { path, .. }
            | LogCondition::Matches { path, .. } => {
                if withheld(path) {
                    return;
                }
                for list in path.crossed() {
                    if !held.iter().any(|opened| opened.steps == list)
                        && !lists.iter().any(|found| found == list)
                    {
                        lists.push(list.to_vec());
                    }
                }
            }
        }
    }
    let mut lists = Vec::new();
    collect(filter, held, withheld, &mut lists);
    lists
}

/// The innermost list of `held` that `steps` goes through, and the steps left
/// below it.
pub(super) fn innermost<'h, 's>(
    held: &'h [Opened],
    steps: &'s [String],
) -> Option<(&'h Opened, &'s [String])> {
    held.iter()
        .filter_map(|opened| Some((opened, steps.strip_prefix(opened.steps.as_slice())?)))
        .min_by_key(|(_, rest)| rest.len())
}

/// The SQL/JSON path of `steps`.
pub(super) fn json_path(steps: &[String]) -> String {
    let members = steps.iter().map(|step| format!(".\"{step}\""));
    std::iter::once("$".to_owned()).chain(members).collect()
}

/// Joins to `select`, under `alias`, the elements of the list `steps` reach
/// from `data`, and one row of `NULL` for a list with none.
pub(super) fn join(select: &mut SelectStatement, data: Expr, steps: &[String], alias: &str) {
    let rows = format!("{alias}_e");
    let elements =
        Func::cust(Alias::new("jsonb_path_query"))
            .arg(data)
            .arg(Expr::cust_with_values(
                "($1)::jsonpath",
                [format!("{}[*]", json_path(steps))],
            ));
    let mut sub = Query::select();
    // NOTE: PostgreSQL docs §9.16.2, jsonb_path_query answers the items of a path in the
    // order of the document, so the row number is the element's place.
    sub.expr_as(
        Expr::col((Alias::new(&rows), Alias::new(&rows))),
        Alias::new("v"),
    )
    .expr_as(Expr::cust("row_number() OVER ()"), Alias::new("n"))
    .from_function(elements, Alias::new(&rows));
    select.join_lateral(
        JoinType::LeftJoin,
        sub,
        Alias::new(alias),
        Expr::cust("TRUE"),
    );
}
