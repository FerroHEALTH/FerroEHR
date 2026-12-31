// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory result for one analyte.

use std::fmt;

use serde::Serialize;

use crate::cdr::lifecycle::Draft;
use crate::cdr::record::Entry;
use crate::views::record::about::About;
use crate::views::record::event::Summarised;

/// The precision `cell` states; -1 says nothing, as one that is no number.
// NOTE: RM 1.2.0 DV_QUANTITY.precision: -1 is "any number of decimal places".
pub(super) fn decimals(cell: &str) -> Option<i32> {
    cell.parse().ok().filter(|decimals| *decimals >= 0)
}

/// `DV_PROPORTION.type` of a proportion over one (RM 1.2.0 `PROPORTION_KIND`).
const UNITARY: &str = "1";
/// `DV_PROPORTION.type` of a percentage.
const PERCENT: &str = "2";

/// The accuracy of a value (`DV_AMOUNT.accuracy`, RM 1.2.0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Accuracy {
    /// Half the range the true value lies in.
    pub half: String,
    /// Whether that is a percentage of the value, and not in its units.
    pub percent: bool,
}

/// A laboratory result for one analyte (`RESULTS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analyte {
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The test the analyte belongs to.
    pub test: Option<String>,
    /// The analyte's name.
    pub name: Option<String>,
    /// Its magnitude, or a proportion's numerator.
    pub value: Option<String>,
    /// The units of the magnitude.
    pub units: Option<String>,
    /// The normal status the value carries.
    pub status: Option<String>,
    /// The lower end of the normal range the value carries.
    pub low: Option<String>,
    /// The upper end of that normal range.
    pub high: Option<String>,
    /// The laboratory's reference range text.
    pub guidance: Option<String>,
    /// The time of the result's event.
    pub time: Option<String>,
    /// The receiving laboratory.
    pub laboratory: Option<String>,
    /// How the value lies to its magnitude, `<` for below it
    /// (`DV_QUANTIFIED.magnitude_status`, RM 1.2.0); `None` is the point.
    pub bound: Option<String>,
    /// The denominator of a proportion, whose numerator is the value.
    pub over: Option<String>,
    /// A result that is no number: its text, its ordinal's value and symbol,
    /// or why it is absent.
    pub text: Option<String>,
    /// The decimals the value was stated with (`DV_QUANTITY.precision`).
    pub precision: Option<i32>,
    /// The same of the lower end of the normal range.
    pub low_precision: Option<i32>,
    /// The same of its upper end.
    pub high_precision: Option<i32>,
    /// Whether the normal range leaves its lower end out (`INTERVAL.lower_included`).
    pub low_excluded: bool,
    /// Whether it leaves its upper end out.
    pub high_excluded: bool,
    /// How accurate the value is, `None` when that was not recorded.
    pub accuracy: Option<Accuracy>,
    /// Whether the text says why there is no result.
    pub absent: bool,
    /// What the result's event says of it, `None` for an actual value.
    pub summarised: Option<Summarised>,
}

impl fmt::Debug for Analyte {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Analyte").finish_non_exhaustive()
    }
}

