// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored composition opened in the form of its template, and the next
//! version a changed form gives.
//!
//! The form reads and writes FLAT, which carries less than a composition
//! holds: a renamed node, a hyperlink or the time of a participation has no
//! FLAT key. So the next version is the stored composition with the changed
//! fields put into it ([`Stored`]), never the document the form writes. What
//! the form cannot carry it does not change: such a field is locked, and it
//! names its value.
//!
//! A changed value is replaced whole. What the version said of the old one,
//! such as its `normal_status`, goes with it, and the field lists that. The
//! one exception is a stored `magnitude_status`, which the field shows as an
//! input of its own, since `<` 5 is another result than 5.
//!
//! No specification governs how a client edits a composition: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a stored value is read by the RM attribute the form names, from canonical JSON of any class"
)]

use std::collections::{BTreeMap, BTreeSet};

use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::model::is_a;
use openehr_sdt::flat::attribute_keys::{KeyForm, attribute_of_key};
use openehr_sdt::flat::convert::{rm_from_flat, rm_to_flat};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateInputType};
use serde_json::{Map, Value};

use crate::cdr::carried::{CarryError, Stored};
use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::views::form::{Choice, Field, Form, Input, Refusal, Unwritten, given, text_of};

/// The values of `magnitude_status` (RM `DV_QUANTIFIED`, invariant
/// `Magnitude_status_valid`).
const STATUSES: [&str; 6] = ["=", "<", ">", "<=", ">=", "~"];

/// Why a composition does not open in the form of its template.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Unopened {
    /// Its FLAT document does not read back as a composition.
    #[error("the FLAT document of the composition does not read back")]
    Flat(#[source] FlatError),
    /// Its FLAT document holds a value of no FLAT kind.
    #[error("the composition writes a FLAT value of no known kind")]
    Value(#[source] serde_json::Error),
    /// Its FLAT document leaves out a node the composition holds, or holds one
    /// twice, so the form would not show what is stored.
    #[error("the FLAT document does not hold each node of the composition once")]
    Nodes,
    /// It takes no marks.
    #[error("the composition does not open for a change")]
    Marks(#[source] CarryError),
}

impl Unopened {
    /// Which way the composition does not open, for a log line that holds no
    /// value of it.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Flat(_) => "flat",
            Self::Value(_) => "value",
            Self::Nodes => "nodes",
            Self::Marks(_) => "marks",
        }
    }
}

/// Why a changed form gives no next version.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Unsaved {
    /// A posted value is no value of the form.
    #[error("the form gives no document")]
    Form(Unwritten),
    /// The changed document is no composition of the template.
    #[error("the changed form gives no composition")]
    Flat(#[source] FlatError),
    /// A change has no certain place in the stored composition.
    #[error("the change does not go into the stored composition")]
    Carry(#[from] CarryError),
}

/// A stored composition with the form it is edited in.
pub struct EditedComposition {
    stored: Stored<Composition>,
    /// The FLAT document of the marked copy.
    document: FlatDocument,
    /// What the form writes of the marked copy untouched.
    shown: Composition,
    /// The time the document's defaults take, the same for both writings.
    now: String,
    form: Form,
}

impl std::fmt::Debug for EditedComposition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditedComposition")
            .field("template", &self.form.template)
            .finish_non_exhaustive()
    }
}

impl EditedComposition {
    /// `composition` opened in the form of its template `wt`.
    ///
    /// # Errors
    /// Returns [`Unopened`] for a composition whose FLAT document the form
    /// cannot read or does not give a composition again.
    pub fn open(composition: &Composition, wt: &WebTemplate, now: &str) -> Result<Self, Unopened> {
        let stored = Stored::of(composition).map_err(Unopened::Marks)?;
        let flat = rm_to_flat(stored.marked(), wt);
        let shown = rm_from_flat(&flat, wt, now).map_err(Unopened::Flat)?;
        let document: FlatDocument =
            serde_json::from_value(Value::Object(flat)).map_err(Unopened::Value)?;
        let places = Places::of(&stored, &document, &wt.tree.id);
        if !places.each_once() {
            return Err(Unopened::Nodes);
        }
        let mut form = Form::of(wt);
        for field in form.groups.iter_mut().flat_map(|group| &mut group.fields) {
            places.describe(field);
        }
        Ok(Self {
            stored,
            document,
            shown,
            now: now.to_owned(),
            form,
        })
    }

