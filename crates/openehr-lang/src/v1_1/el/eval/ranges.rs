// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! Value ranges at run time: `matches`, case-table branches and intervals.

use std::cmp::Ordering;

use openehr_base::v1_3::foundation_types::time::iso8601_date::Iso8601Date;
use openehr_base::v1_3::foundation_types::time::iso8601_date_time::Iso8601DateTime;
use openehr_base::v1_3::foundation_types::time::iso8601_time::Iso8601Time;

use crate::v1_1::el::eval::ops::{compare, values_equal};
use crate::v1_1::el::eval::{error, interval_value, literal_value};
use crate::v1_1::el::value::{ElEvalError, ElEvalErrorKind, ElIntervalValue, ElValue};
use crate::v1_1::el::{ElMatcher, ElPrimitive};

/// Whether `value` lies in the `matches` range `matcher`.
pub(super) fn matches(
    value: &ElValue,
    matcher: &ElMatcher,
    at: usize,
) -> Result<bool, ElEvalError> {
    match matcher {
        ElMatcher::Values(values) => Ok(values
            .iter()
            .any(|candidate| values_equal(value, &literal_value(candidate)))),
        ElMatcher::Intervals(intervals) => {
            for interval in intervals {
                if contains(&interval_value(interval, at)?, value, at)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        ElMatcher::Regex(regex) => {
            let ElValue::String(text) = value else {
                return Err(mismatch(at));
            };
            regex_matches(regex, text, at)
        }
        ElMatcher::Pattern { pattern, range } => {
            let conforms = pattern_holds(pattern, value).ok_or_else(|| mismatch(at))?;
            match range {
                Some(range) if conforms => contains(&interval_value(range, at)?, value, at),
                _ => Ok(conforms),
            }
        }
    }
}

/// Whether `value` lies in a case-table branch range: equal to a value, in
/// an interval, or equal to a member of a list, array or set.
pub(super) fn in_primitive(
    value: &ElValue,
    range: &ElPrimitive,
    at: usize,
) -> Result<bool, ElEvalError> {
    match range {
        ElPrimitive::Value(candidate) => Ok(values_equal(value, &literal_value(candidate))),
        ElPrimitive::Interval(interval) => contains(&interval_value(interval, at)?, value, at),
        ElPrimitive::List(values) | ElPrimitive::Array(values) | ElPrimitive::Set(values) => {
            Ok(values
                .iter()
                .any(|candidate| values_equal(value, &literal_value(candidate))))
        }
        ElPrimitive::Map(_) => Err(mismatch(at)),
    }
}

/// Whether `interval` holds `value`.
pub(super) fn contains(
    interval: &ElIntervalValue,
    value: &ElValue,
    at: usize,
) -> Result<bool, ElEvalError> {
    let side =
        |bound: &Option<(Box<ElValue>, bool)>, above: Ordering| -> Result<bool, ElEvalError> {
            let Some((limit, included)) = bound else {
                return Ok(true);
            };
            let ordering =
                compare(value, limit).ok_or_else(|| error(at, ElEvalErrorKind::Incomparable))?;
            Ok(ordering == above || (*included && ordering == Ordering::Equal))
        };
    Ok(side(&interval.lower, Ordering::Greater)? && side(&interval.upper, Ordering::Less)?)
}

fn mismatch(at: usize) -> ElEvalError {
    error(
        at,
        ElEvalErrorKind::Operands {
            operator: "matches",
            operands: "a value outside the range's type".to_owned(),
        },
    )
}

/// Whether `text` matches a delimited regular expression as a whole.
///
/// NOTE: the crate's own reading; `DELIMITED_REGEX` names no dialect or
/// anchoring, so the body is a `regex` crate pattern over the whole string.
fn regex_matches(delimited: &str, text: &str, at: usize) -> Result<bool, ElEvalError> {
    let mut rest = delimited.chars();
    let opener = rest.next();
    let body = rest
        .as_str()
        .strip_suffix(|c| Some(c) == opener)
        .unwrap_or_default();
    let body = if opener == Some('/') {
        body.replace("\\/", "/")
    } else {
        body.to_owned()
    };
    let compiled = regex::Regex::new(&format!("^(?:{body})$")).map_err(|e| {
        error(
            at,
            ElEvalErrorKind::InvalidRegex {
                message: e.to_string(),
            },
        )
    })?;
    Ok(compiled.is_match(text))
}

/// How a constraint pattern field treats its component.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Required,
    Optional,
    Prohibited,
}

fn field(text: &str) -> Field {
    match text {
        "??" => Field::Optional,
        "XX" | "xx" => Field::Prohibited,
        _ => Field::Required,
    }
}

fn admits(rule: Field, present: bool) -> bool {
    match rule {
        Field::Required => present,
        Field::Optional => true,
        Field::Prohibited => !present,
    }
}

/// Whether `value` conforms to a date, time, date-time or duration
/// constraint pattern, `None` when the value is of another type.
///
/// The fields read as ADL2 cADL patterns do: letters require the component,
/// `??` makes it optional and `XX` prohibits it; a duration pattern lists
/// the designators a duration may carry.
fn pattern_holds(pattern: &str, value: &ElValue) -> Option<bool> {
    match value {
        ElValue::Date(text) => {
            let date = Iso8601Date {
                value: text.clone(),
            };
            let fields: Vec<&str> = pattern.split('-').collect();
            Some(date_holds(
                &fields,
                date.month().is_some(),
                date.day().is_some(),
            ))
        }
        ElValue::Time(text) => {
            let time = Iso8601Time {
                value: text.clone(),
            };
            Some(time_holds(
                pattern,
                time.minute().is_some(),
                time.second().is_some(),
            ))
        }
        ElValue::DateTime(text) => {
            let (date_pattern, time_pattern) = pattern.split_once('T')?;
            let at = Iso8601DateTime {
                value: text.clone(),
            };
            let fields: Vec<&str> = date_pattern.split('-').collect();
            Some(
                date_holds(&fields, at.month().is_some(), at.day().is_some())
                    && time_holds(time_pattern, at.minute().is_some(), at.second().is_some()),
            )
        }
        ElValue::Duration(text) => Some(duration_holds(pattern, text)),
        _ => None,
    }
}

fn date_holds(fields: &[&str], month: bool, day: bool) -> bool {
    let month_rule = fields.get(1).map_or(Field::Prohibited, |f| field(f));
    let day_rule = fields.get(2).map_or(Field::Prohibited, |f| field(f));
    admits(month_rule, month) && admits(day_rule, day)
}

fn time_holds(pattern: &str, minute: bool, second: bool) -> bool {
    let core = pattern
        .split(['Z', '+', '-', '\u{00B1}'])
        .next()
        .unwrap_or_default();
    let fields: Vec<&str> = core.split(':').collect();
    let minute_rule = fields.get(1).map_or(Field::Prohibited, |f| field(f));
    let second_rule = fields.get(2).map_or(Field::Prohibited, |f| field(f));
    admits(minute_rule, minute) && admits(second_rule, second)
}

/// Whether every designator `duration` carries is one `pattern` lists.
fn duration_holds(pattern: &str, duration: &str) -> bool {
    designators(duration)
        .iter()
        .all(|designator| designators(pattern).contains(designator))
}

/// The designators of a duration or a duration pattern, upper-cased, with
/// the time part's `M` told apart as `m`.
fn designators(text: &str) -> Vec<char> {
    let mut found = Vec::new();
    let mut in_time = false;
    for c in text.trim_start_matches('-').chars().skip(1) {
        match c.to_ascii_uppercase() {
            'T' => in_time = true,
            'M' if in_time => found.push('m'),
            letter @ ('Y' | 'M' | 'W' | 'D' | 'H' | 'S') => found.push(letter),
            _ => {}
        }
    }
    found
}
