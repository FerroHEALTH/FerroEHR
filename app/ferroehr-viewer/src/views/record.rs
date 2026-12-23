// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's props: its header, the patient-list row of its EHR, and the
//! summary's lists, each read on its own.

use std::fmt;

use serde::Serialize;

use crate::cdr::record::{Entry, Vital};
use crate::views::part::Part;

/// A composition of the summary's recent list.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    /// The composition's version id.
    pub composition: Option<String>,
    /// Its name.
    pub name: Option<String>,
    /// The name of its composer.
    pub composer: Option<String>,
    /// When its context started.
    pub start: Option<String>,
}

impl fmt::Debug for Recent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recent").finish_non_exhaustive()
    }
}

impl From<Entry> for Recent {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            name: cells.next().flatten(),
            composer: cells.next().flatten(),
            start: cells.next().flatten(),
        }
    }
}

/// An entry of a summary's list: what it names and the details beside it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// What it names: a problem, a medication, a substance.
    pub title: Option<String>,
    /// The details the archetype records beside it, in the query's order.
    pub details: Vec<String>,
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Item").finish_non_exhaustive()
    }
}

impl From<Entry> for Item {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            title: cells.next().flatten(),
            details: cells.flatten().collect(),
        }
    }
}

/// A problem or diagnosis of the record (`PROBLEMS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The problem or diagnosis.
    pub name: Option<String>,
    /// The terminology of its code, when it is coded.
    pub terminology: Option<String>,
    /// Its code in that terminology.
    pub code: Option<String>,
    /// When it began.
    pub onset: Option<String>,
    /// Its severity.
    pub severity: Option<String>,
    /// The composer of the composition that records it.
    pub recorder: Option<String>,
    /// When it resolved; a problem without one is active.
    pub resolved: Option<String>,
}

impl fmt::Debug for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Problem").finish_non_exhaustive()
    }
}

impl From<Entry> for Problem {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            name: cells.next().flatten(),
            terminology: cells.next().flatten(),
            code: cells.next().flatten(),
            onset: cells.next().flatten(),
            severity: cells.next().flatten(),
            recorder: cells.next().flatten(),
            resolved: cells.next().flatten(),
        }
    }
}

/// A medication order of the record (`MEDICATION`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The medication ordered.
    pub medication: Option<String>,
    /// The dose and timing as written.
    pub directions: Option<String>,
    /// The route.
    pub route: Option<String>,
    /// When the order starts.
    pub start: Option<String>,
    /// When the order stops; an order without one, or with one still ahead, is active.
    pub stop: Option<String>,
    /// The composer of the composition that orders it.
    pub prescriber: Option<String>,
}

impl fmt::Debug for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Order").finish_non_exhaustive()
    }
}

impl From<Entry> for Order {
    fn from(entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        Self {
            composition: entry.composition,
            medication: cells.next().flatten(),
            directions: cells.next().flatten(),
            route: cells.next().flatten(),
            start: cells.next().flatten(),
            stop: cells.next().flatten(),
            prescriber: cells.next().flatten(),
        }
    }
}

/// The lists of the summary the record holds more of than were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cut {
    /// The problems and diagnoses.
    pub problems: bool,
    /// The medication orders.
    pub medication: bool,
    /// The allergies and intolerances.
    pub allergies: bool,
}

/// The summary of a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Which lists the record holds more of than they show.
    pub cut: Cut,
    /// The latest compositions.
    pub recent: Part<Vec<Recent>>,
    /// The problems and diagnoses.
    pub problems: Part<Vec<Problem>>,
    /// The medication orders.
    pub medication: Part<Vec<Order>>,
    /// The allergies and intolerances.
    pub allergies: Part<Vec<Item>>,
    /// The latest reading of each vital sign the record holds.
    pub vitals: Part<Vec<Reading>>,
}

/// The latest reading of a vital sign (`VITALS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    /// The vital sign.
    pub vital: Vital,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// The time of its event.
    pub time: Option<String>,
    /// Its value: a magnitude, or the text of a coded value.
    pub value: Option<String>,
    /// The normal status the value carries (`H`, `L` and the rest of the
    /// openEHR normal statuses).
    pub status: Option<String>,
    /// The units of the value.
    pub units: Option<String>,
    /// The diastolic value of a blood pressure.
    pub second: Option<String>,
    /// How the value lies to its magnitude, `<` for below it
    /// (`DV_QUANTIFIED.magnitude_status`, RM 1.2.0); `None` is the point.
    pub bound: Option<String>,
    /// The same of the diastolic value.
    pub second_bound: Option<String>,
    /// The decimals the value was stated with (`DV_QUANTITY.precision`).
    pub precision: Option<i32>,
    /// The same of the diastolic value.
    pub second_precision: Option<i32>,
}

impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reading")
            .field("vital", &self.vital)
            .finish_non_exhaustive()
    }
}

impl Reading {
    /// The reading of `vital` in `entry`, a row of its query.
    #[must_use]
    pub fn of(vital: Vital, entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        let pressure = vital == Vital::BloodPressure;
        let mut cell = |selected: bool| {
            if selected {
                cells.next().flatten()
            } else {
                None
            }
        };
        Self {
            vital,
            composition: entry.composition,
            time: cell(true),
            value: cell(true),
            status: cell(true),
            units: cell(vital != Vital::Spo2),
            second: cell(pressure),
            bound: cell(true),
            second_bound: cell(pressure),
            precision: cell(true).as_deref().and_then(decimals),
            second_precision: cell(pressure).as_deref().and_then(decimals),
        }
    }
}

/// The precision `cell` states; -1 says nothing, as one that is no number.
// NOTE: RM 1.2.0 DV_QUANTITY.precision: -1 is "any number of decimal places".
fn decimals(cell: &str) -> Option<i32> {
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
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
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
            composition: entry.composition,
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
        let absence = flavour.map(|flavour| match rest() {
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

    /// A result row: the given name, magnitude and units, and the cells after the laboratory.
    fn result(magnitude: Option<&str>, units: Option<&str>, rest: [Option<&str>; 7]) -> Analyte {
        let mut cells = vec![None, None, magnitude, units];
        cells.extend([None; 6]);
        cells.extend(rest);
        Analyte::from(Entry {
            composition: None,
            cells: cells
                .into_iter()
                .map(|cell| cell.map(str::to_owned))
                .collect(),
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
                cells: cells.iter().map(filled).collect(),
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
            cells: cells.iter().map(|cell| Some((*cell).to_owned())).collect(),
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

    #[test]
    fn each_magnitude_of_a_blood_pressure_has_its_own_bound() {
        let cells = ["t", "60", "L", "mm[Hg]", "30", "<", "~"];
        let entry = |cells: &[&str]| Entry {
            composition: None,
            cells: cells.iter().map(|cell| Some((*cell).to_owned())).collect(),
        };
        let pressure = Reading::of(Vital::BloodPressure, entry(&cells));
        assert_eq!(Some("30"), pressure.second.as_deref());
        assert_eq!(Some("<"), pressure.bound.as_deref());
        assert_eq!(Some("~"), pressure.second_bound.as_deref());
        let saturation = Reading::of(Vital::Spo2, entry(&["t", "70", "L", "<"]));
        assert_eq!(None, saturation.units);
        assert_eq!(None, saturation.precision);
        assert_eq!(Some("<"), saturation.bound.as_deref());
    }
}
