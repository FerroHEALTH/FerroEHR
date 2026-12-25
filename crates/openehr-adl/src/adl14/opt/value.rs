// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The value helpers: occurrences, binding URIs, code constraints, terms,
//! multiplicities and intervals.

/// Build the 1.4 `C_TERMINOLOGY_CODE.constraint` encoding
/// (`terminology::code[,code…][;assumed]`) the converter rewrites. An empty code
/// list yields an empty (unconstrained) string.
use std::collections::BTreeMap;

use openehr_am::v2_4::aom2::terminology::archetype_term::ArchetypeTerm;
use openehr_base::prelude::{Cardinality, Interval, MultiplicityInterval, TerminologyCode};
use openehr_its::opt14;

use crate::aom::build::{point_interval, proper_interval};

pub(super) fn code_constraint(
    terminology: Option<&str>,
    codes: &[String],
    assumed: Option<&str>,
) -> String {
    if codes.is_empty() {
        return String::new();
    }
    let term = terminology.unwrap_or("local");
    let mut out = format!("{term}::{}", codes.join(","));
    if let Some(a) = assumed {
        out.push(';');
        out.push_str(a);
    }
    out
}

pub(super) fn map_term(t: &opt14::types::ArchetypeTerm) -> ArchetypeTerm {
    let text = t.items.get("text").cloned().unwrap_or_default();
    let description = t.items.get("description").cloned().unwrap_or_default();
    let other_items: BTreeMap<String, String> = t
        .items
        .iter()
        .filter(|(k, _)| k.as_str() != "text" && k.as_str() != "description")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // Keep the map absent rather than empty for the common no-extras case.
    let other_items = (!other_items.is_empty()).then_some(other_items);
    ArchetypeTerm {
        code: t.code.clone(),
        text,
        description,
        other_items,
    }
}

pub(super) fn map_mult(iv: &opt14::types::Intervalofinteger) -> MultiplicityInterval {
    MultiplicityInterval {
        lower: iv.lower,
        upper: iv.upper,
        lower_unbounded: iv.lower_unbounded,
        upper_unbounded: iv.upper_unbounded,
        lower_included: iv.lower_included.unwrap_or(!iv.lower_unbounded),
        upper_included: iv.upper_included.unwrap_or(!iv.upper_unbounded),
    }
}

pub(super) fn map_cardinality(c: &opt14::types::Cardinality) -> Cardinality {
    Cardinality {
        interval: map_mult(&c.interval),
        is_ordered: c.is_ordered,
        is_unique: c.is_unique,
    }
}

/// Returns the AOM2 interval list for an AOM 1.4 numeric constraint: each
/// enumerated `list` value as a point interval, then the `range`.
///
/// AOM 1.4 `C_INTEGER`/`C_REAL` carry a `list` and a `range`
/// (AM `UML/classes/org.openehr.am.aom14.c_integer.adoc`); AOM2 has one
/// `constraint: List<Interval<T>>`, any member of which admits a value
/// (`org.openehr.am.aom2.c_integer.adoc`).
pub(super) fn enumerated_and_range<T: Copy>(
    list: &[T],
    range: Option<Interval<T>>,
) -> Vec<Interval<T>> {
    list.iter()
        .copied()
        .map(point_interval)
        .chain(range)
        .collect()
}

pub(super) fn int_interval(iv: &opt14::types::Intervalofinteger) -> Interval<i32> {
    interval(
        (iv.lower, iv.lower_unbounded, iv.lower_included),
        (iv.upper, iv.upper_unbounded, iv.upper_included),
    )
}

pub(super) fn real_interval(iv: &opt14::types::Intervalofreal) -> Interval<f64> {
    interval(
        (iv.lower, iv.lower_unbounded, iv.lower_included),
        (iv.upper, iv.upper_unbounded, iv.upper_included),
    )
}

/// Returns the AOM 2 interval between two OPT bounds, each its value, whether
/// it is unbounded, and whether it is included.
///
/// Two equal bounds are a point; a bound that does not say whether it is
/// included is, unless it is unbounded.
fn interval<T: Clone + PartialEq>(
    (lower, lower_unbounded, lower_included): (Option<T>, bool, Option<bool>),
    (upper, upper_unbounded, upper_included): (Option<T>, bool, Option<bool>),
) -> Interval<T> {
    match lower {
        Some(value) if upper.as_ref() == Some(&value) => point_interval(value),
        lower => proper_interval(
            lower,
            upper,
            lower_included.unwrap_or(!lower_unbounded),
            upper_included.unwrap_or(!upper_unbounded),
            lower_unbounded,
            upper_unbounded,
        ),
    }
}

pub(super) fn term_code(terminology_id: &str, code: &str) -> TerminologyCode {
    TerminologyCode {
        terminology_id: terminology_id.to_owned(),
        terminology_version: None,
        code_string: code.to_owned(),
        uri: None,
    }
}
