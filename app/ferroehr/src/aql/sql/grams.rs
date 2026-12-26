// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry of a `LIKE` that names a part of a text, in the party store.
//!
//! A text that matches a pattern holds every run of characters the pattern
//! names (QUERY master03 §LIKE), so it holds every three characters in a row
//! of each run. `idx_node_hot_value_grams` finds the `ELEMENT` rows that hold
//! them (`ext.text_grams`), whatever archetype and path they belong to. The
//! `LIKE` itself stays in the statement, so the entry removes work and no row:
//! it takes the characters as they are, case and accents included.
//!
//! The entry serves an `OR` too when an index serves each of its arms, a `LIKE`
//! by its runs and an equality by the value indexes, and all of them read one
//! object. It is the first row of each version that one arm keeps, as a range's
//! is, which the planner enters from the index for a rare part and probes from
//! the page's order for a common one.
//!
//! A run of digits, dots and hyphens alone is in no index, so a date costs a
//! commit nothing. A pattern with no other run of three characters has no entry,
//! which leaves out each one a number can match, since the number of an ordinal
//! is in no text. The clinical store has no such index, for what it would add to
//! every commit. No openEHR spec governs access paths: our own design.

use std::collections::BTreeSet;

use sea_query::{ArrayType, Expr, ExprTrait as _, Value};

use crate::aql::error::AqlError;
use crate::aql::ir::{self, LeafPath, PathTarget, QueryDomain};
use crate::db::iden::Node;

use super::Builder;
use super::anchor::{
    ELEMENT_LITERAL, RangeEntry, TextLeaf, ValueAnchor, held_value, leaf_step, text_leaf, text_test,
};
use super::expr::{call, col};

/// The most runs one pattern asks the index for: any of them keep every match,
/// and these are more than enough to find few rows.
const MOST_RUNS: usize = 32;

/// One arm of an `OR`, or a `LIKE` that stands alone: a test of one leaf an
/// index serves.
pub(super) struct Arm<'q> {
    leaf: &'q LeafPath,
    kind: TextLeaf,
    test: Test<'q>,
}

/// What an arm asks of the text of its leaf.
enum Test<'q> {
    /// It matches the SQL pattern, which names the runs.
    Like { pattern: String, runs: Vec<i64> },
    /// It is one of the texts.
    Equal(Vec<&'q str>),
}

impl<'a> Builder<'a> {
    /// The arms of `expr`, a `LIKE` or an `OR` that holds one, when an index
    /// serves each of them and all read one object; `None` for any other
    /// expression.
    pub(super) fn part_arms<'q>(&self, expr: &'q ir::Expr) -> Option<Vec<Arm<'q>>>
    where
        'a: 'q,
    {
        if self.ir.domain != QueryDomain::Demographic || self.range_entry == RangeEntry::Off {
            return None;
        }
        let mut arms: Vec<Arm<'q>> = Vec::new();
        let mut open = vec![expr];
        while let Some(expr) = open.pop() {
            if let ir::Expr::Or(a, b) = expr {
                open.push(b);
                open.push(a);
                continue;
            }
            let arm = self.part_arm(expr)?;
            if arms
                .first()
                .is_some_and(|first| first.leaf.source.0 != arm.leaf.source.0)
            {
                return None;
            }
            arms.push(arm);
        }
        arms.iter()
            .any(|arm| matches!(arm.test, Test::Like { .. }))
            .then_some(arms)
    }

    /// The arm `expr` is, or `None` when no index serves it.
    fn part_arm<'q>(&self, expr: &'q ir::Expr) -> Option<Arm<'q>>
    where
        'a: 'q,
    {
        let (leaf, test) = if let ir::Expr::Like {
            path: PathTarget::Data(leaf),
            pattern,
        } = expr
        {
            // NOTE: a pattern that cannot be read is refused where the WHERE clause lowers it.
            let pattern = self.like_pattern(pattern).ok()?;
            let runs = runs(&pattern);
            (leaf.as_ref(), Test::Like { pattern, runs })
        } else {
            let (leaf, texts) = self.equality(expr)?;
            (leaf, Test::Equal(texts))
        };
        let kind = text_leaf(&leaf.fragment)?;
        if !leaf_step(self.ir, leaf).is_some_and(|(types, _)| types.contains("ELEMENT")) {
            return None;
        }
        if let Test::Like { runs, .. } = &test
            && (runs.is_empty() || kind == TextLeaf::Code)
        {
            return None;
        }
        Some(Arm { leaf, kind, test })
    }

    /// The anchor of `arms` ([`Self::part_arms`]): the first row of each version
    /// one of them keeps, or `None` when their source has no version row.
    ///
    /// # Errors
    /// [`AqlError`] from the leaf steps' predicate lowering.
    pub(super) fn part_anchor(
        &mut self,
        arms: &[Arm<'_>],
    ) -> Result<Option<ValueAnchor>, AqlError> {
        let Some(first) = arms.first() else {
            return Ok(None);
        };
        let alone = arms.iter().all(|arm| arm.leaf == first.leaf);
        self.row_anchor(first.leaf, None, (true, alone), |builder, node| {
            let mut kept: Option<Expr> = None;
            for arm in arms {
                let mut keeps = arm.test.of(node, arm.kind);
                if let Some((_, Some(predicate))) = leaf_step(builder.ir, arm.leaf) {
                    for cond in builder.node_constraint_conds(node, predicate)? {
                        keeps = cond.and(keeps);
                    }
                }
                kept = Some(match kept {
                    Some(others) => others.or(keeps),
                    None => keeps,
                });
            }
            Ok((
                col(node, Node::RmType).eq(Expr::cust(ELEMENT_LITERAL)),
                kept.unwrap_or_else(|| Expr::val(true)),
            ))
        })
    }
}

