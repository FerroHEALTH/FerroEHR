// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a template admits as the value of a leaf, for the `opt14` and the `v2_4` front end:
//! the limits of an interval, and what several objects under one attribute admit together.
//!
//! The objects of an attribute of one value are alternatives (AOM 1.4 `c_attribute.adoc`,
//! `children`), so a value is right when it meets one of them.

#![expect(
    clippy::disallowed_types,
    reason = "a Web Template range bound is a JSON value on the wire (ITS-REST Simplified \
              Formats), so serde_json::Value is the subject matter (#1694)"
)]

use serde_json::Value;

use super::constraint::pattern_body;
use super::model::{
    WebTemplateCodedValue, WebTemplateInput, WebTemplateInputType, WebTemplateRange,
    WebTemplateTimes, WebTemplateValidation,
};

/// One end of an interval: its limit, if it has one, and whether the limit is itself a value
/// of the interval (BASE `interval.adoc`).
pub(super) type End<T> = (Option<T>, bool);

/// The range between two ends, `None` when both are open.
pub(super) fn range<T: Into<Value>>(
    (lower, from): End<T>,
    (upper, to): End<T>,
) -> Option<WebTemplateRange> {
    if lower.is_none() && upper.is_none() {
        return None;
    }
    Some(WebTemplateRange {
        min_op: lower
            .is_some()
            .then(|| if from { ">=" } else { ">" }.to_owned()),
        min: lower.map(Into::into),
        max_op: upper
            .is_some()
            .then(|| if to { "<=" } else { "<" }.to_owned()),
        max: upper.map(Into::into),
    })
}

/// The range from the least to the greatest whole number between two ends: a limit that is
/// left out gives way to the next number inside.
pub(super) fn whole_range(
    (lower, from): End<i32>,
    (upper, to): End<i32>,
) -> Option<WebTemplateRange> {
    let lower = lower.map(|limit| limit.saturating_add(i32::from(!from)));
    let upper = upper.map(|limit| limit.saturating_sub(i32::from(!to)));
    range((lower, true), (upper, true))
}

/// The constraints on a date, a time or a duration, of which a value has to meet one; none
/// when one of them holds nothing back.
pub(super) fn any_time(alternatives: Vec<WebTemplateTimes>) -> Vec<WebTemplateTimes> {
    let open = |one: &WebTemplateTimes| one.pattern.is_none() && one.ranges.is_empty();
    if alternatives.iter().any(open) {
        return Vec::new();
    }
    alternatives
}

/// The pattern an input can carry: that of one constraint alone.
pub(super) fn sole_pattern(times: &[WebTemplateTimes]) -> Option<String> {
    match times {
        [only] => only.pattern.clone(),
        _ => None,
    }
}

/// What the inputs of a leaf of `rm_type` do not carry of `times`: those of a duration are its
/// fields and carry no range, and that of a date or a time carries one.
pub(super) fn beside_inputs(
    mut times: Vec<WebTemplateTimes>,
    rm_type: &str,
) -> Vec<WebTemplateTimes> {
    if let [only] = times.as_mut_slice() {
        only.pattern = None;
        if only.ranges.len() <= usize::from(rm_type != "DV_DURATION") {
            return Vec::new();
        }
    }
    times
}

/// What the constraint on a string admits: the texts of `list`, others too when it is `open`,
/// and only what `pattern` matches.
#[derive(Default)]
pub(super) struct Texts {
    pub(super) list: Vec<String>,
    pub(super) open: bool,
    pub(super) pattern: Option<String>,
}

/// A string that is one of `list` or matches one of `patterns`; any string when `free`.
pub(super) fn any_text(list: Vec<String>, patterns: &[&str], free: bool) -> Texts {
    let pattern = match patterns {
        _ if free => None,
        [] => None,
        [only] if list.is_empty() => Some((*only).to_owned()),
        several => {
            let either: Vec<String> = several
                .iter()
                .map(|pattern| pattern_body(pattern).to_owned())
                .chain(list.iter().map(|text| regex::escape(text)))
                .map(|branch| format!("(?:{branch})"))
                .collect();
            Some(either.join("|"))
        }
    };
    Texts {
        open: free || list.is_empty() || pattern.is_some(),
        list,
        pattern,
    }
}

/// The input of a string that `texts` constrains.
pub(super) fn text_input(texts: Texts, suffix: Option<&str>) -> WebTemplateInput {
    let mut input = WebTemplateInput::new(WebTemplateInputType::Text, suffix);
    input.validation = texts.pattern.map(|pattern| WebTemplateValidation {
        pattern: Some(pattern),
        ..Default::default()
    });
    input.list = texts
        .list
        .into_iter()
        .map(|text| WebTemplateCodedValue::new(&text, Some(text.clone())))
        .collect();
    input.list_open = Some(texts.open);
    input
}
