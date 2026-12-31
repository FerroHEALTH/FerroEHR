// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A medication order and the state its steps left it in (RM 1.2.0 `ehr`, The
//! Standard Instruction State Machine).

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;

use crate::cdr::lifecycle::Draft;
use crate::cdr::record::{Entries, Entry};
use crate::views::record::about::About;
use crate::views::record::names;
use crate::views::record::writer::Writer;

/// The state a step left an order in (RM 1.2.0 `ISM_TRANSITION`).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct State {
    /// Its code in the openEHR group `instruction states`, `None` when the
    /// record does not say which of its orders the step carries out, and for a step of a draft.
    pub code: Option<String>,
    /// The careflow step that led to it, by its text.
    pub step: Option<String>,
    /// When.
    pub at: Option<String>,
    /// Whether the step is one of a draft, which settles no state.
    pub draft: Option<Draft>,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State").finish_non_exhaustive()
    }
}

/// The states that end an instruction (RM 1.2.0 `ehr`, The Standard
/// Instruction State Machine): cancelled, aborted, completed and expired.
const ENDED: [&str; 4] = ["528", "531", "532", "533"];

/// The states that halt one for a while: postponed and suspended.
const HALTED: [&str; 2] = ["527", "530"];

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
                let code = entry.cells.get(2).and_then(Option::as_deref);
                let ends = code.is_some_and(|code| ENDED.contains(&code) || HALTED.contains(&code));
                steps.unnamed = steps.unnamed.saturating_add(usize::from(ends));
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
                    state: State {
                        code,
                        step,
                        at,
                        draft: entry.draft,
                    },
                });
        }
        steps
    }
}

impl Steps {
    /// Tells each of `orders` the state its latest step left it in.
    ///
    /// NOTE: our own design, an order whose state the record leaves open is told so and is never
    /// taken for a current one: a step can be a draft, or name a composition of several orders.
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
            let steps = self.of.get(uid).map_or_default(Vec::as_slice);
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
                let code = step.state.code.as_deref();
                step.state.draft.is_none() && code.is_some_and(|code| ENDED.contains(&code))
            });
            order.state = match ended.or(own.first()) {
                Some(step) if step.state.draft.is_some() => Some(State {
                    code: None,
                    ..step.state.clone()
                }),
                Some(step) => Some(step.state.clone()),
                None if !steps.is_empty() || self.more => Some(State {
                    code: None,
                    step: None,
                    at: None,
                    draft: None,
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
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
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
    pub prescriber: Option<Writer>,
    /// The instruction's own name, by which a step can name it.
    #[serde(skip)]
    pub instruction: Option<String>,
    /// When the instruction stops to count (`INSTRUCTION.expiry_time`).
    pub expiry: Option<String>,
    /// What it is about in words (`INSTRUCTION.narrative`).
    pub narrative: Option<String>,
    /// The state its latest step left it in, `None` when no step ended or halted it.
    pub state: Option<State>,
    /// The names of the sections around it, `None` when they are not known.
    pub sections: Option<Vec<String>>,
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
            draft: entry.draft,
            medication: cells.next().flatten(),
            directions: cells.next().flatten(),
            route: cells.next().flatten(),
            start: cells.next().flatten(),
            stop: cells.next().flatten(),
            prescriber: entry.composer.as_ref().map(Writer::from),
            instruction: cells.nth(1).flatten(),
            expiry: cells.next().flatten(),
            narrative: cells.next().flatten(),
            state: None,
            sections: names(entry.headings),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::record::sample::{patient, row};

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

    // RM 1.2.0 common, Version Lifecycle: a draft may be partial and is not reviewed.
    #[test]
    fn a_step_of_a_draft_settles_no_state() {
        let path = "/content[openEHR-EHR-INSTRUCTION.medication_order.v3]";
        let one = || vec![order("a::x::1", "Order")];
        let drafted = |at, code| Entry {
            draft: Some(Draft::Incomplete),
            ..step("a::x::1", path, at, code)
        };
        let states = told(one(), vec![drafted("3", "532")], false);
        let state = states[0].as_ref().expect("a state");
        assert_eq!(
            (None, Some(Draft::Incomplete)),
            (code(Some(state)), state.draft)
        );
        assert_eq!(Some("a step"), state.step.as_deref());
        let both = vec![drafted("3", "245"), step("a::x::1", path, "2", "528")];
        assert_eq!(
            Some("528"),
            code(told(one(), both, false)[0].as_ref()),
            "a finished end stands"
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
            rows: vec![step("", "", "2", "528"), step("", "", "3", "245")],
            more: false,
        });
        assert_eq!(1, nameless.unnamed, "an administration ends no order");
    }
}