impl Test<'_> {
    /// The test of the `ELEMENT` row `node`, whose leaf is of `kind`.
    fn of(&self, node: &str, kind: TextLeaf) -> Expr {
        match self {
            Self::Equal(texts) => text_test(node, kind, texts),
            Self::Like { pattern, runs } => {
                let text = || held_value(node, "node_search_text", Node::ValueText);
                let runs = Value::Array(
                    ArrayType::BigInt,
                    Some(Box::new(runs.iter().copied().map(Value::from).collect())),
                );
                // The pattern is tested first, since it costs less than the runs, and in a
                // CASE, whose share of the rows the planner does not guess from the pattern:
                // the statistics of the runs say how rare the part is.
                Expr::cust_with_exprs(
                    "CASE WHEN $1 LIKE $2 THEN true END",
                    [text(), Expr::val(pattern.as_str())],
                )
                .and(Expr::cust_with_exprs(
                    "$1 @> CAST($2 AS bigint[])",
                    [call("text_grams", vec![text()]), Expr::val(runs)],
                ))
            }
        }
    }
}

/// The characters the SQL pattern `pattern` names, `None` for a wildcard.
fn letters(pattern: &str) -> impl Iterator<Item = Option<char>> {
    let mut chars = pattern.chars();
    std::iter::from_fn(move || {
        Some(match chars.next()? {
            '%' | '_' => None,
            '\\' => Some(chars.next()?),
            letter => Some(letter),
        })
    })
}

/// Up to [`MOST_RUNS`] of the runs of three characters that every text
/// matching the SQL pattern `pattern` holds and the index has, each the number
/// `ext.text_grams` makes of it, in order.
fn runs(pattern: &str) -> Vec<i64> {
    let mut found = BTreeSet::new();
    let mut before: [Option<char>; 2] = [None, None];
    for letter in letters(pattern) {
        if let ([Some(a), Some(b)], Some(c)) = (before, letter)
            && ![a, b, c].into_iter().all(in_a_number)
        {
            let [a, b, c] = [a, b, c].map(|letter| i64::from(u32::from(letter)));
            found.insert((a << 42) | (b << 21) | c);
        }
        before = [before[1], letter];
        if found.len() == MOST_RUNS {
            break;
        }
    }
    found.into_iter().collect()
}

/// Whether `letter` is one a number in plain decimal form or a date holds; the
/// index has no run of such letters alone.
fn in_a_number(letter: char) -> bool {
    letter.is_ascii_digit() || matches!(letter, '.' | '-')
}

#[cfg(test)]
mod tests {
    use super::runs;
    use crate::aql::sql::expr::aql_like_to_sql;

    /// The runs of the AQL pattern `pattern`, as text.
    fn named(pattern: &str) -> Vec<String> {
        let letter = |bits: i64| {
            u32::try_from(bits & 0x1f_ffff)
                .ok()
                .and_then(char::from_u32)
                .expect("a code point")
        };
        runs(&aql_like_to_sql(pattern))
            .into_iter()
            .map(|run| {
                [letter(run >> 42), letter(run >> 21), letter(run)]
                    .iter()
                    .collect()
            })
            .collect()
    }

    /// Only characters that stand together in every match make a run
    /// (QUERY master03 §LIKE): a wildcard parts them, an escaped one is a
    /// character, and case and accents are kept.
    #[test]
    fn a_pattern_names_the_runs_every_match_holds() {
        for (pattern, expected) in [
            ("*Proef*", vec!["Pro", "oef", "roe"]),
            ("Ada", vec!["Ada"]),
            ("*Ad*Pr*", vec![]),
            ("*A?a*", vec![]),
            ("*Zoë*", vec!["Zoë"]),
            (r"*a\*b*", vec!["a*b"]),
            ("*50%*", vec!["50%"]),
            (r"*a\\b*", vec![r"a\b"]),
            ("*😀ab*", vec!["😀ab"]),
            ("*SYN-195*", vec!["N-1", "SYN", "YN-"]),
            ("*1980-01-01*", vec![]),
            ("*", vec![]),
        ] {
            assert_eq!(named(pattern), expected, "{pattern}");
        }
    }

    /// A long pattern asks for a bounded number of runs.
    #[test]
    fn a_long_pattern_asks_for_few_runs() {
        let long: String = ('a'..='z').chain('A'..='Z').collect();
        assert_eq!(runs(&long).len(), super::MOST_RUNS);
    }

    /// The number of an ordinal is in no text the index holds, so a pattern
    /// it could match names no run and has no entry.
    #[test]
    fn a_pattern_a_number_may_match_names_no_run() {
        assert_eq!(runs("%195%"), Vec::<i64>::new());
        assert_eq!(runs(r"-1.5%"), Vec::<i64>::new());
        assert_ne!(runs("%SYN-195%"), Vec::<i64>::new());
    }
}
