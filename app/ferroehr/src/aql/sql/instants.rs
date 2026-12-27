// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry an equality of an `ELEMENT`'s `value/value` with a date or a
//! date-time has in the index of texts (`idx_node_hot_value_search`).
//!
//! A stored date/time equals the literal when it names the same instant
//! (QUERY master03 §Dates and Times), whatever its offset, format or
//! precision, so its text may be another than the literal's. Every such text
//! starts with a day near the literal's, in the extended format or in the basic
//! one, and digits keep their order under any collation, so one range of texts
//! per format holds them all. The rows of the range are then held to the
//! instant. No openEHR spec governs access paths: our own design.

use jiff::civil::Date;
use sea_query::{Expr, ExprTrait as _};

use super::class::{TemporalKinds, temporal_kinds};
use super::expr::{call, cast};

/// The minutes a stored offset, or the session's own, moves a local time from
/// UTC at most: ISO 8601 offsets run from -12:00 to +14:00, taken wider here.
const FARTHEST_OFFSET: i64 = 16 * 60;

/// The minutes of a day.
const DAY: i64 = 24 * 60;

/// The most ranges a list of dates enters by in each format; a longer list
/// enters by the one range that holds them all.
const MOST_RANGES: usize = 8;

/// A calendar day as its year, month and day, which order as the day does.
type Day = (i16, i8, i8);

/// Whether `text` is an ISO 8601 time that names an hour of the day.
pub(super) fn is_time(text: &str) -> bool {
    temporal_kinds(text) == Some(TemporalKinds::Time)
        && text
            .trim_start_matches(['T', 't'])
            .get(..2)
            .and_then(|hour| hour.parse::<u8>().ok())
            .is_some_and(|hour| hour <= 24)
}

/// Whether the text `search` is a date or a date-time of the same instant as one
/// of `texts`; `None` when none of them is one.
pub(super) fn at_the_instants(search: &Expr, texts: &[&str]) -> Option<Expr> {
    let dates: Vec<&str> = texts
        .iter()
        .copied()
        .filter(|text| days(text).is_some())
        .collect();
    let within = ranges(dates.iter().filter_map(|text| days(text)).collect())
        .into_iter()
        .flat_map(|(from, to)| [(extended(from), extended(to)), (basic(from), basic(to))])
        .map(|(from, to)| {
            search
                .clone()
                .gte(Expr::val(from))
                .and(search.clone().lt(Expr::val(to)))
        })
        .reduce(sea_query::ExprTrait::or)?;
    let instant = |text: Expr| call("openehr_timestamp", vec![text]);
    let named = dates
        .into_iter()
        .map(|text| instant(cast(Expr::val(text), "text")));
    Some(within.and(instant(search.clone()).is_in(named)))
}

/// The first day whose texts may name the instant of the date or date-time
/// `text`, and the day after the last one; `None` for a text that names no day.
fn days(text: &str) -> Option<(Day, Day)> {
    if temporal_kinds(text) != Some(TemporalKinds::Date) {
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

/// `windows` in order, those that touch made one; one range from the first
/// day to the last when they stay more than [`MOST_RANGES`].
fn ranges(mut windows: Vec<(Day, Day)>) -> Vec<(Day, Day)> {
    windows.sort_unstable();
    let mut merged: Vec<(Day, Day)> = Vec::new();
    for (from, to) in windows {
        match merged.last_mut() {
            Some((_, end)) if from <= *end => *end = to.max(*end),
            _ => merged.push((from, to)),
        }
    }
    match (merged.first(), merged.last()) {
        (Some((from, _)), Some((_, to))) if merged.len() > MOST_RANGES => vec![(*from, *to)],
        _ => merged,
    }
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
    use super::{basic, days, extended, is_time, ranges};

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

    /// A text that names no day has no range, and a number that reads as a time
    /// of no day is no time.
    #[test]
    fn a_text_that_names_no_instant_has_no_range() {
        for text in ["alpha", "123456", "12345678", "2026-13-01", "10:30", "42"] {
            assert_eq!(days(text), None, "{text}");
        }
        assert!(is_time("10:30") && is_time("T10") && is_time("12"));
        assert!(!is_time("42") && !is_time("2026") && !is_time("alpha"));
    }

    /// Days that touch are one range, and a long list is one from its first day
    /// to its last.
    #[test]
    fn a_list_of_dates_has_few_ranges() {
        let of = |texts: &[String]| ranges(texts.iter().filter_map(|t| days(t)).collect());
        let near: Vec<String> = (1..=20).map(|d| format!("2026-06-{d:02}")).collect();
        assert_eq!(of(&near).len(), 1);
        let years: Vec<String> = (0..8).map(|y| format!("202{y}-06-01")).collect();
        assert_eq!(of(&years).len(), 8);
        let more: Vec<String> = (10..40).map(|y| format!("20{y}-06-01")).collect();
        assert_eq!(of(&more).len(), 1);
    }
}
