// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Single-EHR AQL evaluated in the server over the facts of design C: the ten
//! statements of the prototype, each compiled by hand into the containment,
//! paths, condition, order and page the engine's IR would give, and one
//! evaluator over the facts of an EHR's current versions. A path that leaves
//! the structure nodes and the typed values reads the node's byte range of the
//! body. No openEHR spec governs evaluation strategy: our own design.

use std::cmp::Ordering;
use std::io::Read as _;

use serde_json::Value;

use super::format::{Facts, Tag, time_key};

/// Which alias a path starts at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alias {
    C,
    E,
}

/// What a path reads at its last structure node.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Tail {
    /// `ELEMENT` `value/magnitude`.
    Magnitude,
    /// `ELEMENT` `value/value`.
    Value,
    /// `EVENT` or `ACTION` `time/value`.
    Time,
    /// `COMPOSITION` `context/start_time/value`.
    StartTime,
    /// `name/value`.
    Name,
    /// The root's `uid/value`.
    Uid,
    /// The root's `archetype_details/template_id/value`.
    Template,
    /// Any other member path, read from the node's byte range of the body.
    Body(&'static [&'static str]),
}

/// One path: its alias, its structure steps (attribute, archetype node id),
/// and its tail.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Path {
    pub alias: Alias,
    pub steps: &'static [(&'static str, Option<&'static str>)],
    pub tail: Tail,
}

/// One statement of the prototype.
#[derive(Debug)]
pub(crate) struct Statement {
    pub name: &'static str,
    pub aql: &'static str,
    pub fetch: Option<i64>,
    /// The entry the composition contains: RM type and archetype id, `None`
    /// for any archetype.
    pub entry: Option<(&'static str, Option<&'static str>)>,
    /// The projected paths; empty with `count`.
    pub select: &'static [Path],
    pub count: bool,
    /// A `>=` condition on a numeric path.
    pub at_least: Option<(Path, f64)>,
    /// The sort path and whether it descends.
    pub order: Option<(Path, bool)>,
}

const C: Alias = Alias::C;
const E: Alias = Alias::E;

const fn p(
    alias: Alias,
    steps: &'static [(&'static str, Option<&'static str>)],
    tail: Tail,
) -> Path {
    Path { alias, steps, tail }
}

const UID: Path = p(C, &[], Tail::Uid);
const START: Path = p(C, &[], Tail::StartTime);
const BP_TIME: Path = p(
    E,
    &[("data", Some("at0001")), ("events", Some("at0006"))],
    Tail::Time,
);
const BP_SYSTOLIC: Path = p(
    E,
    &[
        ("data", Some("at0001")),
        ("events", Some("at0006")),
        ("data", Some("at0003")),
        ("items", Some("at0004")),
    ],
    Tail::Magnitude,
);
const BP_DIASTOLIC: Path = p(
    E,
    &[
        ("data", Some("at0001")),
        ("events", Some("at0006")),
        ("data", Some("at0003")),
        ("items", Some("at0005")),
    ],
    Tail::Magnitude,
);
const T_TIME: Path = p(
    E,
    &[("data", Some("at0002")), ("events", Some("at0003"))],
    Tail::Time,
);
const T_VALUE: Path = p(
    E,
    &[
        ("data", Some("at0002")),
        ("events", Some("at0003")),
        ("data", Some("at0001")),
        ("items", Some("at0004")),
    ],
    Tail::Magnitude,
);

const BP: Option<(&str, Option<&str>)> = Some((
    "OBSERVATION",
    Some("openehr-ehr-observation.blood_pressure.v2"),
));

