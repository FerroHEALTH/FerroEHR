// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry an equality of an `ELEMENT`'s `value/value` with a date/time has in
//! the index of texts (`idx_node_hot_value_search`).
//!
//! A stored date/time equals the literal when both name the same instant
//! (`super::class`), so its text may be another than the literal's. The text of a
//! date or a date-time starts with a day near the literal's, in the extended
//! format or in the basic one, so all of them lie in a few ranges (`days`). The
//! digits of a range stand where a stored text has digits, so the ranges hold
//! under any collation. The rows they give are then held to the instant.
//!
//! A time has no such range. A stored time may carry any offset, so it may start
//! with any hour, and `2026-05:00`, a time of 20:26, lies among the days of a
//! year. So the entry of a text that may be a time, `2026` and `12` included, is
//! the index of the times alone (`idx_node_hot_value_time`, `at_the_times`),
//! beside that of the texts. It gives every time of the node the path names, so
//! only a statement nothing else narrows enters by it
//! (`super::anchorable::Builder::times_enter`). No openEHR spec governs access
//! paths: our own design.

use std::collections::BTreeSet;

use jiff::civil::Date;
use sea_query::{Expr, ExprTrait as _};

use crate::db::iden::Node;

use super::class::{TemporalKinds, moment};
use super::expr::col;
use super::listed::{SetElement, in_hidden_set};
use super::partner::temporal_kinds;

/// The minutes a stored offset, or the session's own, moves a local time from
/// UTC at most: ISO 8601 offsets run from -12:00 to +14:00, taken wider here.
const FARTHEST_OFFSET: i64 = 16 * 60;

/// The minutes of a day.
const DAY: i64 = 24 * 60;

/// The most windows of days a list of dates enters by; a longer list joins the
/// closest of them first, so the days read between two dates stay few.
const MOST_WINDOWS: usize = 128;

/// A calendar day as its year, month and day, which order as the day does.
type Day = (i16, i8, i8);

/// Whether `text` may be a time of the day.
pub(super) fn may_be_a_time(text: &str) -> bool {
    matches!(
        temporal_kinds(text),
        Some(TemporalKinds::Time | TemporalKinds::Any)
    )
}

/// Whether the `ELEMENT` row `node`, whose text is `search`, holds a time that
/// equals one of `texts`; `None` when none of them may be a time.
///
/// The type is read as the predicate of `idx_node_hot_value_time` states it, its
/// name a literal, which a partial index asks for (PostgreSQL 18, "Partial
/// Indexes").
pub(super) fn at_the_times(node: &str, search: &Expr, texts: &[&str]) -> Option<Expr> {
    let times: Vec<&str> = texts
        .iter()
        .copied()
        .filter(|text| may_be_a_time(text))
        .collect();
    if times.is_empty() {
        return None;
    }
    let is_time = Expr::cust_with_exprs(
        "COALESCE($1, $2 -> 'value' ->> '_type') = 'DV_TIME'",
        [col(node, Node::ValueType), col(node, Node::Data)],
    );
    Some(is_time.and(in_hidden_set(
        moment(TemporalKinds::Time, search.clone()),
        times.into_iter(),
        SetElement::Moment(TemporalKinds::Time),
    )))
}

/// Whether the text `search` may be a date or a date-time that equals one of
/// `texts`; `None` when none of them is one.
pub(super) fn at_the_instants(search: &Expr, texts: &[&str]) -> Option<Expr> {
    let (dates, windows): (Vec<&str>, Vec<(Day, Day)>) = texts
        .iter()
        .filter_map(|text| Some((*text, days(text)?)))
        .unzip();
    let within = ranges(windows)
        .into_iter()
        .flat_map(|(from, to)| [(extended(from), extended(to)), (basic(from), basic(to))])
        .map(|(from, to)| {
            search
                .clone()
                .gte(Expr::val(from))
                .and(search.clone().lt(Expr::val(to)))
        })
        .reduce(sea_query::ExprTrait::or)?;
    Some(within.and(in_hidden_set(
        moment(TemporalKinds::Date, search.clone()),
        dates.into_iter(),
        SetElement::Moment(TemporalKinds::Date),
    )))
}

/// The first day whose texts may name the instant of the date or date-time
/// `text`, and the day after the last one; `None` for a text that names no day.
fn days(text: &str) -> Option<(Day, Day)> {
    let (day, time) = calendar_day(text)?;
    let zone = time.find(['Z', 'z', '+', '-']);
    let (clock, zone) = zone.map_or((time, None), |at| {
        let (clock, zone) = time.split_at(at);
        (clock, Some(zone))
    });
    let at = minutes(clock);
    let (utc, reach) = match zone {
        Some(zone) if zone.starts_with('-') => (at + minutes(zone), FARTHEST_OFFSET),
        Some(zone) => (at - minutes(zone), FARTHEST_OFFSET),
        // Without an offset the literal is a local time of the session.
        None => (at, 2 * FARTHEST_OFFSET),
    };
    Some((
        moved(day, (utc - reach).div_euclid(DAY)),
        moved(day, (utc + reach).div_euclid(DAY) + 1),
    ))
}

