// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a time a caller sends compares with a time the server stored.
//!
//! The server writes a commit time, the creation time of an EHR and the time
//! of an access as `timestamptz`, in whole microseconds. A caller's time may
//! be finer, and a cast of its text rounds it to the nearest microsecond, so a
//! record made after the time asked for would read as made at it. Here the
//! caller's time is exact: the version for a time (RM common
//! `versioned_object`, `version_at_time`) is never one committed after it.
//!
//! No specification governs the precision a time is stored at: our own
//! design.

use jiff::{RoundMode, SignedDuration, Timestamp, TimestampRound, Unit};
use openehr_query::lexer::CompOp;

/// The digits of a second's fraction the store keeps.
const DIGITS: usize = 6;

/// A time before every stored one.
const BEFORE_ALL: &str = "0001-01-01T00:00:00Z";

/// The last time the store can hold that is not after `at`: what an upper
/// bound, or the time a record is read at, compares as; `at` itself at the
/// start of the range, which no stored time reaches.
#[must_use]
pub fn at_or_before(at: Timestamp) -> Timestamp {
    at.round(
        TimestampRound::new()
            .smallest(Unit::Microsecond)
            .mode(RoundMode::Floor),
    )
    .unwrap_or(at)
}

/// The first time the store can hold that is not before `at`: what a lower
/// bound compares as; `at` itself at the end of the range, which no stored
/// time reaches.
#[must_use]
pub fn at_or_after(at: Timestamp) -> Timestamp {
    let before = at_or_before(at);
    if before == at {
        return at;
    }
    before
        .checked_add(SignedDuration::from_micros(1))
        .unwrap_or(at)
}

/// The comparison of a stored time with a whole microsecond that holds
/// exactly when `stored op text` does, for an ISO 8601 `text` finer than a
/// microsecond; `None` for any other text, which compares as it is.
///
/// Between two microseconds lies no stored time: none equals `text`, and
/// those before it end with its whole microsecond.
#[must_use]
pub fn comparison(op: CompOp, text: &str) -> Option<(CompOp, String)> {
    let microsecond = whole_text(text)?;
    Some(match op {
        CompOp::Eq => (CompOp::Lt, BEFORE_ALL.to_owned()),
        CompOp::Ne => (CompOp::Ge, BEFORE_ALL.to_owned()),
        CompOp::Lt | CompOp::Le => (CompOp::Le, microsecond),
        CompOp::Gt | CompOp::Ge => (CompOp::Gt, microsecond),
    })
}

/// The ISO 8601 `text` cut to its whole microsecond; `None` when it is not
/// finer than one.
fn whole_text(text: &str) -> Option<String> {
    let start = text.rfind(['.', ','])?.checked_add(1)?;
    let (before, fraction) = text.split_at_checked(start)?;
    let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
    let finer = fraction.get(DIGITS..digits)?;
    if finer.bytes().all(|digit| digit == b'0') {
        return None;
    }
    let (kept, offset) = (fraction.get(..DIGITS)?, fraction.get(digits..)?);
    Some(format!("{before}{kept}{offset}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bound_finer_than_a_microsecond_never_passes_the_time_it_names() {
        for (sent, before, after) in [
            (
                "2026-12-24T10:00:00.1234561Z",
                "2026-12-24T10:00:00.123456Z",
                "2026-12-24T10:00:00.123457Z",
            ),
            (
                "2026-12-24T10:00:00.123456999Z",
                "2026-12-24T10:00:00.123456Z",
                "2026-12-24T10:00:00.123457Z",
            ),
            (
                "2026-12-24T10:00:00.123456Z",
                "2026-12-24T10:00:00.123456Z",
                "2026-12-24T10:00:00.123456Z",
            ),
            (
                "1969-12-31T23:59:59.9999995Z",
                "1969-12-31T23:59:59.999999Z",
                "1970-01-01T00:00:00Z",
            ),
        ] {
            let at: Timestamp = sent.parse().expect("an instant");
            assert_eq!(at_or_before(at).to_string(), before, "{sent}");
            assert_eq!(at_or_after(at).to_string(), after, "{sent}");
        }
    }

    #[test]
    fn a_text_finer_than_a_microsecond_compares_by_its_whole_one() {
        let sent = "2026-12-24T10:00:00.1234567+01:00";
        let cut = "2026-12-24T10:00:00.123456+01:00".to_owned();
        for (op, expected) in [
            (CompOp::Lt, (CompOp::Le, cut.clone())),
            (CompOp::Le, (CompOp::Le, cut.clone())),
            (CompOp::Gt, (CompOp::Gt, cut.clone())),
            (CompOp::Ge, (CompOp::Gt, cut)),
            (CompOp::Eq, (CompOp::Lt, BEFORE_ALL.to_owned())),
            (CompOp::Ne, (CompOp::Ge, BEFORE_ALL.to_owned())),
        ] {
            assert_eq!(comparison(op, sent), Some(expected), "{op:?}");
        }
    }

    #[test]
    fn a_text_no_finer_than_a_microsecond_compares_as_it_is() {
        for sent in [
            "2026-12-24",
            "2026-12-24T10:00",
            "2026-12-24T10:00:00Z",
            "2026-12-24T10:00:00.117+02:00",
            "20261224T100000,123456Z",
            "2026-12-24T10:00:00.123456000Z",
        ] {
            assert_eq!(comparison(CompOp::Le, sent), None, "{sent}");
        }
        assert_eq!(
            comparison(CompOp::Le, "20261224T100000,1234567Z"),
            Some((CompOp::Le, "20261224T100000,123456Z".to_owned()))
        );
    }
}