/// The ten single-EHR statements: the six of cdr-benchmark v0.24.0's patient
/// view `aql_single_ehr_buffers` measures, and four more of its corpus.
pub(crate) const STATEMENTS: [Statement; 10] = [
    Statement {
        name: "chart",
        aql: "SELECT c/uid/value, c/name/value, c/archetype_details/template_id/value, \
              c/context/start_time/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              ORDER BY c/context/start_time/value DESC",
        fetch: Some(20),
        entry: None,
        select: &[UID, p(C, &[], Tail::Name), p(C, &[], Tail::Template), START],
        count: false,
        at_least: None,
        order: Some((START, true)),
    },
    Statement {
        name: "latest blood pressure",
        aql: "SELECT o/data[at0001]/events[at0006]/time/value, \
              o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude, \
              o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
              ORDER BY o/data[at0001]/events[at0006]/time/value DESC",
        fetch: Some(5),
        entry: BP,
        select: &[BP_TIME, BP_SYSTOLIC, BP_DIASTOLIC],
        count: false,
        at_least: None,
        order: Some((BP_TIME, true)),
    },
    Statement {
        name: "temperature trend",
        aql: "SELECT o/data[at0002]/events[at0003]/time/value, \
              o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.body_temperature.v2] \
              ORDER BY o/data[at0002]/events[at0003]/time/value DESC",
        fetch: Some(50),
        entry: Some((
            "OBSERVATION",
            Some("openehr-ehr-observation.body_temperature.v2"),
        )),
        select: &[T_TIME, T_VALUE],
        count: false,
        at_least: None,
        order: Some((T_TIME, true)),
    },
    Statement {
        name: "problem list",
        aql: "SELECT c/uid/value, ev/data[at0001]/items[at0002]/value/value, \
              c/context/start_time/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS EVALUATION ev[openEHR-EHR-EVALUATION.problem_diagnosis.v1] \
              ORDER BY c/context/start_time/value DESC",
        fetch: Some(50),
        entry: Some((
            "EVALUATION",
            Some("openehr-ehr-evaluation.problem_diagnosis.v1"),
        )),
        select: &[
            UID,
            p(
                E,
                &[("data", Some("at0001")), ("items", Some("at0002"))],
                Tail::Value,
            ),
            START,
        ],
        count: false,
        at_least: None,
        order: Some((START, true)),
    },
    Statement {
        name: "latest pulse",
        aql: "SELECT o/data[at0002]/events[at0003]/time/value, \
              o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse.v2] \
              ORDER BY o/data[at0002]/events[at0003]/time/value DESC",
        fetch: Some(1),
        entry: Some(("OBSERVATION", Some("openehr-ehr-observation.pulse.v2"))),
        select: &[T_TIME, T_VALUE],
        count: false,
        at_least: None,
        order: Some((T_TIME, true)),
    },
    Statement {
        name: "count",
        aql: "SELECT count(c) FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c",
        fetch: None,
        entry: None,
        select: &[],
        count: true,
        at_least: None,
        order: None,
    },
    Statement {
        name: "composition meta",
        aql: "SELECT c/uid/value, c/name/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c",
        fetch: None,
        entry: None,
        select: &[UID, p(C, &[], Tail::Name)],
        count: false,
        at_least: None,
        order: None,
    },
    Statement {
        name: "blood pressure data",
        aql: "SELECT c/uid/value, o/data[at0001]/events[at0006]/time/value, \
              o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]",
        fetch: None,
        entry: BP,
        select: &[UID, BP_TIME, BP_SYSTOLIC],
        count: false,
        at_least: None,
        order: None,
    },
    Statement {
        name: "blood pressure filtered",
        aql: "SELECT c/uid/value, \
              o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
              WHERE o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= 140 \
              ORDER BY o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude DESC",
        fetch: None,
        entry: BP,
        select: &[UID, BP_SYSTOLIC],
        count: false,
        at_least: Some((BP_SYSTOLIC, 140.0)),
        order: Some((BP_SYSTOLIC, true)),
    },
    Statement {
        name: "action state",
        aql: "SELECT c/uid/value, a/name/value, a/ism_transition/current_state/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c CONTAINS ACTION a",
        fetch: None,
        entry: Some(("ACTION", None)),
        select: &[
            UID,
            p(E, &[], Tail::Name),
            p(
                E,
                &[],
                Tail::Body(&["ism_transition", "current_state", "value"]),
            ),
        ],
        count: false,
        at_least: None,
        order: None,
    },
];

