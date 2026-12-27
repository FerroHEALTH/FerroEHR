// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The form a template builds, and the FLAT document a filled form writes.
//!
//! The fields are `openehr-sdt`'s `form_fields`: every node of the Web
//! Template that carries inputs, named by the FLAT key of its first
//! occurrence (Simplified Formats `master04`, "Path Construction" and
//! "Instance Indexing"). Each input writes its value under the field's key
//! and its `|suffix`. The form groups the fields by the item of the
//! composition they sit under, which no specification governs: our own
//! design, as the canvas draws one card per archetype.

mod asked;
mod duration;
mod event;
pub(crate) mod kinds;
mod moment;
pub(crate) mod number;
pub mod precision;
pub mod refusal;
pub mod unlisted;

use std::collections::{BTreeMap, BTreeSet};

use openehr_sdt::flat::form::{FormField, form_fields};
use openehr_sdt::flat::webtemplate::model::{
    WebTemplate, WebTemplateCodedValue, WebTemplateInput, WebTemplateInputType, WebTemplateNode,
    WebTemplateRange,
};
use serde::Serialize;

use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::preferences::Locale;
use crate::views::form::duration::{duration_components, duration_text};
use crate::views::form::kinds::{Shared, taken};
use crate::views::form::precision::Precision;
use crate::views::form::refusal::{Refusal, Unwritten};
use crate::views::form::unlisted::Unlisted;

/// The numeric bounds a value keeps to, either end open.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Bounds {
    /// The lowest value.
    pub min: Option<f64>,
    /// The highest value.
    pub max: Option<f64>,
}

impl Bounds {
    /// The numeric bounds of `range`, `None` when neither end is a number.
    fn of(range: Option<&WebTemplateRange>) -> Option<Self> {
        let range = range?;
        let bounds = Self {
            min: match &range.min {
                Some(min) => min.as_f64(),
                None => None,
            },
            max: match &range.max {
                Some(max) => max.as_f64(),
                None => None,
            },
        };
        (bounds.min.is_some() || bounds.max.is_some()).then_some(bounds)
    }
}

/// One value of a coded list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Choice {
    /// The code the value writes.
    pub value: String,
    /// Its label in the template's language.
    pub label: String,
    /// The bounds of a magnitude in this unit, for a unit list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// The decimals the template takes in this unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precision: Option<Precision>,
}

/// One input of a field: what it writes and under which key.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Input {
    /// The FLAT key its value is written under: the field's key, then `|`
    /// and the suffix when it has one.
    pub key: String,
    /// The suffix the value is written under, `None` for the field's bare
    /// value.
    pub suffix: Option<String>,
    /// The kind of value (`master04`, "Web Template Metadata").
    pub kind: WebTemplateInputType,
    /// The coded list, empty for an input of free text or a number.
    pub choices: Vec<Choice>,
    /// The bounds of a number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// The decimals the template takes of a number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precision: Option<Precision>,
}

/// The FLAT suffix the value of a Web Template input is written under.
///
/// NOTE: Simplified Formats `master05`, `DV_QUANTITY`: "`|unit` is a deprecated alias of
/// `|units`", while the Web Template still names the input `unit`.
fn written_suffix(input: &str) -> &str {
    if input == "unit" { "units" } else { input }
}

impl Input {
    fn of(field: &str, input: &WebTemplateInput) -> Self {
        let suffix = input.suffix.as_deref().map(written_suffix);
        let key = match suffix {
            Some(suffix) => format!("{field}|{suffix}"),
            None => field.to_owned(),
        };
        Self {
            key,
            suffix: suffix.map(str::to_owned),
            kind: input.input_type,
            choices: input
                .list
                .iter()
                .map(|choice| Choice {
                    value: choice.value.clone(),
                    label: choice.label.clone().unwrap_or_else(|| choice.value.clone()),
                    bounds: Bounds::of(
                        choice
                            .validation
                            .as_ref()
                            .and_then(|validation| validation.range.as_ref()),
                    ),
                    precision: Precision::of(
                        choice
                            .validation
                            .as_ref()
                            .and_then(|validation| validation.precision.as_ref()),
                    ),
                })
                .collect(),
            precision: Precision::of(
                input
                    .validation
                    .as_ref()
                    .and_then(|validation| validation.precision.as_ref()),
            ),
            bounds: Bounds::of(
                input
                    .validation
                    .as_ref()
                    .and_then(|validation| validation.range.as_ref()),
            ),
        }
    }

