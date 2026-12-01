// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The query proper inside a statement that selects the facts of the
//! versions it served (#6839).
//!
//! Such a statement wraps the query as `"q" AS MATERIALIZED (<query>)`
//! and reads the facts beside it. A test that holds the query's own text or
//! plan reads it through these helpers, which panic when the statement
//! carries no `q`, so an assertion never falls back to the whole statement.
//! No openEHR spec governs the SQL: our own design.

use serde_json::{Value, json};

/// The name the query proper is wrapped under, as the statement quotes it.
const NAME: &str = "\"q\" AS";

/// The keyword and parenthesis that open the query proper after [`NAME`].
const OPENING: &str = "MATERIALIZED (";

/// The name PostgreSQL gives the plan of the query proper.
const SUBPLAN: &str = "CTE q";

/// The text of the query proper inside `sql`.
///
/// # Panics
/// When `sql` does not wrap a query as `q`, or its parentheses do not close.
pub(crate) fn query_text(sql: &str) -> &str {
    let Some(at) = sql.find(NAME) else {
        panic!("the statement wraps no query as q:\n{sql}")
    };
    let after = &sql[at + NAME.len()..];
    let opened = after.trim_start();
    assert!(
        opened.starts_with(OPENING),
        "the query wrapped as q is not materialized:\n{sql}"
    );
    let start = sql.len() - opened.len() + OPENING.len();
    let mut depth = 1_usize;
    let mut quote: Option<char> = None;
    for (offset, c) in sql[start..].char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return &sql[start..start + offset];
                }
            }
            _ => {}
        }
    }
    panic!("the query wrapped as q does not close:\n{sql}")
}

/// The plan of the query proper inside `plan`, an `EXPLAIN (FORMAT JSON)`
/// answer, in the same one-element shape.
///
/// # Panics
/// When the plan carries no `CTE q` subplan.
pub(crate) fn query_plan(plan: &Value) -> Value {
    fn find(node: &Value) -> Option<&Value> {
        if node.get("Subplan Name").and_then(Value::as_str) == Some(SUBPLAN) {
            return Some(node);
        }
        node.get("Plans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find_map(find)
    }
    let root = &plan[0]["Plan"];
    let q = find(root).unwrap_or_else(|| panic!("the plan carries no {SUBPLAN}:\n{plan:#}"));
    json!([{ "Plan": q }])
}

/// `plan` with the plan of the query proper removed: what the statement
/// reads beside the query, in the same one-element shape.
///
/// # Panics
/// When the plan carries no `CTE q` subplan.
pub(crate) fn beside_query(plan: &Value) -> Value {
    fn prune(node: &mut Value, found: &mut bool) {
        if let Some(children) = node.get_mut("Plans").and_then(Value::as_array_mut) {
            let before = children.len();
            children
                .retain(|child| child.get("Subplan Name").and_then(Value::as_str) != Some(SUBPLAN));
            *found |= children.len() != before;
            for child in children {
                prune(child, found);
            }
        }
    }
    let mut root = plan[0]["Plan"].clone();
    let mut found = false;
    prune(&mut root, &mut found);
    assert!(found, "the plan carries no {SUBPLAN}:\n{plan:#}");
    json!([{ "Plan": root }])
}
