// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's props: its header, the patient-list row of its EHR, and the
//! summary's lists, each read on its own.

use std::collections::BTreeMap;
use std::fmt;

use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use serde::Serialize;

use crate::cdr::record::{Entries, Entry, Vital};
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
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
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
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            title: cells.next().flatten(),
            details: cells.flatten().collect(),
        }
    }
}

/// Whom an entry is about when that is not the patient (RM 1.2.0
/// `ENTRY.subject`): a foetus, a donor, a family member.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct About {
    /// The relationship to the patient, by its text.
    pub relationship: Option<String>,
    /// The person's name, when the entry gives one.
    pub name: Option<String>,
}

impl fmt::Debug for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("About").finish_non_exhaustive()
    }
}

/// `0|self|` of the openEHR group `subject relationship`.
const SELF: &str = "0";

impl About {
    /// Whom `subject` is, `None` for the patient: a `PARTY_SELF`, or a
    /// `PARTY_RELATED` whose relationship is self.
    #[must_use]
    pub fn other(subject: &PartyProxy) -> Option<Self> {
        match subject {
            PartyProxy::PartySelf(_) => None,
            PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(related)) => {
                let code = &related.relationship.defining_code;
                let own = code.code_string == SELF && code.terminology_id.value == "openehr";
                (!own).then(|| Self {
                    relationship: Some(related.relationship.value.clone()),
                    name: related.name.clone(),
                })
            }
            PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(identified)) => {
                Some(Self {
                    relationship: None,
                    name: identified.name.clone(),
                })
            }
        }
    }
}

/// What an `INTERVAL_EVENT` says of its values: the function that made one of
/// the many in its width (RM 1.2.0 `data_structures`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summarised {
    /// The code of the function in the openEHR group `event math function`.
    pub code: String,
    /// Its text.
    pub text: Option<String>,
    /// How long the interval is, an ISO 8601 duration.
    pub width: Option<String>,
}

/// `640|actual|`, the function of a value that is the value itself.
const ACTUAL: &str = "640";

impl Summarised {
    /// What the cells `code`, `text` and `width` of an event say, `None` for
    /// a point in time and for an actual value.
    fn of(code: Option<String>, text: Option<String>, width: Option<String>) -> Option<Self> {
        code.filter(|code| code != ACTUAL)
            .map(|code| Self { code, text, width })
    }
}

/// A problem or diagnosis of the record (`PROBLEMS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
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
            about: entry.subject.as_ref().and_then(About::other),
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

/// The state a step left an order in (RM 1.2.0 `ISM_TRANSITION`).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct State {
    /// Its code in the openEHR group `instruction states`, `None` when the
    /// record does not say which of its orders the step carries out.
    pub code: Option<String>,
    /// The careflow step that led to it, by its text.
    pub step: Option<String>,
    /// When.
    pub at: Option<String>,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State").finish_non_exhaustive()
    }
}

/// The states that end an instruction (RM 1.2.0 `ehr`, The Standard
/// Instruction State Machine): cancelled, aborted, completed and expired.
const ENDED: [&str; 4] = ["528", "531", "532", "533"];

/// A step of an instruction (`STEPS`).
struct Step {
    /// The path of the instruction in its composition.
    path: Option<String>,
    /// The state the step leaves it in.
    state: State,
}

/// The steps of the record by the composition that holds their instruction.
#[derive(Default)]
pub struct Steps {
    /// The steps, the latest first, by the composition's object id.
    of: BTreeMap<String, Vec<Step>>,
    /// The steps that end or halt an instruction they do not name.
    pub unnamed: usize,
    /// Whether the record holds more steps than were read.
    more: bool,
}

impl fmt::Debug for Steps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Steps").finish_non_exhaustive()
    }
}

/// How the archetype id of an instruction opens.
const INSTRUCTION: &str = "openEHR-EHR-INSTRUCTION.";

/// How the archetype id of a medication order opens.
const MEDICATION_ORDER: &str = "openEHR-EHR-INSTRUCTION.medication_order.";

/// The versioned object of the version or object id `id`.
fn object_of(id: &str) -> &str {
    id.split_once("::").map_or(id, |(object, _)| object)
}

impl From<Entries> for Steps {
    fn from(read: Entries) -> Self {
        let mut steps = Self {
            more: read.more,
            ..Self::default()
        };
        for entry in read.rows {
            let Some(instruction) = entry.composition else {
                steps.unnamed = steps.unnamed.saturating_add(1);
                continue;
            };
            let mut cells = entry.cells.into_iter();
            let path = cells.next().flatten();
            // A composition can hold other instructions, whose steps say nothing of an order.
            if path
                .as_deref()
                .is_some_and(|path| path.contains(INSTRUCTION) && !path.contains(MEDICATION_ORDER))
            {
                continue;
            }
            let at = cells.next().flatten();
            let code = cells.next().flatten();
            let step = cells.nth(1).flatten();
            steps
                .of
                .entry(object_of(&instruction).to_owned())
                .or_default()
                .push(Step {
                    path,
                    state: State { code, step, at },
                });
        }
        steps
    }
}

