// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How many decimals a typed number states (RM 1.2.0 `DV_QUANTITY.precision`
//! and `DV_PROPORTION.precision`).
//!
//! "5.0" states one decimal, and the stored value says so. "5" states none
//! and does not say that the value is a whole number, so it writes no
//! precision, unless the template takes whole numbers alone. More decimals
//! than the template takes are refused. Fewer than it asks write no
//! precision, since zeros nobody typed would state a measurement nobody made;
//! an absent one violates no constraint (RM 0..1). A proportion has one
//! precision for its two numbers, so it states one where both have the same
//! decimals; the denominator of a percentage and of a unitary proportion is
//! fixed and states nothing (RM `DV_PROPORTION`, `Percent_validity` and
//! `Unitary_validity`). No specification says what a constraint on the
//! precision asks of a typed text: our own design.

use std::collections::BTreeMap;

use openehr_sdt::flat::webtemplate::model::WebTemplateRange;
use serde::Serialize;

use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::views::form::refusal::{Refusal, Unwritten};
use crate::views::form::{Field, Input, given, text_of};

/// The most decimals a stored precision adds to a text: what an `f64` tells
/// apart.
const MOST: i64 = 17;

/// The decimals a template takes, either end open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Precision {
    /// The fewest.
    pub min: Option<i64>,
    /// The most.
    pub max: Option<i64>,
}

impl Precision {
    /// The decimals `range` takes, `None` for any number of them.
    ///
    /// NOTE: openEHR Archetype Profile 1.0.2 §5.4.3, `C_QUANTITY_ITEM.precision`: "A value of -1
    /// means that precision is unconstrained."
    pub(super) fn of(range: Option<&WebTemplateRange>) -> Option<Self> {
        let range = range?;
        let min = match &range.min {
            Some(min) => min.as_i64().filter(|min| *min >= 0),
            None => None,
        };
        let max = match &range.max {
            Some(max) => max.as_i64().filter(|max| *max >= 0),
            None => None,
        };
        (min.is_some() || max.is_some()).then_some(Self { min, max })
    }
}

/// How many decimals `number`, in the notation of JSON, has.
fn decimals(number: &str) -> i64 {
    let after = number.split_once('.').map_or(0, |(_, after)| after.len());
    i64::try_from(after).unwrap_or(i64::MAX)
}

/// `number` with zeros up to `precision` decimals.
fn padded(number: &str, precision: i64) -> String {
    if precision > MOST {
        return number.to_owned();
    }
    let zeros = usize::try_from(precision.saturating_sub(decimals(number))).unwrap_or(0);
    let mark = if zeros > 0 && !number.contains('.') {
        "."
    } else {
        ""
    };
    format!("{number}{mark}{}", "0".repeat(zeros))
}

/// Whether `input` takes a number whose decimals the value's precision counts,
/// in a value whose `|type` is `kind`: 1 is a unitary proportion and 2 a
/// percentage (RM `PROPORTION_KIND`).
fn is_stated(input: &Input, kind: Option<&str>) -> bool {
    match input.suffix.as_deref() {
        Some("magnitude" | "numerator") => true,
        Some("denominator") => !matches!(kind, Some("1" | "2")),
        _ => false,
    }
}

impl Field {
    /// Whether the value has a `precision`.
    fn has_precision(&self) -> bool {
        matches!(self.rm_type.as_str(), "DV_QUANTITY" | "DV_PROPORTION")
    }

    /// The key of the kind of a proportion.
    fn kind_key(&self) -> String {
        format!("{}|type", self.key)
    }

    /// The key its precision is written under (Simplified Formats `master05`).
    pub(super) fn precision_key(&self) -> String {
        format!("{}|precision", self.key)
    }

    /// The text of `value`, the datum of `input`, with the decimals `document`
    /// says it was stated in.
    pub(super) fn stated_text(
        &self,
        input: &Input,
        value: &FlatValue,
        document: &FlatDocument,
    ) -> String {
        let text = text_of(value);
        let kind = document.get(&self.kind_key()).map(text_of);
        match document.get(&self.precision_key()) {
            Some(FlatValue::Integer(precision))
                if self.has_precision() && is_stated(input, kind.as_deref()) =>
            {
                padded(&text, *precision)
            }
            _ => text,
        }
    }

