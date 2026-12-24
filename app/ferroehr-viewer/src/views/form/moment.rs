// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A date, a time or both as the ISO 8601 text a composition holds.

use openehr_base::v1_3::foundation_types::time::iso8601_date::Iso8601Date;
use openehr_base::v1_3::foundation_types::time::iso8601_date_time::Iso8601DateTime;
use openehr_base::v1_3::foundation_types::time::iso8601_time::Iso8601Time;
use openehr_base::validate::Validate;

use crate::views::form::refusal::Refusal;

/// Refuses with `refusal` a `value` that breaks an invariant of its class.
fn held(value: &impl Validate, refusal: Refusal) -> Result<(), Refusal> {
    if value.invariants().is_empty() {
        Ok(())
    } else {
        Err(refusal)
    }
}

/// Refuses a `text` that is no date (RM `DV_DATE.value`). A partial date,
/// such as a year and a month, is one.
///
/// # Errors
/// Returns [`Refusal::Date`].
pub(super) fn date(text: &str) -> Result<(), Refusal> {
    let date = Iso8601Date {
        value: text.to_owned(),
    };
    held(&date, Refusal::Date)
}

/// Refuses a `text` that is no time of a day (RM `DV_TIME.value`). A partial
/// time and one with a time zone are.
///
/// # Errors
/// Returns [`Refusal::Time`].
pub(super) fn time(text: &str) -> Result<(), Refusal> {
    let time = Iso8601Time {
        value: text.to_owned(),
    };
    held(&time, Refusal::Time)
}

/// Refuses a `text` that is no date with its time (RM `DV_DATE_TIME.value`).
/// A partial one and one with a time zone are.
///
/// # Errors
/// Returns [`Refusal::DateTime`].
pub(super) fn date_time(text: &str) -> Result<(), Refusal> {
    let date_time = Iso8601DateTime {
        value: text.to_owned(),
    };
    held(&date_time, Refusal::DateTime)
}

#[cfg(test)]
mod tests {
    use super::{date, date_time, time};
    use crate::views::form::refusal::Refusal;

    #[test]
    fn whole_and_partial_moments_are_taken() {
        for text in ["2020-02-29", "2020-02", "2020"] {
            assert_eq!(date(text), Ok(()), "{text}");
        }
        for text in [
            "10:11:12",
            "10:11",
            "10:11:12.5",
            "10:11:12+01:00",
            "10:11Z",
        ] {
            assert_eq!(time(text), Ok(()), "{text}");
        }
        for text in [
            "2020-02-03T10:11",
            "2020-02-03T10:11:12-05:30",
            "2020-02-03T10:11:12.5Z",
            "2020-02",
        ] {
            assert_eq!(date_time(text), Ok(()), "{text}");
        }
    }

    #[test]
    fn a_text_of_another_notation_and_a_moment_that_is_none_are_refused() {
        for text in [
            "03-02-2020",
            "2020-02-31",
            "2021-02-29",
            "2020-13",
            "today",
            "2020-02-03T10:11",
        ] {
            assert_eq!(date(text), Err(Refusal::Date), "{text}");
        }
        for text in ["25:00", "10.11", "10:61", "10:11 AM", "noon"] {
            assert_eq!(time(text), Err(Refusal::Time), "{text}");
        }
        for text in [
            "2020-02-03 10:11",
            "03-02-2020 10:11",
            "2020-02-31T10:00:00Z",
            "10:11",
        ] {
            assert_eq!(date_time(text), Err(Refusal::DateTime), "{text}");
        }
    }
}