    /// The FLAT value `text` gives this input.
    ///
    /// # Errors
    /// Returns the [`Refusal`] of a text that is no value of the input.
    fn value(&self, text: &str) -> Result<FlatValue, Refusal> {
        if !self.choices.is_empty() && !self.choices.iter().any(|choice| choice.value == text) {
            return Err(Refusal::Choice);
        }
        Ok(match self.kind {
            WebTemplateInputType::Boolean => match text {
                "true" => FlatValue::Boolean(true),
                "false" => FlatValue::Boolean(false),
                _ => return Err(Refusal::Boolean),
            },
            WebTemplateInputType::Integer | WebTemplateInputType::Count => {
                FlatValue::Integer(text.parse().map_err(|_not_whole| Refusal::Integer)?)
            }
            WebTemplateInputType::Decimal | WebTemplateInputType::Quantity => {
                match text.parse::<f64>() {
                    Ok(number) if number.is_finite() => FlatValue::Decimal(number),
                    _ => return Err(Refusal::Decimal),
                }
            }
            kind => {
                match kind {
                    WebTemplateInputType::Date => moment::date(text)?,
                    WebTemplateInputType::Time => moment::time(text)?,
                    WebTemplateInputType::Datetime => moment::date_time(text)?,
                    _ => {}
                }
                FlatValue::Text(text.to_owned())
            }
        })
    }
}

/// Why the form does not write a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LockReason {
    /// The inputs cannot say a value of this kind.
    Kind,
    /// The stored value is of another kind than the field.
    OtherKind,
    /// The stored value is not in the template's list, which is open to others.
    Unlisted,
    /// The stored value has a part no input asks, such as the fraction of a
    /// duration.
    Part,
    /// Where the value stands in the stored composition is not certain.
    Place,
    /// The template has the field twice, and a stored value is the first's.
    Twin,
}

/// A field the form does not write.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Locked {
    /// Why.
    pub reason: LockReason,
    /// The stored value as text, none when the version holds none.
    pub texts: Vec<String>,
}

impl std::fmt::Debug for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Locked")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// What clearing a field takes out of the composition, and what stays.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Clearing {
    /// What goes with the value, by RM attribute.
    pub parts: Vec<String>,
    /// The names of the clusters around it, the nearest first, each of which
    /// goes when nothing is left in it.
    pub clusters: Vec<String>,
    /// The name of the entry that stays.
    pub stays: String,
}

impl std::fmt::Debug for Clearing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clearing")
            .field("parts", &self.parts)
            .field("clusters", &self.clusters.len())
            .finish_non_exhaustive()
    }
}

/// One field of the form: a node of the template that carries inputs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    /// The FLAT key of its first occurrence.
    pub key: String,
    /// Its name in the template's language.
    pub label: String,
    /// Whether the template says it occurs at least once.
    pub required: bool,
    /// The RM type of its value.
    pub rm_type: String,
    /// Its inputs, in the template's order.
    pub inputs: Vec<Input>,
    /// The input of the `magnitude_status` a stored value has, which says
    /// that the magnitude is a bound or an estimate (RM `DV_QUANTIFIED`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Input>,
    /// What the version says of the stored value that the form does not
    /// show, by RM attribute: it goes when the value changes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub goes: Vec<String>,
    /// The value and the reason of a field the form does not write.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<Locked>,
    /// The stored value the template does not allow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unlisted: Option<Unlisted>,
    /// The terminology of a stored code the template refuses, which its code
    /// alone does not tell when a listed one is spelled the same.
    #[serde(skip)]
    pub(crate) foreign: Option<String>,
    /// The keys of the fields for the other kinds of value its element may
    /// hold: an element holds one value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_kinds: Vec<String>,
    /// Why a stored value of this field is never read as its own, `None` when
    /// it is: the edit form does not fill such a field.
    #[serde(skip)]
    pub unread: Option<LockReason>,
    /// Whether the stored value cannot be cleared: the template asks for it in
    /// a node that stays, or the reference model asks for the attribute.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mandatory: bool,
    /// What clearing the field takes out, for one with a stored value in an
    /// element of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearing: Option<Clearing>,
}

