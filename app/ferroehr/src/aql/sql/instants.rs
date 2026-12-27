// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry an equality of an `ELEMENT`'s `value/value` with a date/time has in
//! the index of texts (`idx_node_hot_value_search`).
//!
//! A stored date/time equals the literal when both name the same instant, or the
//! same time of the day (`super::class`), so its text may be another than the
//! literal's. Every such text lies in a few ranges of texts:
//!
//! - a date or a date-time starts with a day near the literal's, in the extended
//!   format or in the basic one (`days`);
//! - a time starts with the hour and minute of the literal, its offset aside
//!   (`Clock::texts`).
//!
//! The digits of a range stand where a stored text has digits, so the ranges
//! hold under any collation. The rows they give are then held to the instant.
//! No openEHR spec governs access paths: our own design.

use std::collections::BTreeSet;

use jiff::civil::Date;
use sea_query::{Expr, ExprTrait as _};

use super::class::{TemporalKinds, moment, temporal_kinds};
use super::expr::cast;

/// The minutes a stored offset, or the session's own, moves a local time from
/// UTC at most: ISO 8601 offsets run from -12:00 to +14:00, taken wider here.
const FARTHEST_OFFSET: i64 = 16 * 60;

/// The minutes of a day.
const DAY: i64 = 24 * 60;

/// The most windows of days a list of dates enters by; a longer list joins the
/// closest of them first, so the days read between two dates stay few.
const MOST_WINDOWS: usize = 128;

/// The most ranges of texts the times of a list enter by.
const MOST_TIME_RANGES: usize = 512;

/// A calendar day as its year, month and day, which order as the day does.
type Day = (i16, i8, i8);

/// A time of the day a literal names, the offset it may carry aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Clock {
    hour: u8,
    minute: u8,
    second: u8,
    /// Whether the literal names a part of a second.
    fraction: bool,
}

/// The texts a stored time may be written as: some by themselves, and ranges
/// from a first text to the one after the last.
#[derive(Debug, Default)]
struct TimeTexts {
    exact: BTreeSet<String>,
    ranges: Vec<(String, String)>,
}

impl Clock {
    /// The time `text` names in the shape of an ISO 8601 time, a part it leaves
    /// out zero; `None` when it names no time of the day.
    pub(super) fn of(text: &str) -> Option<Self> {
        let time = text.trim_start_matches(['T', 't']);
        let time = time.split(['Z', 'z', '+', '-']).next()?;
        let (time, fraction) = time.split_once(['.', ',']).unwrap_or((time, ""));
        let digits: String = time.chars().filter(char::is_ascii_digit).collect();
        let field = |from: usize| match digits.get(from..from + 2) {
            Some(field) => field.parse::<u8>().ok(),
            None => Some(0),
        };
        let clock = Self {
            hour: field(0)?,
            minute: field(2)?,
            second: field(4)?,
            fraction: fraction.contains(|c: char| c != '0'),
        };
        (digits.len() >= 2 && clock.hour <= 24 && clock.minute < 60 && clock.second < 60)
            .then_some(clock)
    }

    /// Adds every text of this time to `texts`: the extended format by its
    /// minute, the basic one by its second, and a text that ends at the minute or
    /// at the hour by itself and with each offset (BASE `foundation_types`
    /// master06 §Time Types; an offset runs from -12 to +14 hours).
    fn texts(self, texts: &mut TimeTexts) {
        let Self {
            hour,
            minute,
            second,
            fraction,
        } = self;
        texts.ranges.push((
            format!("{hour:02}:{minute:02}"),
            format!("{hour:02}:{:02}", minute + 1),
        ));
        texts.ranges.push((
            format!("{hour:02}{minute:02}{second:02}"),
            format!("{hour:02}{minute:02}{:02}", second + 1),
        ));
        if second > 0 || fraction {
            return;
        }
        let to_minute = format!("{hour:02}{minute:02}");
        // `2026-05:00` is 20:26 five hours behind UTC and `2026-05-01` a day, so the
        // offsets of a time that looks like a year are named one by one.
        if (18..=21).contains(&hour) {
            for behind in 0..=12 {
                let zoned = format!("{to_minute}-{behind:02}");
                for minutes in [":", ""] {
                    texts
                        .ranges
                        .push((format!("{zoned}{minutes}00"), format!("{zoned}{minutes}60")));
                }
                texts.exact.insert(zoned);
            }
        } else {
            texts
                .ranges
                .push((format!("{to_minute}-00"), format!("{to_minute}-13")));
        }
        let to_hour = format!("{hour:02}");
        if minute == 0 {
            texts
                .ranges
                .push((format!("{to_hour}-00"), format!("{to_hour}-13")));
        }
        for ended in [Some(to_minute), (minute == 0).then_some(to_hour)]
            .into_iter()
            .flatten()
        {
            texts
                .ranges
                .push((format!("{ended}+00"), format!("{ended}+15")));
            texts.exact.insert(format!("{ended}Z"));
            texts.exact.insert(ended);
        }
    }
}

/// The texts of the times among `literals`.
fn time_texts(literals: &[&str]) -> TimeTexts {
    let mut texts = TimeTexts::default();
    for clock in literals.iter().filter_map(|text| clock(text)) {
        clock.texts(&mut texts);
    }
    texts.ranges.sort_unstable();
    texts.ranges.dedup();
    texts
}