/// Whether `text` is a time of the day, or a date or a date-time of the
/// calendar, reduced precision included: `2026-02-30` and `2026-06-01T25:00`
/// have the shape of one and name none. That a comparison with one is refused is our
/// own design; the text does not say what it answers.
pub(super) fn names_moment(text: &str) -> bool {
    let time =
        |text: &str| temporal_kinds(text) == Some(TemporalKinds::Time) && !past_midnight(text);
    time(text)
        || calendar_day(text)
            .is_some_and(|(_, clock)| clock.is_empty() || time(&format!("T{clock}")))
}

/// Whether the time `text` is later than `24:00`, the end of its day, which has the
/// shape of a time and is none (BASE `foundation_types.time`, `valid_hour`).
fn past_midnight(text: &str) -> bool {
    let clock = text.split(['Z', 'z', '+', '-']).next().unwrap_or(text);
    let digits: String = clock.chars().filter(char::is_ascii_digit).collect();
    digits
        .strip_prefix("24")
        .is_some_and(|rest| rest.contains(|digit| digit != '0'))
}

/// The day of the date or date-time `text`, the first one of a month or a year,
/// and the text of its time; `None` for a text that names no day.
fn calendar_day(text: &str) -> Option<(Date, &str)> {
    if temporal_kinds(text)? == TemporalKinds::Time {
        return None;
    }
    let (date, time) = match text.split_once(['T', 't', ' ']) {
        Some((date, time)) => (date, time),
        None => (text, ""),
    };
    let digits: String = date.chars().filter(char::is_ascii_digit).collect();
    let field = |from: usize| match digits.get(from..from + 2) {
        Some(field) => field.parse::<i8>().ok(),
        None => Some(1),
    };
    let day = Date::new(digits.get(..4)?.parse().ok()?, field(4)?, field(6)?).ok()?;
    Some((day, time))
}

/// The minutes `hh`, `hhmm…` or `hh:mm…` names, zero for a part it leaves out.
fn minutes(clock: &str) -> i64 {
    let digits: String = clock.chars().filter(char::is_ascii_digit).collect();
    let field = |from: usize| {
        digits
            .get(from..from + 2)
            .and_then(|field| field.parse::<i64>().ok())
            .unwrap_or_default()
    };
    field(0) * 60 + field(2)
}

/// The day `by` days from `day`, held to the years a date is written with.
fn moved(day: Date, by: i64) -> Day {
    let to = day.checked_add(jiff::Span::new().days(by)).ok();
    match to {
        Some(to) if to.year() >= 0 => (to.year(), to.month(), to.day()),
        _ if by < 0 => (0, 0, 0),
        // Sorts after every day of the last year.
        _ => (9999, 12, 32),
    }
}

/// `windows` in order, those that touch made one; while more than
/// [`MOST_WINDOWS`] stay, the two closest are joined.
fn ranges(mut windows: Vec<(Day, Day)>) -> Vec<(Day, Day)> {
    windows.sort_unstable();
    let mut merged: Vec<(Day, Day)> = Vec::new();
    for (from, to) in windows {
        match merged.last_mut() {
            Some((_, end)) if from <= *end => *end = to.max(*end),
            _ => merged.push((from, to)),
        }
    }
    let surplus = merged.len().saturating_sub(MOST_WINDOWS);
    if surplus == 0 {
        return merged;
    }
    let mut gaps: Vec<(i32, Day)> = merged
        .iter()
        .zip(merged.iter().skip(1))
        .map(|((_, end), (next, _))| (place(*next) - place(*end), *next))
        .collect();
    gaps.sort_unstable();
    let joined: BTreeSet<Day> = gaps.into_iter().take(surplus).map(|(_, day)| day).collect();
    let mut few: Vec<(Day, Day)> = Vec::with_capacity(MOST_WINDOWS);
    for (from, to) in merged {
        match few.last_mut() {
            Some((_, end)) if joined.contains(&from) => *end = to,
            _ => few.push((from, to)),
        }
    }
    few
}

/// The place of a day in a calendar whose months all have 32 days, which tells
/// how far two days are apart closely enough.
fn place((year, month, day): Day) -> i32 {
    (i32::from(year) * 12 + i32::from(month)) * 32 + i32::from(day)
}

/// `day` in the extended format.
fn extended((year, month, day): Day) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// `day` in the basic format.
fn basic((year, month, day): Day) -> String {
    format!("{year:04}{month:02}{day:02}")
}

#[cfg(test)]
mod tests {
    use sea_query::Expr;