    /// The form, each field with what the stored value brings: its status,
    /// what goes with a change, and whether the form changes it at all.
    #[must_use]
    pub fn form(&self) -> &Form {
        &self.form
    }

    /// The text each input holds in the version, by its FLAT key; a locked
    /// field fills none.
    #[must_use]
    pub fn filled(&self) -> BTreeMap<String, String> {
        self.form
            .fields()
            .filter(|field| field.locked.is_none())
            .flat_map(|field| {
                field.all_inputs().filter_map(|input| {
                    Some((input.key.clone(), field.held(input, &self.document)?))
                })
            })
            .collect()
    }

    /// The next version of the composition: the stored one with the fields
    /// the posted `values` change. Unchanged values give the stored
    /// composition.
    ///
    /// # Errors
    /// Returns [`Unsaved::Form`] for a key that is no input of the form, a
    /// value its input refuses and a value for a locked field,
    /// [`Unsaved::Flat`] when the values give no composition of the template,
    /// and [`Unsaved::Carry`] for a change with no certain place in the
    /// stored composition.
    pub fn next(
        &self,
        values: &BTreeMap<String, Option<String>>,
        wt: &WebTemplate,
    ) -> Result<Composition, Unsaved> {
        let amended = self.amended(values).map_err(Unsaved::Form)?;
        let flat: Map<String, Value> = amended
            .document
            .into_iter()
            .map(|(key, value)| (key, json_of(value)))
            .collect();
        let wanted = rm_from_flat(&flat, wt, &self.now).map_err(Unsaved::Flat)?;
        // A reader leaves out a value it cannot build, which is no way to refuse one.
        let read = rm_to_flat(&wanted, wt);
        let holds = |field: &String| {
            read.keys()
                .any(|key| below(key, field).is_some_and(is_data))
        };
        if let Some(key) = amended.written.into_iter().find(|field| !holds(field)) {
            return Err(Unsaved::Form(Unwritten::Value {
                key,
                refusal: Refusal::Locked,
            }));
        }
        Ok(self.stored.next(&self.shown, &wanted, &amended.cleared)?)
    }

    /// The FLAT document with the changed fields of `values`.
    fn amended(&self, values: &BTreeMap<String, Option<String>>) -> Result<Amended, Unwritten> {
        self.form.knows(values)?;
        let filled = self.filled();
        let unit_kept = |field: &Field| {
            let units = format!("{}|units", field.key);
            given(values.get(&units)) == filled.get(&units).map(|text| text.trim())
        };
        let mut document = self.document.clone();
        let (mut written_fields, mut emptied) = (Vec::new(), Vec::new());
        for field in self.form.fields() {
            let unchanged = field
                .all_inputs()
                .all(|input| given(values.get(&input.key)) == given_text(filled.get(&input.key)));
            if unchanged {
                continue;
            }
            if field.locked.is_some() {
                return Err(Unwritten::Value {
                    key: field.key.clone(),
                    refusal: Refusal::Locked,
                });
            }
            let written = field
                .inputs
                .iter()
                .any(|input| given(values.get(&input.key)).is_some());
            let element = element_of(&field.key, &document);
            document.retain(|key, _| {
                if let Some(rest) = below(key, &field.key)
                    && !is_of_the_element(rest)
                {
                    return written && stays_with(field, rest, unit_kept(field));
                }
                // NOTE: RM `ELEMENT`, `Inv_null_flavour_indicated`: a value and a null flavour exclude each other.
                !(written
                    && element
                        .as_deref()
                        .is_some_and(|element| below(key, element).is_some_and(says_why_null)))
            });
            if written {
                field.write(values, &mut document)?;
                written_fields.push(field.key.clone());
            } else {
                emptied.push(field.key.clone());
            }
        }
        let mut cleared = BTreeSet::new();
        for key in &emptied {
            prune(key, &mut document, &mut cleared);
        }
        Ok(Amended {
            document,
            written: written_fields,
            cleared,
        })
    }
}

/// The JSON of a FLAT value.
fn json_of(value: FlatValue) -> Value {
    match value {
        FlatValue::Boolean(value) => value.into(),
        FlatValue::Integer(value) => value.into(),
        FlatValue::Decimal(value) => value.into(),
        FlatValue::Text(value) => value.into(),
    }
}

/// A FLAT document with the changes of a posted form.
struct Amended {
    document: FlatDocument,
    /// The keys of the fields that were given a value.
    written: Vec<String>,
    /// The marks of the elements the form cleared.
    cleared: BTreeSet<String>,
}

