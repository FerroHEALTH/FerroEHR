// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number as the person's language writes it, and as FLAT does.
//!
//! No specification governs how a page reads a typed number: our own design.
//! A number is digits with at most one decimal mark, the one of the language
//! (Unicode CLDR, `decimal`). Anything else is refused and never guessed: a
//! mark of thousands, the mark of another language, an exponent.

use std::collections::BTreeMap;

use openehr_sdt::flat::webtemplate::model::WebTemplateInputType;

use crate::preferences::Locale;
use crate::views::form::{Field, Form, Input, Refusal, Unwritten, given};

/// The sign between the whole part of a number and the rest.
const fn mark(locale: Locale) -> char {
    match locale {
        Locale::En => '.',
        Locale::Nl => ',',
    }
}

/// The number `text` in the notation of JSON, `None` for one the language
/// does not write so.
fn read(text: &str, locale: Locale) -> Option<String> {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, rest) = digits
        .split_once(mark(locale))
        .map_or((digits, None), |(whole, rest)| (whole, Some(rest)));
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    (is_number(whole) && rest.is_none_or(is_number)).then(|| text.replace(mark(locale), "."))
}

/// The number `text`, in the notation of JSON, as the language writes it.
pub(crate) fn shown(text: &str, locale: Locale) -> String {
    text.replace('.', mark(locale).encode_utf8(&mut [0; 4]))
}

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

#[cfg(test)]
mod tests {
    use super::{read, shown};
    use crate::preferences::Locale::{En, Nl};

    #[test]
    fn a_language_reads_the_numbers_it_writes() {
        for (text, locale, number) in [
            ("38,4", Nl, "38.4"),
            ("38.4", En, "38.4"),
            (" -0,5 ", Nl, "-0.5"),
            ("1,234", Nl, "1.234"),
            ("1234", Nl, "1234"),
        ] {
            assert_eq!(read(text, locale).as_deref(), Some(number), "{text}");
            assert_eq!(shown(number, locale), text.trim());
        }
    }

    #[test]
    fn a_number_of_another_notation_is_refused() {
        for (text, locale) in [
            ("38.4", Nl),
            ("1.234", Nl),
            ("1.234,5", Nl),
            ("38,4", En),
            ("1,234", En),
            ("1 234", En),
            ("38,", Nl),
            (",5", Nl),
            ("1,2,3", Nl),
            ("1e2", En),
            ("+3", En),
            ("-", En),
            ("", En),
            ("inf", En),
            ("\u{663}\u{668}", En),
        ] {
            assert_eq!(read(text, locale), None, "{text}");
        }
    }
}
