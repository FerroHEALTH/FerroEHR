// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How a value stands to the limits of a range. A date, a time or a duration may leave open
//! which of several instants or lengths it is; it is outside only when all of them are.

#![expect(
    clippy::disallowed_types,
    reason = "a Web Template range bound is a JSON number or string on the wire (ITS-REST \
              Simplified Formats), so serde_json::Value is the subject matter (#1694)"
)]

use std::cmp::Ordering;

use openehr_base::v1_3::foundation_types::time::iso8601_date_time::Iso8601DateTime;
use openehr_base::v1_3::foundation_types::time::iso8601_time::Iso8601Time;
use serde_json::Value;

use crate::flat::webtemplate::model::WebTemplateRange;

/// How the least and the greatest that a value can be compare to the limit.
struct Standing {
    least: Ordering,
    greatest: Ordering,
}

/// Whether a value can lie in `range`, by how it stands to a limit; a limit that is absent or
/// does not compare holds nothing back (BASE `interval.adoc`, `has`).
fn within(range: &WebTemplateRange, stands: impl Fn(&Value) -> Option<Standing>) -> bool {
    let inside = |order: Ordering, side: Ordering, op: &Option<String>, left_out: &str| {
        order == side || (order == Ordering::Equal && op.as_deref() != Some(left_out))
    };
    let above = range.min.as_ref().and_then(&stands);
    let below = range.max.as_ref().and_then(&stands);
    above.is_none_or(|s| inside(s.greatest, Ordering::Greater, &range.min_op, ">"))
        && below.is_none_or(|s| inside(s.least, Ordering::Less, &range.max_op, "<"))
}

/// Whether `value` lies in a numeric range.
pub(crate) fn in_range(value: f64, range: &WebTemplateRange) -> bool {
    within(range, |bound| {
        let order = value.partial_cmp(&bound.as_f64()?)?;
        Some(Standing {
            least: order,
            greatest: order,
        })
    })
}

// ── dates and times ───────────────────────────────────────────────────────────

/// Whole seconds and the part of a second after them; a part of `1.0` is the last instant
/// before the next second. A date alone counts whole days.
type Instant = (i64, f64);

/// The first and the last instant a date or a time can be, by its own clock, and its zone in
/// minutes.
struct Moment {
    first: Instant,
    last: Instant,
    zone: Option<i32>,
}

/// Whether a `DV_DATE`, `DV_TIME` or `DV_DATE_TIME` can lie in a range. A partial value is any
/// of the instants it leaves open, and one that does not parse is for the RM invariants.
pub(crate) fn temporal_in_range(rm_type: &str, value: &str, range: &WebTemplateRange) -> bool {
    within(range, |bound| {
        let bound = bound.as_str()?;
        if rm_type == "DV_TIME" {
            let (value, bound) = (time(value)?, time(bound)?);
            // NOTE: RM `dv_time.adoc`, `magnitude`, leaves the zone out and ADL2 master04.5 gives
            // zones to limits, so times of two zones are not compared: our own design.
            if value.zone != bound.zone {
                return None;
            }
            return stands(&value, &bound);
        }
        if rm_type == "DV_DATE" {
            return stands(&date(value)?, &date(bound)?);
        }
        let (value, bound) = (date_time(value)?, date_time(bound)?);
        if value.zone == bound.zone {
            stands(&value, &bound)
        } else {
            stands(&in_utc(&value), &in_utc(&bound))
        }
    })
}

fn stands(value: &Moment, bound: &Moment) -> Option<Standing> {
    Some(Standing {
        least: value.first.partial_cmp(&bound.last)?,
        greatest: value.last.partial_cmp(&bound.first)?,
    })
}

/// A moment by the clock of UTC. One without a zone can be in any, from 12 hours behind to 14
/// ahead (BASE `time_definitions.adoc`, `Min_timezone_hour` and `Max_timezone_hour`).
fn in_utc(moment: &Moment) -> Moment {
    let (ahead, behind) = moment.zone.map_or((14 * 60, -12 * 60), |zone| (zone, zone));
    let earlier = |(second, part): Instant, minutes: i32| (second - 60 * i64::from(minutes), part);
    Moment {
        first: earlier(moment.first, ahead),
        last: earlier(moment.last, behind),
        zone: Some(0),
    }
}

/// From the second `from` up to the second `to`, which is left out.
fn between(from: i64, to: i64, zone: Option<i32>) -> Moment {
    Moment {
        first: (from, 0.0),
        last: (to - 1, 1.0),
        zone,
    }
}

fn time(text: &str) -> Option<Moment> {
    let value = Iso8601Time {
        value: text.to_owned(),
    };
    let zone = value.timezone();
    let hour = i64::from(value.hour()?) * 3600;
    let Some(minute) = value.minute() else {
        return Some(between(hour, hour + 3600, zone));
    };
    let minute = hour + i64::from(minute) * 60;
    let Some(second) = value.second() else {
        return Some(between(minute, minute + 60, zone));
    };
    let instant = (
        minute + i64::from(second),
        value.fractional_second().unwrap_or(0.0),
    );
    Some(Moment {
        first: instant,
        last: instant,
        zone,
    })
}

/// The numbers of the first and the last day that a date, or the date of a date and time, can be.
fn days(date: &Iso8601DateTime) -> Option<(i64, i64)> {
    let year = i64::from(date.year()?);
    Some(match (date.month(), date.day()) {
        (Some(month), Some(day)) => {
            let day = day_number(year, month.into(), day.into());
            (day, day)
        }
        (Some(month), None) => (
            day_number(year, month.into(), 1),
            day_number(year, i64::from(month) + 1, 1) - 1,
        ),
        (None, _) => (day_number(year, 1, 1), day_number(year, 12, 31)),
    })
}