/// One version as the facts read returns it: its facts and, when the
/// statement reads past the facts, its gzip body.
#[derive(Debug)]
pub(crate) struct Stored {
    pub facts: Vec<u8>,
    pub body: Option<Vec<u8>>,
}

/// Whether a statement reads any path from the body.
pub(crate) fn needs_body(statement: &Statement) -> bool {
    statement
        .select
        .iter()
        .chain(statement.order.iter().map(|(p, _)| p))
        .any(|p| matches!(p.tail, Tail::Body(_)))
}

/// Whether `have` (lowercased) is `want` or a specialisation of it (BASE
/// `architecture_overview` §Design-time Relationships).
fn archetype_matches(have: &str, want: &str) -> bool {
    if have == want {
        return true;
    }
    let Some((stem, version)) = want.rsplit_once('.') else {
        return false;
    };
    have.strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.rsplit_once('.'))
        .is_some_and(|(_, v)| v == version)
}

/// The structure children of `node` under `attr` with `archetype`.
fn children(facts: Facts<'_>, node: u32, attr: u32, archetype: Option<u32>, out: &mut Vec<u32>) {
    let hi = facts.hi(node);
    let mut child = node + 1;
    while child <= hi {
        if facts.attr(child) == attr && archetype.is_none_or(|a| facts.archetype(child) == a) {
            out.push(child);
        }
        child = facts.hi(child) + 1;
    }
}

/// One version's facts, with its body decompressed on first need.
struct Version<'a> {
    facts: Facts<'a>,
    gzip: Option<&'a [u8]>,
    text: Option<Vec<u8>>,
}

impl Version<'_> {
    fn body(&mut self) -> Option<&[u8]> {
        if self.text.is_none() {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(self.gzip?)
                .read_to_end(&mut out)
                .ok()?;
            self.text = Some(out);
        }
        self.text.as_deref()
    }
}

/// The values `path` reaches from the alias node `from`.
fn values(version: &mut Version<'_>, from: u32, path: &Path, out: &mut Vec<Value>) {
    let facts = version.facts;
    let mut at = vec![from];
    let mut next = Vec::new();
    for (attr, archetype) in path.steps {
        let Some(attr) = facts.find(attr) else {
            return;
        };
        let archetype = match archetype {
            Some(a) => match facts.find(a) {
                Some(id) => Some(id),
                None => return,
            },
            None => None,
        };
        next.clear();
        for node in &at {
            children(facts, *node, attr, archetype, &mut next);
        }
        std::mem::swap(&mut at, &mut next);
    }
    let raw = |text: Option<&str>| text.and_then(|t| serde_json::from_str::<Value>(t).ok());
    for node in at {
        let value = match path.tail {
            Tail::Magnitude => (facts.tag(node) == Tag::Number)
                .then(|| raw(facts.vtext(node)))
                .flatten(),
            Tail::Value => matches!(facts.tag(node), Tag::Text | Tag::Coded | Tag::Time)
                .then(|| raw(facts.vtext(node)))
                .flatten(),
            Tail::Time => (facts.tag(node) == Tag::Time)
                .then(|| raw(facts.vtext(node)))
                .flatten(),
            Tail::StartTime => {
                let context = facts.find("context").and_then(|attr| {
                    let mut c = Vec::new();
                    children(facts, node, attr, None, &mut c);
                    c.first().copied()
                });
                let holder = context.unwrap_or(node);
                (facts.tag(holder) == Tag::Time)
                    .then(|| raw(facts.vtext(holder)))
                    .flatten()
            }
            Tail::Name => raw(facts.name(node)),
            Tail::Uid => raw(facts.uid()),
            Tail::Template => raw(facts.template()),
            Tail::Body(members) => {
                let span = facts.span(node);
                version
                    .body()
                    .and_then(|b| b.get(span))
                    .and_then(|b| serde_json::from_slice::<Value>(b).ok())
                    .and_then(|v| members.iter().try_fold(v, |v, m| v.get(*m).cloned()))
            }
        };
        out.push(value.unwrap_or(Value::Null));
    }
}

