// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one place that writes a value into the text of a statement.
//!
//! PostgreSQL keeps one plan of a named statement after five executions when it
//! looks no dearer than the plans made for the values (PostgreSQL 18, "PREPARE",
//! "Notes"). That plan knows no bound value, so for a query over the population
//! it guesses how common the class, the archetype or the template is. The text
//! therefore states what the query itself names, and the kept plan is made for it.
//!
//! Statement texts reach the database's log and its statistics, so a text states
//! only what one of these functions admits: a text of our own, a class of the RM,
//! a part of an archetype id, and a template id the store holds a template under.
//! Anything else stays bound, whatever a request or a record says.
//! `scripts/checks/stated-values.sh` refuses a value written anywhere else. No
//! openEHR spec governs the planning of a statement: our own design (#8870).

use sea_query::Expr;

use crate::aql::lineage::ArchetypeLineage;

/// A text this crate writes, such as a class name or a state code of its own.
pub(super) fn own(text: &'static str) -> Expr {
    quoted(text)
}

/// [`own`] as the piece of a longer condition.
pub(super) fn own_text(text: &'static str) -> String {
    quote(text)
}

/// The condition that is true, which a bound `true` hides from a kept plan.
pub(super) fn yes() -> Expr {
    Expr::cust("TRUE")
}

/// The class `name`; `None` unless it is a class of the RM model, spelled as one.
pub(super) fn class(name: &str) -> Option<Expr> {
    let spelled = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    (spelled && openehr_rm::v1_2::model::class(name).is_some()).then(|| quoted(name))
}

/// The classes `names`, each stated or, when the model has no such class, bound.
pub(super) fn classes(names: &[String]) -> Vec<Expr> {
    names.iter().map(|name| class_or_bound(name)).collect()
}

/// The class `name` stated, or bound when the model has no such class.
fn class_or_bound(name: &str) -> Expr {
    class(name).unwrap_or_else(|| Expr::val(name.to_owned()))
}

/// A part of a decomposed archetype id: stated when it holds only what an id is
/// spelled with (BASE `base_types` master05 §Archetype HRID), bound otherwise.
///
/// The `%` and `\` of a `LIKE` pattern over an id pass too.
pub(super) fn archetype_part(part: &str) -> Expr {
    if admits_part(part) {
        quoted(part)
    } else {
        Expr::val(part.to_owned())
    }
}

/// Parts of archetype ids as a `text[]`: stated when each one may be, bound
/// otherwise.
pub(super) fn archetype_parts(parts: &[String]) -> Expr {
    if parts.iter().all(|part| admits_part(part)) {
        let list: Vec<String> = parts.iter().map(|part| quote(part)).collect();
        Expr::cust(["ARRAY[", &list.join(", "), "]::text[]"].concat())
    } else {
        Expr::val(parts.to_vec())
    }
}

/// The major version of an archetype id.
pub(super) fn major(version: i32) -> Expr {
    Expr::cust(version.to_string())
}

/// The template id `id`; `None` unless `stored` holds a template under exactly
/// this id, whatever characters it has.
pub(super) fn template(id: &str, stored: &ArchetypeLineage) -> Option<Expr> {
    stored.holds_template(id).then(|| quoted(id))
}

/// Whether `part` holds only what an archetype id, or a pattern over one, is
/// spelled with.
fn admits_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:%\\".contains(&b))
}

/// `text` as a literal expression.
fn quoted(text: &str) -> Expr {
    Expr::cust(quote(text))
}

/// `text` as a string constant by the rule of `quote_literal` (PostgreSQL 18,
/// "String Constants"): a quote is doubled, and a text with a backslash is an
/// `E''` constant with each one doubled.
///
/// Such a constant reads the same under either `standard_conforming_strings`.
fn quote(text: &str) -> String {
    let escaped = text.contains('\\');
    let mut out = String::with_capacity(text.len().saturating_add(3));
    if escaped {
        out.push('E');
    }
    out.push('\'');
    for c in text.chars() {
        if c == '\'' || c == '\\' {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests;
