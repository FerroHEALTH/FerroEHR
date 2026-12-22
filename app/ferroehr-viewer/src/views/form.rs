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

use std::collections::BTreeMap;

use openehr_sdt::flat::form::{FormField, form_fields};
use openehr_sdt::flat::webtemplate::model::{
    WebTemplate, WebTemplateInput, WebTemplateInputType, WebTemplateNode, WebTemplateRange,
};
use serde::Serialize;

use crate::cdr::compose::{FlatDocument, FlatValue};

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
                })
                .collect(),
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
            _ => FlatValue::Text(text.to_owned()),
        })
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
}

/// The form a template builds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Form {
    /// The template's id.
    pub template: String,
    /// The template's language, which the composition is written in.
    pub language: String,
    /// The groups of fields, in the template's order.
    pub groups: Vec<Group>,
}

/// Why a posted value is no value of its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// A value outside the input's coded list.
    #[error("not a value of the list")]
    Choice,
    /// A boolean input's value other than `true` or `false`.
    #[error("not a boolean")]
    Boolean,
    /// A whole-number input's value that is no whole number.
    #[error("not a whole number")]
    Integer,
    /// A decimal input's value that is no finite number.
    #[error("not a number")]
    Decimal,
}

impl Refusal {
    /// The code the form names the refusal by.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Choice => "choice",
            Self::Boolean => "boolean",
            Self::Integer => "integer",
            Self::Decimal => "decimal",
        }
    }
}

/// What a posted form holds that gives no FLAT document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unwritten {
    /// A key that is no input of the form.
    Unknown,
    /// The value of the input `key` is refused.
    Value {
        /// The input's FLAT key.
        key: String,
        /// Why.
        refusal: Refusal,
    },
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
        Self {
            key: field.key.clone(),
            label: label(field.node),
            required: field.node.min.is_some_and(|min| min >= 1),
            rm_type: field.node.rm_type.clone(),
            inputs: field
                .node
                .inputs
                .iter()
                .map(|input| Input::of(&field.key, input))
                .collect(),
        }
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
                });
            }
        }
        Self {
            template: wt.template_id.clone(),
            language: wt.default_language.clone(),
            groups,
        }
    }

    /// Every input of the form, by its FLAT key.
    fn inputs(&self) -> BTreeMap<&str, &Input> {
        self.groups
            .iter()
            .flat_map(|group| &group.fields)
            .flat_map(|field| &field.inputs)
            .map(|input| (input.key.as_str(), input))
            .collect()
    }

    /// The FLAT document of the posted `values`, by input key, with
    /// `context` beside them; an empty value writes nothing.
    ///
    /// # Errors
    /// Returns [`Unwritten::Unknown`] for a key that is no input of the form
    /// and [`Unwritten::Value`] for a value its input refuses.
    pub fn document(
        &self,
        values: &BTreeMap<String, Option<String>>,
        context: FlatDocument,
    ) -> Result<FlatDocument, Unwritten> {
        let inputs = self.inputs();
        let mut document = context;
        for (key, text) in values {
            let input = inputs.get(key.as_str()).ok_or(Unwritten::Unknown)?;
            let Some(text) = text
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
            else {
                continue;
            };
            let value = input.value(text).map_err(|refusal| Unwritten::Value {
                key: key.clone(),
                refusal,
            })?;
            document.insert(key.clone(), value);
        }
        Ok(document)
    }

    /// The text each input of the form holds in `document`, by its FLAT key:
    /// the form of a version, filled.
    #[must_use]
    pub fn filled(&self, document: &FlatDocument) -> BTreeMap<String, String> {
        self.inputs()
            .into_keys()
            .filter_map(|key| {
                let text = match document.get(key)? {
                    FlatValue::Boolean(value) => value.to_string(),
                    FlatValue::Integer(value) => value.to_string(),
                    FlatValue::Decimal(value) => value.to_string(),
                    FlatValue::Text(value) => value.clone(),
                };
                Some((key.to_owned(), text))
            })
            .collect()
    }

    /// The FLAT document of a new version of `version`: every key of a field
    /// of the form gives way to the posted `values`, and every other key of
    /// `version` stays.
    ///
    /// # Errors
    /// Returns [`Unwritten::Unknown`] for a key that is no input of the form
    /// and [`Unwritten::Value`] for a value its input refuses.
    pub fn amended(
        &self,
        values: &BTreeMap<String, Option<String>>,
        mut version: FlatDocument,
    ) -> Result<FlatDocument, Unwritten> {
        let fields: Vec<&str> = self
            .groups
            .iter()
            .flat_map(|group| &group.fields)
            .map(|field| field.key.as_str())
            .collect();
        version.retain(|key, _| {
            !fields.iter().any(|field| {
                key.strip_prefix(field)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('|'))
            })
        });
        self.document(values, version)
    }
}

#[cfg(test)]
mod tests {
    use openehr_sdt::flat::webtemplate::model::{WebTemplateInput, WebTemplateInputType};

    use super::{Input, Refusal};
    use crate::cdr::compose::FlatValue;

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