    use super::{MOST_WINDOWS, at_the_times, basic, days, extended, names_moment, ranges};

    /// A date/time literal is one the calendar and the clock have (QUERY master03
    /// §Dates and Times).
    #[test]
    fn a_moment_is_one_the_calendar_and_the_clock_have() {
        for text in [
            "2026",
            "2026-06",
            "2028-02-29",
            "20260601",
            "2026-06-01T10",
            "2026-06-01T10:30:00.5+02:00",
            "20260601T103000Z",
            "2026-06-01 10:30",
            "10:30",
            "T1030",
            "2026-06-01T24:00:00.0Z",
            "24:00",
        ] {
            assert!(names_moment(text), "{text}");
        }
        for text in [
            "2026-02-30",
            "2026-13",
            "2026-02-29",
            "2026-06-01T25:00",
            "2026-06-01T10:60",
            "2026-06-01T10:59:60",
            "2026-06-01T24:30",
            "2026-06-01T2400:01",
            "2026-06-01T24:00:00.5+02:00",
            "24:30",
            "104500",
            "alpha",
            "",
        ] {
            assert!(!names_moment(text), "{text}");
        }
    }

    /// Every text of the instant of a literal lies in its range: another
    /// offset, the basic format, a reduced precision and a date alone.
    #[test]
    fn the_range_holds_every_text_of_the_instant() {
        for (literal, stored) in [
            ("2026-06-01T10:00:00Z", "2026-06-01T12:00:00+02:00"),
            ("2026-06-01T10:00:00Z", "20260601T120000+0200"),
            ("2026-06-01T10:00:00Z", "2026-06-02T00:00:00+14:00"),
            ("2026-06-01T10:00:00Z", "2026-05-31T22:00:00-12:00"),
            ("2026-06-01T10:00:00Z", "2026-06-01T10Z"),
            ("20260601T100000Z", "2026-06-01T10:00:00.000Z"),
            ("2026-01-01T00:00:00Z", "2025-12-31T23:00:00-01:00"),
            ("2026-01-01T00:00:00Z", "2026-01-01"),
            ("2026-01-01", "2026"),
            ("2026-01-01", "2026-01"),
            ("2026-01-01", "202601"),
            ("2026-06-01", "2026-06"),
            ("2026-06-01", "202606"),
            ("2026", "2026-01-01"),
            ("2026", "20260101"),
            ("0001-01-01", "0001-01-01T00:00:00"),
            ("9999-12-31", "9999-12-31T00:00:00"),
        ] {
            let (from, to) = days(literal).expect("the literal names a day");
            let held = |format: fn(super::Day) -> String| {
                format(from).as_str() <= stored && stored < format(to).as_str()
            };
            assert!(
                held(extended) || held(basic),
                "{stored} for {literal}: {from:?} to {to:?}"
            );
        }
    }

    /// A text that names no day has no range of days, and one that may be a time
    /// enters by the times, a year and an hour alone included.
    #[test]
    fn a_text_that_names_no_day_has_no_range() {
        for text in ["alpha", "123456", "12345678", "2026-13-01", "10:30", "42"] {
            assert_eq!(days(text), None, "{text}");
        }
        let timed = |text| at_the_times("n", &Expr::val("x"), &["alpha", text]).is_some();
        for text in [
            "10:30",
            "T10",
            "12",
            "1030",
            "104500",
            "2026",
            "202606",
            "10+02:00",
            "10:45:00.5Z",
        ] {
            assert!(timed(text), "{text} may be a time");
        }
        for text in [
            "42",
            "1299",
            "2026-06-01",
            "2026-05",
            "alpha",
            "120",
            "10:30:60",
            "20260601",
        ] {
            assert!(!timed(text), "{text} is no time");
        }
    }

    /// Days that touch are one window, days far apart stay apart, and a list too
    /// long for that joins its closest days and none across a wide gap.
    #[test]
    fn a_list_of_dates_reads_no_years_between_them() {
        let of = |texts: &[String]| ranges(texts.iter().filter_map(|t| days(t)).collect());
        let near: Vec<String> = (1..=20).map(|d| format!("2026-06-{d:02}")).collect();
        assert_eq!(of(&near).len(), 1);
        let births: Vec<String> = (1930..=2010).map(|y| format!("{y}-06-01")).collect();
        assert_eq!(of(&births).len(), births.len());
        let mut long: Vec<String> = (1..=12)
            .flat_map(|m| (2010..2022).map(move |y| format!("{y}-{m:02}-15")))
            .collect();
        long.push("1930-06-01".to_owned());
        let windows = of(&long);
        assert_eq!(windows.len(), MOST_WINDOWS);
        assert!(
            windows
                .iter()
                .all(|((from, _, _), (to, _, _))| to - from <= 2),
            "no window spans the gap: {windows:?}"
        );
    }
}