impl From<Entry> for Analyte {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        let row = Self {
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            draft: entry.draft,
            test: cells.next().flatten(),
            name: cells.next().flatten(),
            value: cells.next().flatten(),
            units: cells.next().flatten(),
            status: cells.next().flatten(),
            low: cells.next().flatten(),
            high: cells.next().flatten(),
            guidance: cells.next().flatten(),
            time: cells.next().flatten(),
            laboratory: cells.next().flatten(),
            bound: cells.next().flatten(),
            over: None,
            text: None,
            precision: None,
            low_precision: None,
            high_precision: None,
            low_excluded: false,
            high_excluded: false,
            accuracy: None,
            absent: false,
            summarised: None,
        };
        let mut rest = || cells.next().flatten();
        let (text, symbol) = (rest(), rest());
        let (numerator, denominator, kind) = (rest(), rest(), rest());
        let flavour = rest();
        let mut stated = || rest().as_deref().and_then(decimals);
        let (precision, low_precision, high_precision) = (stated(), stated(), stated());
        let mut excluded = || rest().as_deref() == Some("false");
        let (low_excluded, high_excluded) = (excluded(), excluded());
        // NOTE: RM 1.2.0 DV_AMOUNT.accuracy: -1 is `unknown_accuracy_value`, no accuracy recorded.
        let (half, percent) = (rest(), rest());
        let accuracy = half
            .filter(|half| !half.starts_with('-'))
            .map(|half| Accuracy {
                half,
                percent: percent.as_deref() == Some("true"),
            });
        let reason = rest();
        let summarised = Summarised::of(rest(), rest(), rest());
        let absence = flavour.map(|flavour| match reason {
            Some(reason) => format!("{flavour}, {reason}"),
            None => flavour,
        });
        let text = match (text, symbol) {
            (Some(value), Some(symbol)) => Some(format!("{value} {symbol}")),
            (text, symbol) => text.or(symbol),
        };
        let (units, over) = match kind.as_deref() {
            Some(PERCENT) => (Some(String::from("%")), None),
            Some(UNITARY) => (None, None),
            _ => (None, denominator),
        };
        Self {
            value: row.value.or(numerator),
            units: row.units.or(units),
            over,
            summarised,
            absent: text.is_none() && absence.is_some(),
            text: text.or(absence),
            precision,
            low_precision,
            high_precision,
            low_excluded,
            high_excluded,
            accuracy,
            ..row
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdr::record::Vital;
    use crate::views::record::reading::Reading;

    /// A result row: the given name, magnitude and units, and the cells after the laboratory.
    fn result(magnitude: Option<&str>, units: Option<&str>, rest: [Option<&str>; 7]) -> Analyte {
        let mut cells = vec![None, None, magnitude, units];
        cells.extend([None; 6]);
        cells.extend(rest);
        Analyte::from(Entry {
            composition: None,
            draft: None,
            subject: None,
            composer: None,
            cells: cells
                .into_iter()
                .map(|cell| cell.map(str::to_owned))
                .collect(),
            headings: None,
        })
    }

    #[test]
    fn a_bounded_result_keeps_its_bound() {
        let row = result(
            Some("5"),
            Some("mg/L"),
            [Some("<"), None, None, None, None, None, None],
        );
        assert_eq!(Some("5"), row.value.as_deref());
        assert_eq!(Some("<"), row.bound.as_deref());
        assert_eq!(Some("mg/L"), row.units.as_deref());
    }

    #[test]
    fn a_result_that_is_no_quantity_is_its_text() {
        let text = |rest| result(None, None, rest).text;
        assert_eq!(
            Some("Positive"),
            text([None, Some("Positive"), None, None, None, None, None]).as_deref()
        );
        assert_eq!(
            Some("2 Moderate"),
            text([None, Some("2"), Some("Moderate"), None, None, None, None]).as_deref()
        );
        assert_eq!(
            Some("not done"),
            text([None, None, None, None, None, None, Some("not done")]).as_deref()
        );
    }

    #[test]
    fn a_proportion_is_a_percentage_or_a_fraction() {
        let of = |kind| {
            let row = result(
                None,
                None,
                [None, None, None, Some("45"), Some("100"), Some(kind), None],
            );
            (row.value, row.units, row.over)
        };
        let text = |text: &str| Some(text.to_owned());
        assert_eq!((text("45"), text("%"), None), of(PERCENT));
        assert_eq!((text("45"), None, None), of(UNITARY));
        assert_eq!((text("45"), None, text("100")), of("0"));
    }

    #[test]
    fn the_limits_of_a_range_the_accuracy_and_the_reason_of_an_absence_are_kept() {
        let row = |cells: &[&str]| {
            let filled = |cell: &&str| Some((*cell).to_owned()).filter(|cell| !cell.is_empty());
            Analyte::from(Entry {
                composition: None,
                draft: None,
                subject: None,
                composer: None,
                cells: cells.iter().map(filled).collect(),
                headings: None,
            })
        };
        let measured = row(&[
            "test", "K", "4.0", "mmol/L", "N", "3.5", "5.0", "", "time", "lab", "", "", "", "", "",
            "", "", "1", "1", "1", "true", "false", "5", "true",
        ]);
        assert!(!measured.low_excluded && measured.high_excluded);
        let accuracy = measured.accuracy.expect("an accuracy");
        assert_eq!(("5", true), (accuracy.half.as_str(), accuracy.percent));
        assert!(!measured.absent);
        let absent = row(&[
            "test",
            "K",
            "",
            "",
            "",
            "",
            "",
            "",
            "time",
            "lab",
            "",
            "",
            "",
            "",
            "",
            "",
            "unknown",
            "",
            "",
            "",
            "",
            "",
            "-1",
            "",
            "sample lost",
        ]);
        assert_eq!(Some("unknown, sample lost"), absent.text.as_deref());
        assert!(absent.absent);
        assert_eq!(None, absent.accuracy);
    }

    #[test]
    fn the_precision_a_value_was_stated_in_is_kept() {
        let entry = |cells: &[&str]| Entry {
            composition: None,
            draft: None,
            subject: None,
            composer: None,
            cells: cells.iter().map(|cell| Some((*cell).to_owned())).collect(),
            headings: None,
        };
        let row = Analyte::from(entry(&[
            "test", "K", "4.0", "mmol/L", "N", "3.5", "5.0", "text", "time", "lab", "=", "", "",
            "", "", "", "", "1", "1", "2",
        ]));
        assert_eq!(
            (Some(1), Some(1), Some(2)),
            (row.precision, row.low_precision, row.high_precision)
        );
        let pressure = Reading::of(
            Vital::BloodPressure,
            entry(&["t", "120", "N", "mm[Hg]", "80", "=", "=", "0", "-1"]),
        );
        assert_eq!(
            (Some(0), None),
            (pressure.precision, pressure.second_precision)
        );
    }
}
