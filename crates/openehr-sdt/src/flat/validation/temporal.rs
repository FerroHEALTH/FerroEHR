// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A `DV_DATE`, `DV_TIME` or `DV_DATE_TIME` against the `C_DATE`, `C_TIME` or `C_DATE_TIME` of
//! its template (AOM 1.4, AOM 2): the pattern with its zone, the ranges and `timezone_validity`.

use super::leaf::{check_times, outside};
use super::order::temporal_in_range;
use super::{ValidationKind, Validator};
use crate::flat::instance::Instance;
use crate::flat::webtemplate::model::{WebTemplateNode, WebTemplateRange};

/// `DV_DATE`/`DV_TIME`/`DV_DATE_TIME` against the `C_*` pattern and ISO range
/// (AOM 1.4 §"Constraints on dates and times").
pub(super) fn check_temporal<'i, I: Instance<'i>>(
    v: &mut Validator,
    instance: I,
    wt: &WebTemplateNode,
) {
    let Some(value) = instance.str_at("value") else {
        return;
    };
    if let Some(validation) = wt.inputs.first().and_then(|i| i.validation.as_ref()) {
        if let Some(pattern) = &validation.pattern
            && let Some(breach) = temporal_pattern_breach(pattern, value)
        {
            v.push(
                &wt.aql_path,
                format!(
                    "the temporal value does not satisfy the pattern '{pattern}': {}. \
                     {PATTERN_KEY}",
                    breach.explain(pattern)
                ),
                ValidationKind::PatternError,
            );
        }
        if let Some(range) = &validation.range
            && !temporal_in_range(&wt.rm_type, value, range)
        {
            outside(v, wt, "the temporal value", [range]);
        }
    }
    let meets = |pattern: &str| temporal_pattern_breach(pattern, value).is_none();
    let in_range = |range: &WebTemplateRange| temporal_in_range(&wt.rm_type, value, range);
    check_times(v, wt, "the temporal value", meets, in_range);
    check_timezone_validity(v, wt, value);
}

/// `C_TIME`/`C_DATE_TIME` `timezone_validity`: `1001` requires a timezone
/// designator, `1003` forbids one (`org.openehr.am.aom14.c_time.adoc`).
fn check_timezone_validity(v: &mut Validator, wt: &WebTemplateNode, value: &str) {
    let time = match value.split_once('T') {
        Some((_, time)) => time,
        None if wt.rm_type == "DV_TIME" => value,
        None => "",
    };
    let breach = match (wt.tz_validity, split_timezone(time).1) {
        (Some(1001), None) => "is missing a mandatory timezone",
        (Some(1003), Some(_)) => "carries a timezone the constraint disallows",
        _ => return,
    };
    v.push(
        &wt.aql_path,
        format!("the temporal value {breach}"),
        ValidationKind::PatternError,
    );
}

/// The one-line key to the temporal pattern symbols a refusal quotes (ADL 1.4
/// `master05-cadl.adoc` §"Date, Time and Date/Time" Patterns).
const PATTERN_KEY: &str = "Pattern key: a letter field (yyyy, mm, dd, HH, MM, SS) is required, \
                           ?? is optional, XX is not allowed, a number is that number only.";

/// The date and time fields of a temporal pattern, in pattern order.
const DATE_FIELDS: [&str; 3] = ["year", "month", "day"];
const TIME_FIELDS: [&str; 3] = ["hour", "minute", "second"];

/// How a temporal value breaks its pattern: the fields it carries that the pattern marks `XX`,
/// those the pattern requires that it lacks, those for which the pattern gives another number,
/// and the zone the pattern requires.
#[derive(Debug, Default, PartialEq, Eq)]
struct PatternBreach {
    not_allowed: Vec<&'static str>,
    missing: Vec<&'static str>,
    other_number: Vec<&'static str>,
    zone: Option<Zone>,
}

/// The zone a pattern requires of a time (AM `ADL2/master04.5-cadl_primitive_types.adoc` and
/// `ADL1.4/master05-cadl.adoc`, the timezone table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    /// `±hh`
    Hours,
    /// `±hh:mm` and `±hhmm`
    Full,
    /// `Z`
    Utc,
}

impl Zone {
    /// The zone that `designator`, the end of a pattern, requires.
    fn of_pattern(designator: &str) -> Self {
        if designator == "Z" {
            Self::Utc
        } else if designator.contains('M') {
            Self::Full
        } else {
            Self::Hours
        }
    }

    /// Whether a value with `designator` has this zone; `Z` meets each of them.
    fn is_met(self, designator: Option<&str>) -> bool {
        let Some(designator) = designator else {
            return false;
        };
        let digits = designator.chars().filter(char::is_ascii_digit).count();
        designator == "Z"
            || match self {
                Self::Hours => digits == 2,
                Self::Full => digits == 4,
                Self::Utc => false,
            }
    }

    /// The zone in words.
    fn words(self) -> &'static str {
        match self {
            Self::Hours => "a timezone of hours only, or Z",
            Self::Full => "a timezone of hours and minutes, or Z",
            Self::Utc => "the timezone Z",
        }
    }
}

