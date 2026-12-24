// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The numbers of a whole form in the notation of the person's language.

use std::collections::BTreeMap;

use openehr_sdt::flat::webtemplate::model::WebTemplateInputType;

use crate::preferences::Locale;
use crate::views::form::refusal::{Refusal, Unwritten};
use crate::views::form::{Field, Form, Input, given};
use crate::views::number::{read, shown};

/// The inputs of `form` that take a decimal number.
fn inputs(form: &Form) -> impl Iterator<Item = &Input> {
    form.fields().flat_map(Field::all_inputs).filter(|input| {
        let kind = &input.kind;
        input.choices.is_empty()
            && matches!(
                kind,
                WebTemplateInputType::Decimal | WebTemplateInputType::Quantity
            )
    })
}

/// The posted `values` of `form` with each number in the notation of JSON.
///
/// # Errors
/// Returns [`Unwritten::Value`] for a number the language does not write so.
pub(crate) fn all_read(
    form: &Form,
    values: &BTreeMap<String, Option<String>>,
    locale: Locale,
) -> Result<BTreeMap<String, Option<String>>, Unwritten> {
    let mut numbers = values.clone();
    for input in inputs(form) {
        let Some(text) = given(values.get(&input.key)) else {
            continue;
        };
        let number = read(text, locale).ok_or_else(|| Unwritten::Value {
            key: input.key.clone(),
            refusal: Refusal::Decimal,
        })?;
        numbers.insert(input.key.clone(), Some(number));
    }
    Ok(numbers)
}

/// The texts `filled` of the inputs of `form` with each number as the
/// language writes it.
pub(crate) fn all_shown(
    form: &Form,
    mut filled: BTreeMap<String, String>,
    locale: Locale,
) -> BTreeMap<String, String> {
    for input in inputs(form) {
        if let Some(text) = filled.get_mut(&input.key) {
            *text = shown(text, locale);
        }
    }
    filled
}