/// `text` as a posted one is read, so a stored text of spaces alone, which a
/// form posts as nothing, counts as unchanged.
fn given_text(text: Option<&String>) -> Option<&str> {
    text.map(|text| text.trim()).filter(|text| !text.is_empty())
}

/// What `key` has after `prefix`, when it is `prefix`, one of its suffixes or
/// a key below it.
fn below<'k>(key: &'k str, prefix: &str) -> Option<&'k str> {
    key.strip_prefix(prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with(['|', '/']))
}

/// The first segment of `rest`, without its index and suffix.
fn first_segment(rest: &str) -> Option<&str> {
    let segment = rest.strip_prefix('/')?.split(['/', '|']).next()?;
    segment.split(':').next()
}

/// Whether `rest`, below the key of an element, is of the element and not of
/// its value (RM `LOCATABLE`: its links, feeder audit and uid).
fn is_of_the_element(rest: &str) -> bool {
    first_segment(rest).is_some_and(|segment| {
        [KeyForm::Step, KeyForm::IndexedStep]
            .into_iter()
            .filter_map(|form| attribute_of_key("ELEMENT", segment, form))
            .any(|row| row.rm_class == "LOCATABLE")
    })
}

/// Whether `rest`, below the key of an element, says why it has no value.
fn says_why_null(rest: &str) -> bool {
    matches!(first_segment(rest), Some("_null_flavour" | "_null_reason"))
}

/// Whether `rest` of a changed value stays, since it says how to read what
/// the inputs show: which system a kept unit or a free code is from, and
/// which kind of proportion the two numbers are.
///
/// NOTE: RM 1.2.0 `DV_QUANTITY.units_system`: a unit is a UCUM one unless the system is stated, so
/// a unit kept without it would be read as another one.
fn stays_with(field: &Field, rest: &str, unit_kept: bool) -> bool {
    match rest {
        "|units_system" | "|units_display_name" => unit_kept,
        "|type" => field.rm_type == "DV_PROPORTION",
        "|terminology" => {
            field.rm_type == "DV_CODED_TEXT" && field.inputs.iter().all(|i| i.choices.is_empty())
        }
        _ => false,
    }
}

/// The key of the element the field `key` is the value of: the field itself,
/// or the node above it for one of the types a value may take.
fn element_of(key: &str, document: &FlatDocument) -> Option<String> {
    let above = key.rsplit_once('/').map(|(above, _)| above);
    [Some(key), above]
        .into_iter()
        .flatten()
        .find(|key| document.contains_key(&uid_key(key)))
        .map(str::to_owned)
}

/// The FLAT key of the uid of the node `key` (`master05`, `LOCATABLE`).
fn uid_key(key: &str) -> String {
    format!("{key}/_uid")
}

/// Whether `rest`, below the key of a node, is data of the node: a value or
/// a null flavour, and not what is only said about a node.
fn is_data(rest: &str) -> bool {
    let about = rest
        .split(['/', '|'])
        .find(|segment| segment.starts_with('_'));
    about.is_none_or(|segment| matches!(segment, "_null_flavour" | "_null_reason"))
}

/// Takes the emptied field `key` out of `document` with every node above it
/// that holds no data any more, and adds the marks of the nodes that leave.
fn prune(key: &str, document: &mut FlatDocument, cleared: &mut BTreeSet<String>) {
    let mut node = Some(key);
    while let Some(key) = node.filter(|key| key.contains('/')) {
        if document
            .keys()
            .any(|held| below(held, key).is_some_and(is_data))
        {
            return;
        }
        document.retain(|held, uid| {
            let leaves = below(held, key).is_some();
            if leaves && *held == uid_key(key) {
                cleared.insert(text_of(uid));
            }
            !leaves
        });
        node = key.rsplit_once('/').map(|(above, _)| above);
    }
}

/// The nodes of the marked copy by the FLAT keys the form names them by.
struct Places<'v> {
    root: &'v Value,
    /// The key of the composition itself.
    id: &'v str,
    document: &'v FlatDocument,
    /// Each marked node with the nodes it stands in, the nearest first.
    nodes: BTreeMap<&'v str, Vec<&'v Value>>,
}

/// The value a field stands for in the stored composition.
enum Held<'v> {
    /// None, and the form holds none either.
    Nothing,
    /// None, and the element says why.
    Null,
    /// This one.
    Value(&'v Value),
    /// One the form writes from a place that is not known.
    Unknown,
}