    /// The precision the numbers of `values` state, `None` when they state
    /// none.
    ///
    /// # Errors
    /// Returns [`Refusal::Precision`] at a number of more decimals than the
    /// template takes in its unit.
    pub(super) fn stated(
        &self,
        values: &BTreeMap<String, Option<String>>,
    ) -> Result<Option<i64>, Unwritten> {
        if !self.has_precision() {
            return Ok(None);
        }
        let kind = given(values.get(&self.kind_key()));
        let numbers: Vec<(&Input, i64)> = self
            .inputs
            .iter()
            .filter(|input| is_stated(input, kind))
            .filter_map(|input| Some((input, decimals(given(values.get(&input.key))?))))
            .collect();
        let Some((input, stated)) = numbers.iter().copied().max_by_key(|(_, typed)| *typed) else {
            return Ok(None);
        };
        let taken = self.taken_decimals(values);
        if taken
            .and_then(|taken| taken.max)
            .is_some_and(|max| stated > max)
        {
            return Err(Unwritten::Value {
                key: input.key.clone(),
                refusal: Refusal::Precision,
            });
        }
        if numbers.iter().any(|(_, typed)| *typed != stated) {
            return Ok(None);
        }
        let is_whole = taken.is_some_and(|taken| taken.max == Some(0));
        let is_short = taken
            .and_then(|taken| taken.min)
            .is_some_and(|min| stated < min);
        Ok((is_whole || (stated > 0 && !is_short)).then_some(stated))
    }

    /// The decimals the template takes of `values`: those of the unit chosen,
    /// or of the number itself.
    fn taken_decimals(&self, values: &BTreeMap<String, Option<String>>) -> Option<Precision> {
        let of_the_unit = self.inputs.iter().find_map(|input| {
            let chosen = given(values.get(&input.key))?;
            let choice = input.choices.iter().find(|choice| choice.value == chosen)?;
            choice.precision
        });
        of_the_unit.or_else(|| self.inputs.iter().find_map(|input| input.precision))
    }

    /// Whether the texts the inputs show of `document` state the precision it
    /// holds, so a value typed like them keeps it.
    pub(crate) fn shows_precision(&self, document: &FlatDocument) -> bool {
        let values = self
            .inputs
            .iter()
            .map(|input| (input.key.clone(), self.held(input, document)))
            .collect();
        match (self.stated(&values), document.get(&self.precision_key())) {
            (Ok(Some(stated)), Some(FlatValue::Integer(held))) => stated == *held,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use openehr_sdt::flat::webtemplate::model::WebTemplateRange;

    use super::{Precision, decimals, padded};

    /// The range from `min` to `max`.
    fn range(min: i64, max: i64) -> WebTemplateRange {
        WebTemplateRange {
            min_op: Some(String::from(">=")),
            min: Some(min.into()),
            max_op: Some(String::from("<=")),
            max: Some(max.into()),
        }
    }

    #[test]
    fn a_text_states_the_decimals_it_has() {
        assert_eq!(decimals("5"), 0);
        assert_eq!(decimals("5.0"), 1);
        assert_eq!(decimals("-7.50"), 2);
    }

    #[test]
    fn a_stored_number_is_shown_with_the_decimals_it_was_stated_in() {
        assert_eq!(padded("5", 1), "5.0");
        assert_eq!(padded("7.5", 2), "7.50");
        assert_eq!(padded("96", 0), "96");
        assert_eq!(padded("37.25", 1), "37.25");
        assert_eq!(padded("1.5", -1), "1.5");
        assert_eq!(padded("1.5", 4000), "1.5");
    }

    #[test]
    fn minus_one_is_no_limit() {
        assert_eq!(Precision::of(Some(&range(-1, -1))), None);
        assert_eq!(
            Precision::of(Some(&range(1, 1))),
            Some(Precision {
                min: Some(1),
                max: Some(1)
            })
        );
        assert_eq!(Precision::of(None), None);
    }
}
