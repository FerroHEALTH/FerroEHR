// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parts a value is not stored without (Simplified Formats `master05`),
//! which a field asks a person for.

use std::collections::BTreeMap;

use openehr_sdt::flat::form::FormField;
use openehr_sdt::flat::webtemplate::model::{WebTemplateInput, WebTemplateInputType};

use crate::views::form::{Field, Input, given};

/// The input of the terminology of a code that is typed, `None` where the
/// template lists the codes or names their terminology.
///
/// NOTE: Simplified Formats `master05`, `DV_CODED_TEXT`: `|terminology` is required for an external
/// terminology, and the Web Template has inputs for the code and the text alone.
pub(super) fn terminology(field: &FormField<'_>) -> Option<Input> {
    let is_typed = |input: &WebTemplateInput| {
        input.suffix.as_deref() == Some("code")
            && input.list.is_empty()
            && input.terminology.is_none()
    };
    let asks = field.node.rm_type == "DV_CODED_TEXT" && field.node.inputs.iter().any(is_typed);
    asks.then(|| Input {
        key: format!("{}|terminology", field.key),
        suffix: Some(String::from("terminology")),
        kind: WebTemplateInputType::Text,
        choices: Vec::new(),
        bounds: None,
        precision: None,
    })
}

impl Field {
    /// The input `values` leave blank and the value of the field is not
    /// stored without, `None` when they have each part it needs.
    ///
    /// NOTE: Simplified Formats `master05`: a typed code needs its `|value` and `|terminology`, and a
    /// `DV_PARSABLE` its `|formalism`; RM `DV_IDENTIFIER.id` and
    /// `DV_QUANTITY.units` are 1..1.
    pub(super) fn left_out(&self, values: &BTreeMap<String, Option<String>>) -> Option<&Input> {
        let asked = |suffix: &str| {
            let mut inputs = self.inputs.iter();
            inputs.find(|input| input.suffix.as_deref() == Some(suffix))
        };
        let is_given =
            |input: Option<&Input>| input.is_some_and(|i| given(values.get(&i.key)).is_some());
        let needed: &[&str] = match self.rm_type.as_str() {
            // `|other` is the free text in place of a code.
            "DV_CODED_TEXT"
                if asked("code").is_some_and(|code| code.choices.is_empty())
                    && !is_given(asked("other")) =>
            {
                &["code", "value", "terminology"]
            }
            "DV_PARSABLE" => &["value", "formalism"],
            "DV_IDENTIFIER" => &["id"],
            "DV_QUANTITY" => &["units"],
            _ => &[],
        };
        needed
            .iter()
            .filter_map(|suffix| asked(suffix))
            .find(|input| !is_given(Some(input)))
    }
}
