// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The latest reading of a vital sign.

use std::fmt;

use serde::Serialize;

use crate::cdr::lifecycle::Draft;
use crate::cdr::record::{Entry, Vital};
use crate::views::record::about::About;
use crate::views::record::event::Summarised;
use crate::views::record::result::decimals;

/// The latest reading of a vital sign (`VITALS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    /// The vital sign.
    pub vital: Vital,
    /// The version id of the composition that holds it.
    pub composition: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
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
    /// What the reading's event says of it, `None` for an actual value.
    pub summarised: Option<Summarised>,
}

impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reading")
            .field("vital", &self.vital)
            .finish_non_exhaustive()
    }
}

impl Reading {
    /// The reading of `vital` the summary shows of `entries`, newest first: the
    /// latest actual one of the patient, and where there is none the latest
    /// that sums up an interval, which says so.
    #[must_use]
    pub fn latest(vital: Vital, entries: Vec<Entry>) -> Option<Self> {
        let mut own: Vec<Self> = entries
            .into_iter()
            .filter(|entry| {
                entry
                    .subject
                    .as_ref()
                    .is_some_and(|subject| About::other(subject).is_none())
            })
            .map(|entry| Self::of(vital, entry))
            .collect();
        let actual = own.iter().position(|one| one.summarised.is_none());
        (!own.is_empty()).then(|| own.swap_remove(actual.unwrap_or(0)))
    }

    /// The reading of `vital` in `entry`, a row of its query.
    #[must_use]
    pub fn of(vital: Vital, entry: Entry) -> Self {
        let mut cells = entry.cells.into_iter();
        let pressure = vital == Vital::BloodPressure;
        let measured = !matches!(vital, Vital::Consciousness | Vital::News2);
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
            draft: entry.draft,
            time: cell(true),
            value: cell(true),
            status: cell(measured),
            units: cell(measured && vital != Vital::Spo2),
            second: cell(pressure),
            bound: cell(measured),
            second_bound: cell(pressure),
            precision: cell(measured).as_deref().and_then(decimals),
            second_precision: cell(pressure).as_deref().and_then(decimals),
            summarised: Summarised::of(cell(true), cell(true), cell(true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::record::sample::{patient, related, row};

    // RM 1.2.0 INTERVAL_EVENT.math_function: 146|mean|, and 640|actual| for the value itself.
    #[test]
    fn the_latest_reading_is_the_patients_own_actual_one() {
        let pulse = |subject, value, code, text, width| {
            row(
                subject,
                "a::b::1",
                &["t", value, "", "/min", "", "", code, text, width],
            )
        };
        let read = |rows| Reading::latest(Vital::Pulse, rows);
        let chosen = read(vec![
            pulse(related("3", "foetus", None), "140", "", "", ""),
            pulse(patient(), "80", "146", "mean", "PT24H"),
            pulse(patient(), "72", "640", "actual", "PT1M"),
        ])
        .expect("a reading");
        assert_eq!(Some("72"), chosen.value.as_deref());
        assert_eq!(None, chosen.summarised);
        let mean = read(vec![pulse(patient(), "80", "146", "mean", "PT24H")]).expect("a reading");
        let said = mean.summarised.expect("a mean says so");
        assert_eq!(
            ("146", Some("PT24H")),
            (said.code.as_str(), said.width.as_deref())
        );
        assert_eq!(
            None,
            read(vec![pulse(related("3", "foetus", None), "140", "", "", "")])
        );
    }

    #[test]
    fn each_magnitude_of_a_blood_pressure_has_its_own_bound() {
        let cells = ["t", "60", "L", "mm[Hg]", "30", "<", "~"];
        let entry = |cells: &[&str]| Entry {
            composition: None,
            draft: None,
            subject: None,
            composer: None,
            cells: cells.iter().map(|cell| Some((*cell).to_owned())).collect(),
            headings: None,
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