/// A date, in whole days.
fn date(text: &str) -> Option<Moment> {
    let (first, last) = days(&Iso8601DateTime {
        value: text.to_owned(),
    })?;
    Some(Moment {
        first: (first, 0.0),
        last: (last, 0.0),
        zone: None,
    })
}

/// A date and a time, or the whole of a day, a month or a year without one.
fn date_time(text: &str) -> Option<Moment> {
    let (from, to) = days(&Iso8601DateTime {
        value: text.to_owned(),
    })?;
    let Some((_, clock)) = text.split_once('T') else {
        return Some(between(from * 86_400, (to + 1) * 86_400, None));
    };
    let clock = time(clock)?;
    let on_the_day = |(second, part): Instant| (from * 86_400 + second, part);
    Some(Moment {
        first: on_the_day(clock.first),
        last: on_the_day(clock.last),
        zone: clock.zone,
    })
}

/// The number of a day in the Gregorian calendar, counted from a fixed one; `month` 13 is
/// January of the next year.
fn day_number(year: i64, month: i64, day: i64) -> i64 {
    // The year starts in March, so that a leap day is its last.
    let (year, month) = if month < 3 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    365 * year + leap_days + (153 * month + 2).div_euclid(5) + day
}

// ── durations ─────────────────────────────────────────────────────────────────

/// A duration: its years and months in months, and the rest of it in seconds, both signed.
struct Length {
    months: f64,
    seconds: f64,
}

const DAY: f64 = 86_400.0;

/// Whether a `DV_DURATION` can lie in a range.
pub(super) fn duration_in_range(value: &str, range: &WebTemplateRange) -> bool {
    within(range, |bound| {
        let (value, bound) = (length(value)?, length(bound.as_str()?)?);
        let seconds = value.seconds - bound.seconds;
        let months = value.months - bound.months;
        let (least, greatest) = days_of(months.abs());
        let (least, greatest) = if months < 0.0 {
            (-greatest, -least)
        } else {
            (least, greatest)
        };
        Some(Standing {
            least: (least * DAY + seconds).partial_cmp(&0.0)?,
            greatest: (greatest * DAY + seconds).partial_cmp(&0.0)?,
        })
    })
}

/// The least and the greatest number of days that `months` are.
///
/// NOTE: FerroEHR #8783, BASE `time_definitions.adoc`: a month averages 30.42 days and a year
/// 365.24, so `P12M` is less than `P1Y`; what lies within their rounding is not told apart.
fn days_of(months: f64) -> (f64, f64) {
    ((months * 30.42).floor(), (months * 365.245 / 12.0).ceil())
}

fn length(value: &str) -> Option<Length> {
    let mut length = Length {
        months: 0.0,
        seconds: 0.0,
    };
    for (field, count) in duration_fields(value)? {
        match field {
            "year" => length.months += 12.0 * count,
            "month" => length.months += count,
            "week" => length.seconds += 7.0 * DAY * count,
            "day" => length.seconds += DAY * count,
            "hour" => length.seconds += 3600.0 * count,
            "minute" => length.seconds += 60.0 * count,
            _ => length.seconds += count,
        }
    }
    if value.starts_with('-') {
        length.months = -length.months;
        length.seconds = -length.seconds;
    }
    Some(length)
}

/// The signed length of a duration in seconds, for an example to pick a value by: a month is
/// the twelfth of a year of 365.24 days.
pub(crate) fn mean_seconds(value: &str) -> Option<f64> {
    let length = length(value)?;
    Some(length.months * (365.24 / 12.0 * DAY) + length.seconds)
}

/// Parse an ISO-8601 duration into its named fields (the RM `DV_DURATION` value
/// syntax); `None` when the string is not a duration.
pub(super) fn duration_fields(value: &str) -> Option<Vec<(&'static str, f64)>> {
    let rest = value.strip_prefix('-').unwrap_or(value);
    let rest = rest.strip_prefix('P')?;
    let (date_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, t),
        None => (rest, ""),
    };
    let mut out = Vec::new();
    push_duration_part(date_part, false, &mut out)?;
    push_duration_part(time_part, true, &mut out)?;
    Some(out)
}

/// Appends one half of an ISO-8601 duration to `out`; `in_time` reads `M` as
/// minutes. [`None`] on an unparseable half.
fn push_duration_part(part: &str, in_time: bool, out: &mut Vec<(&'static str, f64)>) -> Option<()> {
    let mut num = String::new();
    for ch in part.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == ',' {
            num.push(if ch == ',' { '.' } else { ch });
            continue;
        }
        let n: f64 = num.parse().ok()?;
        num.clear();
        out.push((duration_field_name(ch, in_time)?, n));
    }
    if num.is_empty() { Some(()) } else { None }
}

/// The `DV_DURATION` field one ISO-8601 designator names, if it names one.
fn duration_field_name(designator: char, in_time: bool) -> Option<&'static str> {
    match (designator, in_time) {
        ('Y', false) => Some("year"),
        ('M', false) => Some("month"),
        ('W', false) => Some("week"),
        ('D', false) => Some("day"),
        ('H', true) => Some("hour"),
        ('M', true) => Some("minute"),
        ('S', true) => Some("second"),
        _ => None,
    }
}