/// Whether a group has no stored value beside those it shows.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls `skip_serializing_if` with a reference"
)]
fn is_none_more(more: &usize) -> bool {
    *more == 0
}

/// The fields under one item of the composition.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    /// The item's name in the template's language.
    pub name: String,
    /// The archetype it is an instance of, without the `openEHR-EHR-`
    /// prefix, when it is an archetype root.
    pub archetype: Option<String>,
    /// Its fields, in the template's order.
    pub fields: Vec<Field>,
    /// How many stored values of the item the form does not show, such as
    /// those of a second event.
    #[serde(skip_serializing_if = "is_none_more")]
    pub more: usize,
}

/// The form a template builds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Form {
    /// The template's id.
    pub template: String,
    /// The first segment of its FLAT keys.
    #[serde(skip)]
    pub root: String,
    /// The template's language, which the composition is written in.
    pub language: String,
    /// The codes of the care settings a composition of the template may name.
    pub settings: Vec<&'static str>,
    /// The groups of fields, in the template's order.
    pub groups: Vec<Group>,
}

/// The text the form shows of a FLAT value, empty for canonical JSON.
pub(crate) fn text_of(value: &FlatValue) -> String {
    match value {
        FlatValue::Boolean(value) => value.to_string(),
        FlatValue::Integer(value) => value.to_string(),
        FlatValue::Decimal(value) => value.to_string(),
        FlatValue::Text(value) => value.clone(),
        FlatValue::Raw(_) => String::new(),
    }
}

/// The kinds of proportion in the order of their RM codes (RM
/// `PROPORTION_KIND`), as the Web Template names them.
const PROPORTION_KINDS: [&str; 5] = [
    "ratio",
    "unitary",
    "percent",
    "fraction",
    "integer_fraction",
];

/// Whether the inputs of a field of `node` cannot say its value: a scale
/// whose template does not say which number each listed code stands for, a
/// multimedia, since no input asks its media type
/// (RM `DV_MULTIMEDIA.media_type`, 1..1), and a participation of the context,
/// which FLAT names by a key of its own (Simplified Formats `master05`,
/// `EVENT_CONTEXT`).
fn is_unwritable(node: &WebTemplateNode) -> bool {
    if node.aql_path.starts_with("/context/participations") {
        return true;
    }
    let numbered = |number: fn(&WebTemplateCodedValue) -> bool| {
        let mut listed = node.inputs.iter().flat_map(|input| &input.list).peekable();
        listed.peek().is_some() && listed.all(number)
    };
    match node.rm_type.as_str() {
        "DV_ORDINAL" => !numbered(|value| value.ordinal.is_some()),
        "DV_SCALE" => !numbered(|value| value.scale.is_some()),
        "DV_MULTIMEDIA" => true,
        _ => false,
    }
}

/// The input of the kind of a proportion, over the kinds the template allows.
///
/// NOTE: Simplified Formats `master05`, `DV_PROPORTION`: `|type` is required, and the Web Template
/// has inputs for the numerator and the denominator alone.
fn proportion_type(field: &FormField<'_>) -> Option<Input> {
    let choices: Vec<Choice> = (0..)
        .zip(PROPORTION_KINDS)
        .filter(|(_, kind)| {
            field
                .node
                .proportion_types
                .iter()
                .any(|allowed| allowed == kind)
        })
        .map(|(code, kind): (u8, _)| Choice {
            value: code.to_string(),
            label: kind.to_owned(),
            bounds: None,
            precision: None,
        })
        .collect();
    (field.node.rm_type == "DV_PROPORTION").then(|| Input {
        key: format!("{}|type", field.key),
        suffix: Some(String::from("type")),
        kind: WebTemplateInputType::Integer,
        choices,
        bounds: None,
        precision: None,
    })
}