/// The order of two sort values: numbers by value, date-times by instant,
/// other strings by text; a null sorts last.
fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        (Value::Number(x), Value::Number(y)) => x
            .as_f64()
            .partial_cmp(&y.as_f64())
            .unwrap_or(Ordering::Equal),
        (Value::String(x), Value::String(y)) => match (time_key(x), time_key(y)) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => x.cmp(y),
        },
        _ => Ordering::Equal,
    }
}

/// The rows `statement` answers over `stored`, the EHR's current versions.
///
/// # Panics
/// On a facts table that fails validation.
pub(crate) fn evaluate(statement: &Statement, stored: &[Stored]) -> Vec<Vec<Value>> {
    let mut rows: Vec<(Value, Vec<Value>)> = Vec::new();
    let mut count = 0u64;
    let mut entries = Vec::new();
    let mut cells: Vec<Vec<Value>> = Vec::new();
    let mut key = Vec::new();
    for s in stored {
        let facts = Facts::new(&s.facts, None).expect("a valid facts table");
        let mut version = Version {
            facts,
            gzip: s.body.as_deref(),
            text: None,
        };
        let composition = facts.find("COMPOSITION");
        if composition.is_none_or(|t| facts.rm_type(0) != t) {
            continue;
        }
        entries.clear();
        match statement.entry {
            None => entries.push(0),
            Some((rm_type, archetype)) => {
                let Some(rm_type) = facts.find(rm_type) else {
                    continue;
                };
                for n in 1..facts.len() {
                    if facts.rm_type(n) == rm_type
                        && archetype.is_none_or(|want| {
                            facts
                                .string(facts.archetype(n))
                                .is_some_and(|have| archetype_matches(have, want))
                        })
                    {
                        entries.push(n);
                    }
                }
            }
        }
        for entry in entries.iter().copied() {
            let from = |alias: Alias| if alias == Alias::C { 0 } else { entry };
            if let Some((path, least)) = &statement.at_least {
                key.clear();
                values(&mut version, from(path.alias), path, &mut key);
                if !key.iter().any(|v| v.as_f64().is_some_and(|n| n >= *least)) {
                    continue;
                }
            }
            if statement.count {
                count += 1;
                continue;
            }
            cells.clear();
            for path in statement.select {
                let mut out = Vec::new();
                values(&mut version, from(path.alias), path, &mut out);
                if out.is_empty() {
                    out.push(Value::Null);
                }
                cells.push(out);
            }
            let sort = statement.order.as_ref().map(|(path, _)| {
                key.clear();
                values(&mut version, from(path.alias), path, &mut key);
                key.first().cloned().unwrap_or(Value::Null)
            });
            let mut combos: Vec<Vec<Value>> = vec![Vec::new()];
            for column in &cells {
                combos = combos
                    .into_iter()
                    .flat_map(|row| {
                        column.iter().map(move |v| {
                            let mut r = row.clone();
                            r.push(v.clone());
                            r
                        })
                    })
                    .collect();
            }
            for row in combos {
                rows.push((sort.clone().unwrap_or(Value::Null), row));
            }
        }
    }
    if statement.count {
        return vec![vec![Value::from(count)]];
    }
    if let Some((_, descending)) = statement.order {
        rows.sort_by(|a, b| {
            let o = compare(&a.0, &b.0);
            if descending { o.reverse() } else { o }
        });
    }
    let fetch = statement
        .fetch
        .and_then(|f| usize::try_from(f).ok())
        .unwrap_or(usize::MAX);
    rows.into_iter().take(fetch).map(|(_, row)| row).collect()
}