impl PatternBreach {
    /// Explains the breach in plain words.
    fn explain(&self, pattern: &str) -> String {
        let mut parts = Vec::new();
        let pattern = canonical_pattern(pattern);
        let (pat_date, pat_time, _) = split_date_time(&pattern);
        let time_disallowed = !pat_time.is_empty() && pat_time.split(':').all(|seg| seg == "XX");
        if time_disallowed && self.not_allowed.iter().any(|f| TIME_FIELDS.contains(f)) {
            if pat_date.is_empty() {
                parts.push("the template allows no time here".to_owned());
            } else {
                parts
                    .push("the template allows a date only; a time is not allowed here".to_owned());
            }
            let date_extra: Vec<&str> = self
                .not_allowed
                .iter()
                .copied()
                .filter(|f| DATE_FIELDS.contains(f))
                .collect();
            if !date_extra.is_empty() {
                parts.push(format!("{} not allowed here", fields_phrase(&date_extra)));
            }
        } else if !self.not_allowed.is_empty() {
            parts.push(format!(
                "the value carries {}, which the template does not allow here",
                fields_phrase(&self.not_allowed)
            ));
        }
        if !self.other_number.is_empty() {
            parts.push(format!(
                "the pattern gives another number for {}",
                fields_phrase(&self.other_number)
            ));
        }
        if !self.missing.is_empty() {
            parts.push(format!(
                "the template requires {}, which the value lacks",
                fields_phrase(&self.missing)
            ));
        }
        if let Some(zone) = self.zone {
            parts.push(format!(
                "the template requires {}, which the value lacks",
                zone.words()
            ));
        }
        parts.join("; ")
    }
}

/// Joins field names as an English list: `hour`, `hour and minute`, `hour,
/// minute and second`.
fn fields_phrase(fields: &[&str]) -> String {
    match fields {
        [] => String::new(),
        [one] => format!("the {one}"),
        [init @ .., last] => format!("the {} and {last}", init.join(", ")),
    }
}

/// How a temporal value breaks the pattern of its template (ADL 1.4 `master05-cadl.adoc` and
/// ADL 2 `master04.5-cadl_primitive_types.adoc`, the patterns and the timezone table), or `None`.
fn temporal_pattern_breach(pattern: &str, value: &str) -> Option<PatternBreach> {
    let pattern = canonical_pattern(pattern);
    let (pat_date, pat_time, pat_zone) = split_date_time(&pattern);
    // A compact or an hour-only time ("103000", "10") has no `:` to tell it from a date.
    let (val_date, val_time, val_zone) = if pat_date.is_empty() {
        let (time, zone) = split_timezone(value);
        ("", time, zone)
    } else {
        split_date_time(value)
    };
    let mut breach = PatternBreach {
        zone: pat_zone
            .map(Zone::of_pattern)
            .filter(|zone| !zone.is_met(val_zone)),
        ..PatternBreach::default()
    };
    judge_segments(pat_date, val_date, '-', &DATE_FIELDS, &mut breach);
    judge_segments(pat_time, val_time, ':', &TIME_FIELDS, &mut breach);
    (breach != PatternBreach::default()).then_some(breach)
}

/// A temporal pattern in capitals with a `T` before its time; ADL 2 writes `xx` and
/// `yyyy-mm-dd hh:mm:XX` too (AM `ADL2/master04.5-cadl_primitive_types.adoc`).
pub(crate) fn canonical_pattern(pattern: &str) -> String {
    pattern.to_ascii_uppercase().replacen(' ', "T", 1)
}

/// The field at `index` of one temporal half; the compact form gives each two digits and the
/// year four.
fn field_at(half: &str, sep: char, index: usize) -> Option<&str> {
    let field = if half.contains(sep) {
        half.split(sep).nth(index)?
    } else {
        let (start, end) = match (sep, index) {
            ('-', 0) => (0, 4),
            ('-', _) => (2 * index + 2, 2 * index + 4),
            _ => (2 * index, 2 * index + 2),
        };
        half.get(start..end.min(half.len()))?
    };
    (!field.is_empty()).then_some(field)
}

/// Records which fields of one temporal half break its pattern half. A number in the pattern
/// stands for itself (`1995-??-XX`), and the fraction of a second is no part of the second (BASE
/// `foundation_types`, `Iso8601_time.fractional_second`).
fn judge_segments(
    pattern: &str,
    value: &str,
    sep: char,
    fields: &[&'static str; 3],
    breach: &mut PatternBreach,
) {
    if pattern.is_empty() {
        return;
    }
    let number = |field: &str| field.split(['.', ',']).next()?.parse::<u32>().ok();
    for (index, (segment, name)) in pattern
        .splitn(3, sep)
        .zip(fields.iter().copied())
        .enumerate()
    {
        match (segment, field_at(value, sep, index)) {
            ("XX", Some(_)) => breach.not_allowed.push(name),
            ("??" | "XX", _) => {}
            (_, None) => breach.missing.push(name),
            (_, Some(field)) => {
                if let Some(wanted) = number(segment)
                    && number(field) != Some(wanted)
                {
                    breach.other_number.push(name);
                }
            }
        }
    }
}

/// Splits a temporal value or pattern into its date, its time and the zone of that time. What
/// has no `T` and a `:` is a time alone.
pub(crate) fn split_date_time(s: &str) -> (&str, &str, Option<&str>) {
    let (date, time) = match s.split_once('T') {
        Some(halves) => halves,
        None if s.contains(':') => ("", s),
        None => (s, ""),
    };
    let (time, zone) = split_timezone(time);
    (date, time, zone)
}

/// Splits a time, in the extended or the compact form, or the time of a pattern from its zone:
/// `Z`, or `+`, `-` and in a pattern `±` with the fields behind it.
fn split_timezone(time: &str) -> (&str, Option<&str>) {
    match time.find(['+', '-', '±', 'Z']) {
        Some(at) => (time.get(..at).unwrap_or(time), time.get(at..)),
        None => (time, None),
    }
}