impl<'v> Places<'v> {
    fn of(stored: &'v Stored<Composition>, document: &'v FlatDocument, id: &'v str) -> Self {
        let mut nodes = BTreeMap::new();
        gather(stored.tree(), &mut Vec::new(), &mut nodes);
        Self {
            root: stored.tree(),
            id,
            document,
            nodes,
        }
    }

    /// Whether the document names every marked node whose uid FLAT writes, and
    /// each of them once.
    fn each_once(&self) -> bool {
        let mut named = BTreeSet::new();
        let once = self
            .document
            .iter()
            .filter(|(key, _)| key.ends_with("/_uid"))
            .all(|(_, mark)| named.insert(text_of(mark)));
        once && self.nodes.iter().all(|(mark, nodes)| {
            let class = nodes
                .first()
                .and_then(|node| node.get("_type"))
                .and_then(Value::as_str);
            named.contains(*mark)
                || !class.is_some_and(|class| {
                    ["ENTRY", "SECTION", "ITEM"]
                        .into_iter()
                        .any(|written| is_a(class, written))
                })
        })
    }

    /// The node the mark at the uid of `key` names, with those above it.
    fn marked(&self, key: &str) -> Option<&Vec<&'v Value>> {
        match self.document.get(&uid_key(key))? {
            FlatValue::Text(mark) => self.nodes.get(mark.as_str()),
            _ => None,
        }
    }

    /// The nodes `key` may name, the nearest first: the marked node, the
    /// attribute of a node above, or the nodes around a marked node below it,
    /// for an event or an activity, whose uid FLAT does not write.
    fn around(&self, key: &str) -> Vec<&'v Value> {
        if key == self.id {
            return vec![self.root];
        }
        if let Some(nodes) = self.marked(key) {
            return nodes.clone();
        }
        if let Some(value) = self.attribute(key) {
            return vec![value];
        }
        let below_it = self.document.keys().find_map(|held| {
            let node = held.strip_suffix("/_uid")?;
            below(node, key).filter(|rest| !rest.is_empty())?;
            self.marked(node)
        });
        below_it.cloned().unwrap_or_default()
    }

    /// The value of the RM attribute the last segment of `key` names on a
    /// node above it (Simplified Formats `master05`, the class tables).
    fn attribute(&self, key: &str) -> Option<&'v Value> {
        let (above, segment) = key.rsplit_once('/')?;
        let segment = segment.split(':').next()?;
        let (node, row) = self.around(above).into_iter().find_map(|node| {
            let class = node.get("_type")?.as_str()?;
            Some((node, attribute_of_key(class, segment, KeyForm::Step)?))
        })?;
        row.rm_path
            .split('/')
            .try_fold(node, |value, name| value.get(name))
    }

    /// The value the field `field` stands for.
    fn held(&self, field: &Field) -> Held<'v> {
        let in_document = self.document.keys().any(|key| {
            below(key, &field.key)
                .is_some_and(|rest| !is_of_the_element(rest) && !says_why_null(rest))
        });
        let element = element_of(&field.key, self.document)
            .and_then(|key| self.marked(&key)?.first().copied())
            .filter(|node| node.get("_type").and_then(Value::as_str) == Some("ELEMENT"));
        let own = element_of(&field.key, self.document).is_some_and(|key| key == field.key);
        match (element, in_document) {
            (Some(element), true) => match element.get("value") {
                Some(value) => Held::Value(value),
                None => Held::Unknown,
            },
            (Some(element), false) if own && element.get("value").is_some() => Held::Unknown,
            (Some(element), false) if element.get("null_flavour").is_some() => Held::Null,
            (_, false) => Held::Nothing,
            (None, true) => self
                .attribute(&field.key)
                .map_or(Held::Unknown, Held::Value),
        }
    }

    /// Tells `field` what its stored value brings.
    fn describe(&self, field: &mut Field) {
        let value = match self.held(field) {
            Held::Nothing => return,
            Held::Null => {
                field.goes = vec![String::from("null_flavour")];
                return;
            }
            Held::Unknown => None,
            Held::Value(value) => Some(value),
        };
        if value.is_some_and(|value| value.get("magnitude_status").is_some()) {
            field.status = Some(status(&field.key));
        }
        let shown = value.and_then(|value| unshown(&field.rm_type, value));
        match shown {
            Some(goes) if field.shows(self.document) => field.goes = goes,
            _ => {
                field.locked = Some(self.texts(&field.key));
                field.status = None;
            }
        }
    }

    /// What `document` holds of the value of the field `key`, as texts: its
    /// `|value` or its bare value when it writes one, else every part.
    fn texts(&self, key: &str) -> Vec<String> {
        let one = [format!("{key}|value"), key.to_owned()];
        if let Some(value) = one.iter().find_map(|key| self.document.get(key)) {
            let status = self.document.get(&format!("{key}|magnitude_status"));
            return status.into_iter().chain([value]).map(text_of).collect();
        }
        self.document
            .iter()
            .filter(|(held, _)| below(held, key).is_some_and(is_data))
            .map(|(_, value)| text_of(value))
            .collect()
    }
}