impl Steps {
    /// Tells each of `orders` the state its latest step left it in.
    ///
    /// NOTE: our own design, an order whose state the record leaves open is told so and is never
    /// taken for a current one: a step can name a composition that holds several orders.
    pub fn tell(&self, orders: &mut [Order]) {
        let mut held: BTreeMap<String, usize> = BTreeMap::new();
        let mut by_name: BTreeMap<(String, String), usize> = BTreeMap::new();
        for order in orders.iter() {
            let Some(uid) = order.composition.as_deref().map(object_of) else {
                continue;
            };
            let count = held.entry(uid.to_owned()).or_default();
            *count = count.saturating_add(1);
            if let Some(name) = &order.instruction {
                let count = by_name.entry((uid.to_owned(), name.clone())).or_default();
                *count = count.saturating_add(1);
            }
        }
        for order in orders {
            let Some(uid) = order.composition.as_deref().map(object_of) else {
                continue;
            };
            let steps = self.of.get(uid).map(Vec::as_slice).unwrap_or_default();
            let alone = held.get(uid).is_some_and(|count| *count == 1);
            // The name predicate of the instruction's path, where one order alone has that name.
            let predicate = order.instruction.as_ref().and_then(|name| {
                let count = by_name.get(&(uid.to_owned(), name.clone()));
                (count == Some(&1)).then(|| format!("'{name}'"))
            });
            let named = |step: &&Step| {
                let path = step.path.as_deref().unwrap_or_default();
                predicate.as_deref().is_some_and(|name| path.contains(name))
            };
            let own: Vec<&Step> = steps.iter().filter(|step| alone || named(step)).collect();
            // An ended instruction stays ended, whatever a step recorded late says.
            let ended = own.iter().find(|step| {
                step.state
                    .code
                    .as_deref()
                    .is_some_and(|code| ENDED.contains(&code))
            });
            order.state = match ended.or(own.first()) {
                Some(step) => Some(step.state.clone()),
                None if !steps.is_empty() || self.more => Some(State {
                    code: None,
                    step: None,
                    at: None,
                }),
                None => None,
            };
        }
    }
}