/// The time `text` names, for a literal a `DV_TIME` compares with.
fn clock(text: &str) -> Option<Clock> {
    match temporal_kinds(text)? {
        TemporalKinds::Date => None,
        TemporalKinds::Time | TemporalKinds::Any => Clock::of(text),
    }
}

/// Whether an index of texts is an entry for an equality with one of `texts`:
/// the stored times they equal lie in more ranges than it is worth otherwise.
pub(super) fn enterable(texts: &[&str]) -> bool {
    time_texts(texts).ranges.len() <= MOST_TIME_RANGES
}

/// Whether the text `search` may be a date/time that equals one of `texts`;
/// `None` when none of them is one.
pub(super) fn at_the_instants(search: &Expr, texts: &[&str]) -> Option<Expr> {
    let dates: Vec<&str> = texts
        .iter()
        .copied()
        .filter(|text| days(text).is_some())
        .collect();
    let windows = ranges(dates.iter().filter_map(|text| days(text)).collect())
        .into_iter()
        .flat_map(|(from, to)| [(extended(from), extended(to)), (basic(from), basic(to))])
        .collect();
    let times = texts
        .iter()
        .copied()
        .filter(|text| clock(text).is_some())
        .collect();
    let of_the_times = time_texts(texts);
    [
        held(search, TemporalKinds::Date, dates, windows, BTreeSet::new()),
        held(
            search,
            TemporalKinds::Time,
            times,
            of_the_times.ranges,
            of_the_times.exact,
        ),
    ]
    .into_iter()
    .flatten()
    .reduce(sea_query::ExprTrait::or)
}

/// Whether `search` is one of `exact` or lies in one of `ranges`, and names the
/// moment of `kinds` that one of `literals` does; `None` without a range.
fn held(
    search: &Expr,
    kinds: TemporalKinds,
    literals: Vec<&str>,
    ranges: Vec<(String, String)>,
    exact: BTreeSet<String>,
) -> Option<Expr> {
    let mut within = ranges
        .into_iter()
        .map(|(from, to)| {
            search
                .clone()
                .gte(Expr::val(from))
                .and(search.clone().lt(Expr::val(to)))
        })
        .reduce(sea_query::ExprTrait::or)?;
    if !exact.is_empty() {
        within = within.or(search.clone().is_in(exact.into_iter().map(Expr::val)));
    }
    let named = literals
        .into_iter()
        .map(|text| moment(kinds, cast(Expr::val(text), "text")));
    Some(within.and(moment(kinds, search.clone()).is_in(named)))
}

/// The first day whose texts may name the instant of the date or date-time
/// `text`, and the day after the last one; `None` for a text that names no day.
fn days(text: &str) -> Option<(Day, Day)> {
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
    use super::{MOST_WINDOWS, basic, clock, days, enterable, extended, ranges, time_texts};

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

    /// A text that names no day has no range of days, and a number that reads as
    /// no time of the day is no time.
    #[test]
    fn a_text_that_names_no_instant_has_no_range() {
        for text in ["alpha", "123456", "12345678", "2026-13-01", "10:30", "42"] {
            assert_eq!(days(text), None, "{text}");
        }
        for text in ["10:30", "T10", "12", "1030", "104500", "2026", "202606"] {
            assert!(clock(text).is_some(), "{text} names a time");
        }
        for text in ["42", "1299", "2026-06-01", "alpha", "120", "10:30:60"] {
            assert_eq!(clock(text), None, "{text}");
        }
    }

    /// Every way a time of the day may be written lies among the texts of each
    /// other way, with any offset, and a day never does.
    #[test]
    fn the_texts_of_a_time_hold_every_way_it_is_written() {
        let holds = |literal: &str, stored: &str| {
            let texts = time_texts(&[literal]);
            texts.exact.contains(stored)
                || texts
                    .ranges
                    .iter()
                    .any(|(from, to)| from.as_str() <= stored && stored < to.as_str())
        };
        let offsets = [
            "", "Z", "+00:00", "+02", "+0530", "+14:00", "+14:59", "-00:00", "-05", "-0330",
            "-12:00", "-12:59",
        ];
        for ways in [
            &[
                "10:45",
                "1045",
                "10:45:00",
                "104500",
                "10:45:00.0",
                "104500,000",
            ][..],
            &["12", "12:00", "1200", "12:00:00", "120000"],
            &["20", "20:00", "2000", "20:00:00", "200000"],
            &["20:26", "2026", "20:26:00", "202600"],
            &["10:45:30", "104530", "10:45:30.000"],
            &["00", "0000", "00:00"],
        ] {
            for literal in ways {
                for way in ways {
                    for offset in offsets {
                        let stored = format!("{way}{offset}");
                        assert!(holds(literal, &stored), "{stored} for {literal}");
                    }
                }
                for day in [
                    "2026-01-01",
                    "2026-05-10",
                    "2026-12-31",
                    "20260501",
                    "2000-06-01",
                ] {
                    assert!(!holds(literal, day), "{day} for {literal}");
                }
            }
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

    /// A list of a few years, codes or times enters by its texts; one of every
    /// minute of the day does not.
    #[test]
    fn a_list_of_times_enters_while_its_ranges_are_few() {
        let years: Vec<String> = (2015..=2030).map(|y| y.to_string()).collect();
        let every: Vec<String> = (0..24)
            .flat_map(|h| (0..60).map(move |m| format!("{h:02}{m:02}")))
            .collect();
        let of =
            |texts: &[String]| enterable(&texts.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(of(&years));
        assert!(!of(&every));
    }
}