/// Adds every marked node of `value` to `nodes`, with those it stands in.
fn gather<'v>(
    value: &'v Value,
    above: &mut Vec<&'v Value>,
    nodes: &mut BTreeMap<&'v str, Vec<&'v Value>>,
) {
    let node = value.get("_type").is_some();
    if node {
        above.push(value);
    }
    if value.get("archetype_node_id").is_some()
        && let Some(mark) = value
            .get("uid")
            .and_then(|uid| uid.get("value"))
            .and_then(Value::as_str)
    {
        nodes.insert(mark, above.iter().rev().copied().collect());
    }
    match value {
        Value::Object(members) => members
            .values()
            .for_each(|below| gather(below, above, nodes)),
        Value::Array(entries) => entries.iter().for_each(|below| gather(below, above, nodes)),
        _ => {}
    }
    if node {
        above.pop();
    }
}

/// The input of the `magnitude_status` of the field `key`.
fn status(key: &str) -> Input {
    Input {
        key: format!("{key}|magnitude_status"),
        suffix: Some(String::from("magnitude_status")),
        kind: WebTemplateInputType::CodedText,
        choices: STATUSES
            .iter()
            .map(|status| Choice {
                value: (*status).to_owned(),
                label: (*status).to_owned(),
                bounds: None,
            })
            .collect(),
        bounds: None,
    }
}

/// The attributes the inputs of a field of the type `rm_type` write, `None`
/// for a type the form does not change once it is stored: a `DV_MULTIMEDIA`,
/// whose media type and size are of the old content, and a party.
fn written(rm_type: &str) -> Option<&'static [&'static str]> {
    Some(match rm_type {
        "DV_CODED_TEXT" => &["value", "defining_code"],
        "DV_ORDINAL" | "DV_SCALE" => &["value", "symbol"],
        "DV_QUANTITY" => &["magnitude", "units"],
        "DV_COUNT" => &["magnitude"],
        "DV_PROPORTION" => &["numerator", "denominator", "type"],
        "DV_IDENTIFIER" => &["id", "type", "issuer", "assigner"],
        "DV_PARSABLE" => &["value", "formalism"],
        "DV_TEXT" | "DV_BOOLEAN" | "DV_DATE" | "DV_DATE_TIME" | "DV_TIME" | "DV_DURATION"
        | "DV_URI" | "DV_EHR_URI" => &["value"],
        _ => return None,
    })
}

/// The attributes of the stored `value` that a field of the type `rm_type`
/// does not show, its `magnitude_status` left out, which it does; `None` when
/// the field cannot carry the value.
fn unshown(rm_type: &str, value: &Value) -> Option<Vec<String>> {
    let shown = written(rm_type)?;
    let class = value.get("_type").and_then(Value::as_str)?;
    // NOTE: RM data types: a DV_CODED_TEXT is a DV_TEXT, and its code has no place in a text field.
    if class != rm_type || !is_a(class, "DATA_VALUE") {
        return None;
    }
    let mut unshown: Vec<String> = value
        .as_object()?
        .keys()
        .filter(|name| {
            !shown.contains(&name.as_str())
                && !matches!(name.as_str(), "_type" | "magnitude_status")
        })
        .cloned()
        .collect();
    let symbol = value.get("symbol").and_then(Value::as_object);
    unshown.extend(symbol.into_iter().flat_map(|symbol| {
        symbol
            .keys()
            .filter(|name| !matches!(name.as_str(), "_type" | "value" | "defining_code"))
            .cloned()
    }));
    let code = [
        value.get("defining_code"),
        value.pointer("/symbol/defining_code"),
    ];
    if code
        .into_iter()
        .flatten()
        .any(|code| code.get("preferred_term").is_some())
    {
        unshown.push(String::from("preferred_term"));
    }
    Some(unshown)
}