/// A medication order of the record (`MEDICATION`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    /// Whom it is for, `None` for the patient.
    pub about: Option<About>,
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
    /// The instruction's own name, by which a step can name it.
    #[serde(skip)]
    pub instruction: Option<String>,
    /// When the instruction stops to count (`INSTRUCTION.expiry_time`).
    pub expiry: Option<String>,
    /// What it is about in words (`INSTRUCTION.narrative`).
    pub narrative: Option<String>,
    /// The state its latest step left it in, `None` when no step ended or halted it.
    pub state: Option<State>,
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
            about: entry.subject.as_ref().and_then(About::other),
            composition: entry.composition,
            medication: cells.next().flatten(),
            directions: cells.next().flatten(),
            route: cells.next().flatten(),
            start: cells.next().flatten(),
            stop: cells.next().flatten(),
            prescriber: cells.next().flatten(),
            instruction: cells.next().flatten(),
            expiry: cells.next().flatten(),
            narrative: cells.next().flatten(),
            state: None,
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
    /// The steps that end or halt an order they do not name.
    pub unnamed_steps: usize,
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
    /// Whom it is about, `None` for the patient.
    pub about: Option<About>,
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

    /// A result row: the given name, magnitude and units, and the cells after the laboratory.
    fn result(magnitude: Option<&str>, units: Option<&str>, rest: [Option<&str>; 7]) -> Analyte {
        let mut cells = vec![None, None, magnitude, units];
        cells.extend([None; 6]);
        cells.extend(rest);
        Analyte::from(Entry {
            composition: None,
            subject: None,
            cells: cells
                .into_iter()
                .map(|cell| cell.map(str::to_owned))
                .collect(),
        })
    }

    /// A `PARTY_RELATED` named `name` whose relationship has the code `code`.
    fn related(code: &str, text: &str, name: Option<&str>) -> PartyProxy {
        let name = name.map_or_else(String::new, |name| format!(r#""name":"{name}","#));
        openehr_its::json::from_canonical_json(&format!(
            r#"{{"_type":"PARTY_RELATED",{name}"relationship":{{"_type":"DV_CODED_TEXT",
            "value":"{text}","defining_code":{{"_type":"CODE_PHRASE","code_string":"{code}",
            "terminology_id":{{"_type":"TERMINOLOGY_ID","value":"openehr"}}}}}}}}"#
        ))
        .expect("a party")
    }

    /// The subject of the record.
    fn patient() -> PartyProxy {
        openehr_its::json::from_canonical_json(r#"{"_type":"PARTY_SELF"}"#).expect("a party")
    }

    /// An entry about `subject` with `cells`, an empty one absent.
    fn row(subject: PartyProxy, composition: &str, cells: &[&str]) -> Entry {
        Entry {
            composition: Some(composition.to_owned()),
            subject: Some(subject),
            cells: cells
                .iter()
                .map(|cell| Some((*cell).to_owned()).filter(|cell| !cell.is_empty()))
                .collect(),
        }
    }

    // RM 1.2.0 ENTRY.subject and PARTY_RELATED.relationship.
    #[test]
    fn an_entry_says_whom_it_is_about_unless_it_is_the_patient() {
        assert_eq!(None, About::other(&patient()));
        assert_eq!(
            None,
            About::other(&related("0", "self", Some("Jordan Sample")))
        );
        let mut elsewhere = related("0", "zero", None);
        if let PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(one)) = &mut elsewhere {
            one.relationship.defining_code.terminology_id.value = "local".to_owned();
        }
        assert!(
            About::other(&elsewhere).is_some(),
            "0 is self in the openEHR terminology alone"
        );
        let foetus = Problem::from(row(related("3", "foetus", None), "a::b::1", &["Anaemia"]));
        let about = foetus.about.expect("another subject");
        assert_eq!(Some("foetus"), about.relationship.as_deref());
        let donor: PartyProxy = openehr_its::json::from_canonical_json(
            r#"{"_type":"PARTY_IDENTIFIED","name":"Donor 7"}"#,
        )
        .expect("a party");
        let about = About::other(&donor).expect("another subject");
        assert_eq!(Some("Donor 7"), about.name.as_deref());
    }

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

    /// An order in `composition` whose instruction is named `name`.
    fn order(composition: &str, name: &str) -> Order {
        Order::from(row(
            patient(),
            composition,
            &["Amoxicillin", "", "", "", "", "", name],
        ))
    }

    /// A step that left the instruction at `path` of `composition` in `code`.
    fn step(composition: &str, path: &str, at: &str, code: &str) -> Entry {
        let mut step = row(
            patient(),
            composition,
            &[path, at, code, "a state", "a step"],
        );
        step.composition = step.composition.filter(|id| !id.is_empty());
        step
    }

    fn told(mut orders: Vec<Order>, steps: Vec<Entry>, more: bool) -> Vec<Option<State>> {
        Steps::from(Entries { rows: steps, more }).tell(&mut orders);
        orders.into_iter().map(|order| order.state).collect()
    }

    fn code(state: Option<&State>) -> Option<&str> {
        state.and_then(|state| state.code.as_deref())
    }

    // RM 1.2.0 ehr, The Standard Instruction State Machine.
    #[test]
    fn an_order_is_in_the_state_its_latest_step_left_it_in() {
        let path = "/content[openEHR-EHR-INSTRUCTION.medication_order.v3]";
        let one = || vec![order("a::x::1", "Order")];
        let states = told(one(), vec![step("a::x::1", path, "2", "531")], false);
        assert_eq!(Some("531"), code(states[0].as_ref()), "aborted");
        let resumed = vec![
            step("a::x::1", path, "3", "245"),
            step("a::x::1", path, "2", "530"),
        ];
        assert_eq!(
            Some("245"),
            code(told(one(), resumed, false)[0].as_ref()),
            "active again"
        );
        let late = vec![
            step("a::x::2", path, "3", "245"),
            step("a::x::1", path, "2", "528"),
        ];
        assert_eq!(
            Some("528"),
            code(told(one(), late, false)[0].as_ref()),
            "cancelled is final"
        );
        assert_eq!(
            vec![None],
            told(one(), Vec::new(), false),
            "no step ended it"
        );
        let other = "/content[openEHR-EHR-INSTRUCTION.service_request.v1]";
        let done = vec![step("a::x::1", other, "2", "532")];
        assert_eq!(
            vec![None],
            told(one(), done, false),
            "of another instruction"
        );
    }

    #[test]
    fn an_order_whose_state_the_record_leaves_open_is_told_so() {
        let two = || vec![order("a::x::1", "First"), order("a::x::1", "Second")];
        let named = "/content[openEHR-EHR-INSTRUCTION.medication_order.v3, 'Second']";
        let states = told(two(), vec![step("a::x::1", named, "2", "531")], false);
        assert_eq!(Some("531"), code(states[1].as_ref()));
        assert!(states[0].as_ref().is_some_and(|state| state.code.is_none()));
        let alike = vec![order("a::x::1", "Order"), order("a::x::1", "Order")];
        let states = told(alike, vec![step("a::x::1", "'Order'", "2", "531")], false);
        assert!(
            states
                .iter()
                .all(|state| state.is_some() && code(state.as_ref()).is_none())
        );
        let cut = told(vec![order("a::x::1", "Order")], Vec::new(), true);
        assert!(
            cut[0].is_some(),
            "a list of steps cut off tells no order it is current"
        );
        let nameless = Steps::from(Entries {
            rows: vec![step("", "", "2", "528")],
            more: false,
        });
        assert_eq!(1, nameless.unnamed);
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
                subject: None,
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
            subject: None,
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
            subject: None,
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
