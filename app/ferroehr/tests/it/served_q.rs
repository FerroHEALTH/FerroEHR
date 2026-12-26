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

/// The prefix of the names PostgreSQL gives the CTEs of the rows of named
/// EHRs, which a statement that selects its served facts writes beside `q`
/// so the facts read them too (`aql::sql::served`, #7553).
const NAMED: &str = "CTE ehr_";

/// Whether `node` is the plan of the query proper or of a CTE it reads.
fn of_query(node: &Value) -> bool {
    node.get("Subplan Name")
        .and_then(Value::as_str)
        .is_some_and(|name| name == SUBPLAN || name.starts_with(NAMED))
}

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
/// answer, in the same one-element shape, with the CTEs of named EHRs'
/// rows written beside it ([`NAMED`]) among its subplans. A planner that
/// folds `q` into the statement around it leaves no `CTE q`, and the whole
/// plan is then the plan of the query.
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
    fn named<'a>(node: &'a Value, found: &mut Vec<&'a Value>) {
        for child in node
            .get("Plans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if child
                .get("Subplan Name")
                .and_then(Value::as_str)
                .is_some_and(|name| name.starts_with(NAMED))
            {
                found.push(child);
            }
            named(child, found);
        }
    }
    let root = &plan[0]["Plan"];
    let q = find(root).unwrap_or(root);
    let mut beside = Vec::new();
    named(root, &mut beside);
    let mut q = q.clone();
    let hoisted: Vec<Value> = beside
        .into_iter()
        .filter(|cte| !contains(&q, cte))
        .cloned()
        .collect();
    if !hoisted.is_empty() {
        let mut plans = q
            .get("Plans")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        plans.extend(hoisted);
        q["Plans"] = Value::Array(plans);
    }
    json!([{ "Plan": q }])
}

/// Whether `node`'s tree holds `wanted`.
fn contains(node: &Value, wanted: &Value) -> bool {
    node == wanted
        || node
            .get("Plans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|child| contains(child, wanted))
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
            children.retain(|child| !of_query(child));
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