/// What a posted text holds: `None` for none and for a blank one.
pub(crate) fn given(text: Option<&Option<String>>) -> Option<&str> {
    text?
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The name of `node` in the template's default language.
fn label(node: &WebTemplateNode) -> String {
    node.localized_name
        .clone()
        .or_else(|| node.name.clone())
        .unwrap_or_else(|| node.id.clone())
}

impl Field {
    fn of(field: &FormField<'_>) -> Self {
        let mut inputs: Vec<Input> = field
            .node
            .inputs
            .iter()
            .map(|input| Input::of(&field.key, input))
            .chain(proportion_type(field))
            .collect();
        if let Some(terminology) = asked::terminology(field) {
            let other = |input: &Input| input.suffix.as_deref() == Some("other");
            let at = inputs.iter().position(other).unwrap_or(inputs.len());
            inputs.insert(at, terminology);
        }
        let unwritten = is_unwritable(field.node);
        Self {
            key: field.key.clone(),
            label: label(field.node),
            required: field.node.min.is_some_and(|min| min >= 1),
            rm_type: field.node.rm_type.clone(),
            inputs,
            status: None,
            goes: Vec::new(),
            locked: unwritten.then(|| Locked {
                reason: LockReason::Kind,
                texts: Vec::new(),
            }),
            unlisted: None,
            foreign: None,
            other_kinds: Vec::new(),
            unread: None,
            mandatory: false,
            clearing: None,
        }
    }

    /// The key of its first input, which a refusal of the field is drawn at.
    pub(crate) fn first_key(&self) -> &str {
        self.inputs.first().map_or(&self.key, |input| &input.key)
    }

    /// Every input of the field, that of its status among them.
    pub(crate) fn all_inputs(&self) -> impl Iterator<Item = &Input> {
        self.inputs.iter().chain(&self.status)
    }

    /// The text `document` holds for `input` of the field: the datum under
    /// the input's key, or the same fact as the CDR writes it elsewhere.
    ///
    /// NOTE: Simplified Formats `master05`: a `DV_ORDINAL` and a `DV_SCALE` are written with their
    /// `|code`, a `DV_DURATION` and the text of a `DV_PARSABLE` under the bare key, and a `DV_TEXT`
    /// that has mappings under `|value`.
    pub(crate) fn held(&self, input: &Input, document: &FlatDocument) -> Option<String> {
        let text = self.written_text(input, document)?;
        Some(match &self.foreign {
            Some(terminology) if self.is_code(input) && !input.choices.is_empty() => {
                format!("{terminology}::{text}")
            }
            _ => text,
        })
    }

    /// The text `document` holds for `input`, as it is written there.
    fn written_text(&self, input: &Input, document: &FlatDocument) -> Option<String> {
        if let Some(value) = document.get(&input.key) {
            return Some(self.stated_text(input, value, document));
        }
        match (self.rm_type.as_str(), input.suffix.as_deref()) {
            ("DV_ORDINAL" | "DV_SCALE", None) => {
                document.get(&format!("{}|code", self.key)).map(text_of)
            }
            ("DV_TEXT", None) => document.get(&format!("{}|value", self.key)).map(text_of),
            ("DV_PARSABLE", Some("value")) => document.get(&self.key).map(text_of),
            ("DV_DURATION", Some(suffix)) => {
                duration_components(&text_of(document.get(&self.key)?))?
                    .get(suffix)
                    .map(u64::to_string)
            }
            _ => None,
        }
    }

    /// Why the texts of `document` the field's inputs show do not say its
    /// whole value, `None` when they do: a coded one is in the list of its
    /// input, a duration in whole numbers of the components the template asks.
    pub(crate) fn unshown(&self, document: &FlatDocument) -> Option<LockReason> {
        if let Some(locked) = &self.locked {
            return Some(locked.reason);
        }
        let held: Vec<(&Input, String)> = self
            .inputs
            .iter()
            .filter_map(|input| Some((input, self.held(input, document)?)))
            .collect();
        let whole = self.rm_type != "DV_DURATION"
            || document
                .get(&self.key)
                .and_then(|text| duration_components(&text_of(text)))
                .is_some_and(|components| components.len() == held.len());
        if held.is_empty() || !whole {
            return Some(LockReason::Part);
        }
        held.iter()
            .find_map(|(input, text)| input.value(text).err())
            .map(|refusal| match refusal {
                Refusal::Choice => LockReason::Unlisted,
                _ => LockReason::OtherKind,
            })
    }

    /// Writes the posted `values` of the field into `document`; none of its
    /// inputs filled writes nothing.
    ///
    /// NOTE: Simplified Formats `master05`, `DV_ORDINAL` and `DV_SCALE`: the chosen value is named by
    /// its `|code`, where the Web Template's input has no suffix.
    ///
    /// # Errors
    /// Returns [`Unwritten::Value`] for a value its input refuses, for a
    /// number of more decimals than the template takes, and for a blank
    /// input the value is not stored without.
    pub(crate) fn write(
        &self,
        values: &BTreeMap<String, Option<String>>,
        document: &mut FlatDocument,
    ) -> Result<(), Unwritten> {
        let mut components = BTreeMap::new();
        let mut written = false;
        for input in &self.inputs {
            let Some(text) = given(values.get(&input.key)) else {
                continue;
            };
            let refused = |refusal| Unwritten::Value {
                key: input.key.clone(),
                refusal,
            };
            if self.locked.is_some() {
                return Err(refused(Refusal::Locked));
            }
            let value = input.value(text).map_err(refused)?;
            written = true;
            match input.suffix.as_deref() {
                Some(suffix) if self.rm_type == "DV_DURATION" => {
                    let count: u64 = text
                        .parse()
                        .map_err(|_not_a_count| refused(Refusal::Integer))?;
                    components.insert(suffix, count);
                }
                None if matches!(self.rm_type.as_str(), "DV_ORDINAL" | "DV_SCALE") => {
                    document.insert(format!("{}|code", self.key), value);
                }
                _ => {
                    document.insert(input.key.clone(), value);
                }
            }
        }
        if let Some(input) = self.left_out(values).filter(|_| written) {
            return Err(Unwritten::Value {
                key: input.key.clone(),
                refusal: Refusal::Required,
            });
        }
        // NOTE: Simplified Formats `master05`, `DV_DURATION`: the value is one ISO 8601 text under
        // the bare key, where the Web Template asks each component.
        if !components.is_empty() {
            document.insert(
                self.key.clone(),
                FlatValue::Text(duration_text(&components)),
            );
        }
        if let Some(precision) = self.stated(values)? {
            document.insert(self.precision_key(), FlatValue::Integer(precision));
        }
        if let Some(status) = self.status.as_ref().filter(|_| written)
            && let Some(text) = given(values.get(&status.key))
        {
            let value = status.value(text).map_err(|refusal| Unwritten::Value {
                key: status.key.clone(),
                refusal,
            })?;
            document.insert(status.key.clone(), value);
        }
        Ok(())
    }
}

impl Form {
    /// The form `wt` builds.
    #[must_use]
    pub fn of(wt: &WebTemplate) -> Self {
        let fields = form_fields(wt);
        let root = &wt.tree;
        let mut groups: Vec<Group> = Vec::new();
        // NOTE: master04 §"Web Template Metadata": the COMPOSITION's category, language,
        // territory and composer are in context, which the form writes from its context block.
        for item in root.children.iter().filter(|item| {
            !matches!(
                item.aql_path.as_str(),
                "/category" | "/language" | "/territory" | "/composer"
            )
        }) {
            let prefix = format!("{}/{}", root.id, item.flat_segment());
            let under: Vec<Field> = fields
                .iter()
                .filter(|field| {
                    field.key == prefix
                        || field
                            .key
                            .strip_prefix(&prefix)
                            .is_some_and(|rest| rest.starts_with('/'))
                })
                .map(Field::of)
                .collect();
            if !under.is_empty() {
                groups.push(Group {
                    name: label(item),
                    archetype: item
                        .node_id
                        .as_deref()
                        .filter(|id| id.starts_with("openEHR-"))
                        .map(|id| id.strip_prefix("openEHR-EHR-").unwrap_or(id).to_owned()),
                    fields: under,
                    more: 0,
                });
            }
        }
        let mut form = Self {
            template: wt.template_id.clone(),
            root: root.id.clone(),
            language: wt.default_language.clone(),
            settings: event::settings(wt),
            groups,
        };
        let shared = Shared::of(wt);
        let keys: Vec<String> = form.fields().map(|field| field.key.clone()).collect();
        for field in form.groups.iter_mut().flat_map(|group| &mut group.fields) {
            shared.describe(field, &keys);
        }
        for group in &mut form.groups {
            kinds::from_before_to(&mut group.fields);
        }
        form
    }

    /// Every field of the form, in the template's order.
    pub(crate) fn fields(&self) -> impl Iterator<Item = &Field> {
        self.groups.iter().flat_map(|group| &group.fields)
    }

    /// Refuses `values` with a key that is no input of the form.
    pub(crate) fn knows(&self, values: &BTreeMap<String, Option<String>>) -> Result<(), Unwritten> {
        let keys: BTreeSet<&str> = self
            .fields()
            .flat_map(Field::all_inputs)
            .map(|input| input.key.as_str())
            .collect();
        if values.keys().all(|key| keys.contains(key.as_str())) {
            Ok(())
        } else {
            Err(Unwritten::Unknown)
        }
    }

    /// The FLAT document of the posted `values`, by input key, with
    /// `context` beside them; an empty value writes nothing, and a number is
    /// read as `locale` writes it.
    ///
    /// # Errors
    /// Returns [`Unwritten::Unknown`] for a key that is no input of the form
    /// and [`Unwritten::Value`] for a value its input refuses.
    pub fn document(
        &self,
        values: &BTreeMap<String, Option<String>>,
        context: FlatDocument,
        locale: Locale,
    ) -> Result<FlatDocument, Unwritten> {
        self.knows(values)?;
        let values = &number::all_read(self, values, locale)?;
        let is_given = |field: &Field| {
            let mut inputs = field.inputs.iter();
            inputs.any(|input| given(values.get(&input.key)).is_some())
        };
        if let Some(field) = taken(self, is_given, is_given) {
            return Err(Unwritten::whole(field, Refusal::Taken));
        }
        let mut document = context;
        for field in self.fields() {
            field.write(values, &mut document)?;
        }
        Ok(document)
    }
}

#[cfg(test)]
mod tests {
    use openehr_sdt::flat::webtemplate::model::{WebTemplateInput, WebTemplateInputType};

    use super::Input;
    use crate::cdr::compose::FlatValue;
    use crate::views::form::refusal::Refusal;

    fn input(kind: WebTemplateInputType) -> Input {
        Input::of("t/x", &WebTemplateInput::new(kind, Some("magnitude")))
    }

    #[test]
    fn an_input_writes_under_the_key_and_its_suffix() {
        assert_eq!(input(WebTemplateInputType::Decimal).key, "t/x|magnitude");
    }

    #[test]
    fn a_quantity_writes_its_unit_under_units() {
        let unit = WebTemplateInput::new(WebTemplateInputType::CodedText, Some("unit"));
        let input = Input::of("t/x", &unit);
        assert_eq!(input.key, "t/x|units");
        assert_eq!(input.suffix.as_deref(), Some("units"));
    }

    #[test]
    fn each_kind_reads_its_own_value() {
        assert_eq!(
            input(WebTemplateInputType::Decimal).value("37.5"),
            Ok(FlatValue::Decimal(37.5))
        );
        assert_eq!(
            input(WebTemplateInputType::Integer).value("3"),
            Ok(FlatValue::Integer(3))
        );
        assert_eq!(
            input(WebTemplateInputType::Boolean).value("true"),
            Ok(FlatValue::Boolean(true))
        );
        assert_eq!(
            input(WebTemplateInputType::Text).value("a note"),
            Ok(FlatValue::Text(String::from("a note")))
        );
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_refused() {
        assert_eq!(
            input(WebTemplateInputType::Decimal).value("warm"),
            Err(Refusal::Decimal)
        );
        assert_eq!(
            input(WebTemplateInputType::Decimal).value("inf"),
            Err(Refusal::Decimal)
        );
        assert_eq!(
            input(WebTemplateInputType::Integer).value("3.5"),
            Err(Refusal::Integer)
        );
        assert_eq!(
            input(WebTemplateInputType::Boolean).value("yes"),
            Err(Refusal::Boolean)
        );
    }
}
