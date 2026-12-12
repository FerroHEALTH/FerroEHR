// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `valid_value` of the `C_TEMPORAL` descendants: the ISO 8601 lexical
//! form, the pattern constraint and the interval list (`ADL2/master04.5`
//! §Constraints on Dates, Times and Durations).

use openehr_am::v2_4::aom2::constraint_model::primitive::c_date::CDate;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_date_time::CDateTime;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_duration::CDuration;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_time::CTime;
use openehr_base::prelude::{Interval, Iso8601Date, Iso8601DateTime, Iso8601Duration, Iso8601Time};
use openehr_base::v1_3::foundation_types::time::iso8601_duration_impl::DurationDesignator;
use openehr_base::validate::Validate;

/// The `C_DATE` violation of `v`.
pub(super) fn date(v: &str, c: &CDate) -> Option<String> {
    let value = Iso8601Date {
        value: v.to_owned(),
    };
    lexical(&value, v, "date")
        .or_else(|| {
            let pattern = c.pattern_constraint.as_deref()?;
            let fields = [value.year(), value.month(), value.day()];
            (!date_fields_match(pattern, fields)).then(|| mismatch(v, pattern))
        })
        .or_else(|| in_intervals(&value, c.constraint.as_deref(), v))
}

/// The `C_TIME` violation of `v`.
pub(super) fn time(v: &str, c: &CTime) -> Option<String> {
    let value = Iso8601Time {
        value: v.to_owned(),
    };
    lexical(&value, v, "time")
        .or_else(|| {
            let pattern = c.pattern_constraint.as_deref()?;
            let fields = [value.hour(), value.minute(), value.second()];
            (!time_matches(pattern, fields, v, value.timezone().is_some()))
                .then(|| mismatch(v, pattern))
        })
        .or_else(|| in_intervals(&value, c.constraint.as_deref(), v))
}

/// The `C_DATE_TIME` violation of `v`.
pub(super) fn date_time(v: &str, c: &CDateTime) -> Option<String> {
    let value = Iso8601DateTime {
        value: v.to_owned(),
    };
    lexical(&value, v, "date/time")
        .or_else(|| {
            let pattern = c.pattern_constraint.as_deref()?;
            let (date_pattern, time_pattern) = pattern.split_once('T')?;
            let date_ok =
                date_fields_match(date_pattern, [value.year(), value.month(), value.day()]);
            let time_ok = time_matches(
                time_pattern,
                [value.hour(), value.minute(), value.second()],
                v,
                value.timezone().is_some(),
            );
            (!(date_ok && time_ok)).then(|| mismatch(v, pattern))
        })
        .or_else(|| in_intervals(&value, c.constraint.as_deref(), v))
}

/// The `C_DURATION` violation of `v`: each designator it writes must be one the
/// pattern allows, of either sign (§Duration Constraints, Patterns).
pub(super) fn duration(v: &str, c: &CDuration) -> Option<String> {
    let value = Iso8601Duration {
        value: v.to_owned(),
    };
    lexical(&value, v, "duration")
        .or_else(|| {
            let pattern = c.pattern_constraint.as_deref()?;
            let (date_slots, time_slots) = duration_slots(pattern);
            let parts = value.parts()?;
            let all_allowed = parts.iter().all(|part| {
                let letter = part.designator.letter().to_ascii_uppercase();
                if is_time_designator(part.designator) {
                    time_slots.contains(letter)
                } else {
                    date_slots.contains(letter)
                }
            });
            (!all_allowed).then(|| mismatch(v, pattern))
        })
        .or_else(|| in_intervals(&value, c.constraint.as_deref(), v))
}

/// A lexical-form violation, when `value` breaks its own class invariants.
fn lexical<T: Validate>(value: &T, v: &str, kind: &str) -> Option<String> {
    let broken = value.invariants();
    (!broken.is_empty()).then(|| format!("{v:?} is not a valid ISO 8601 {kind}"))
}

/// The interval violation of `value`: none for an empty list, else it must lie
/// in one interval.
fn in_intervals<T: PartialOrd>(
    value: &T,
    constraint: Option<&[Interval<T>]>,
    v: &str,
) -> Option<String> {
    let intervals = constraint.unwrap_or_default();
    (!intervals.is_empty() && !intervals.iter().any(|iv| iv.has(value)))
        .then(|| format!("{v:?} is outside the permitted intervals"))
}

fn mismatch(v: &str, pattern: &str) -> String {
    format!("{v:?} does not match the pattern {pattern}")
}

/// Whether the date fields match the `yyyy-mm-dd` pattern fields.
fn date_fields_match(pattern: &str, fields: [Option<u32>; 3]) -> bool {
    pattern
        .split('-')
        .zip(fields)
        .all(|(slot, field)| field_matches(slot, field))
}

/// Whether the time fields and timezone match the `hh:mm:ss[zone]` pattern.
///
/// A zone suffix (`±hh`, `±hh:mm`, `±hhmm` or `Z`) requires a timezone, `Z`
/// that timezone itself; without one a timezone is optional.
fn time_matches(pattern: &str, fields: [Option<u32>; 3], v: &str, has_zone: bool) -> bool {
    let (body, zone) = match pattern.find(['±', '+', '-', 'Z']) {
        Some(at) => (pattern.get(..at).unwrap_or(pattern), pattern.get(at..)),
        None => (pattern, None),
    };
    let zone_ok = match zone {
        None => true,
        Some("Z") => v.ends_with('Z'),
        Some(_) => has_zone,
    };
    zone_ok
        && body
            .split(':')
            .zip(fields)
            .all(|(slot, field)| field_matches(slot, field))
}

/// Whether one field matches its pattern slot: letters require it, `??`
/// admits any, `XX` prohibits it, digits require that value.
fn field_matches(slot: &str, field: Option<u32>) -> bool {
    match slot {
        "??" => true,
        "XX" | "xx" => field.is_none(),
        s if s.chars().all(|c| c.is_ascii_digit()) => s.parse::<u32>().ok() == field,
        _ => field.is_some(),
    }
}

/// The date and time designators a duration pattern allows, upper-cased.
fn duration_slots(pattern: &str) -> (String, String) {
    let body = pattern.split('/').next().unwrap_or(pattern);
    let body = body.strip_prefix(['P', 'p']).unwrap_or(body);
    let (date, time) = body.split_once(['T', 't']).unwrap_or((body, ""));
    (date.to_ascii_uppercase(), time.to_ascii_uppercase())
}

fn is_time_designator(d: DurationDesignator) -> bool {
    matches!(
        d,
        DurationDesignator::Hours | DurationDesignator::Minutes | DurationDesignator::Seconds
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_patterns_require_admit_and_prohibit_fields() {
        assert!(date_fields_match(
            "yyyy-mm-dd",
            [Some(2024), Some(5), Some(1)]
        ));
        assert!(!date_fields_match(
            "yyyy-mm-dd",
            [Some(2024), Some(5), None]
        ));
        assert!(date_fields_match("yyyy-mm-??", [Some(2024), Some(5), None]));
        assert!(!date_fields_match(
            "yyyy-mm-XX",
            [Some(2024), Some(5), Some(1)]
        ));
        assert!(date_fields_match("1995-??-XX", [Some(1995), None, None]));
        assert!(!date_fields_match("1995-??-XX", [Some(1996), None, None]));
    }

    #[test]
    fn a_time_zone_suffix_requires_a_zone() {
        let fields = [Some(9), Some(30), None];
        assert!(time_matches("hh:mm:XX", fields, "09:30", false));
        assert!(!time_matches("hh:mm:XX±hh", fields, "09:30", false));
        assert!(time_matches("hh:mm:XX±hh", fields, "09:30+02", true));
        assert!(!time_matches("hh:mm:XXZ", fields, "09:30+02", true));
        assert!(time_matches("hh:mm:XXZ", fields, "09:30Z", true));
    }

    #[test]
    fn a_duration_pattern_names_its_slots_on_both_sides_of_t() {
        assert_eq!(duration_slots("Pwd"), ("WD".to_owned(), String::new()));
        assert_eq!(duration_slots("PThm"), (String::new(), "HM".to_owned()));
        assert_eq!(
            duration_slots("PWD/|P0W..P50W|"),
            ("WD".to_owned(), String::new())
        );
    }
}
