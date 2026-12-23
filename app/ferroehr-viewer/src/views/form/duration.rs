// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A duration as the whole numbers a form asks and as its ISO 8601 text.

use std::collections::BTreeMap;

use openehr_base::v1_3::foundation_types::time::iso8601_duration::Iso8601Duration;
use openehr_base::v1_3::foundation_types::time::iso8601_duration_impl::DurationDesignator;

/// The components of a duration by the suffix of their input, in the order
/// ISO 8601 writes them (Simplified Formats `master04`, "Web Template
/// Metadata").
const COMPONENTS: [(&str, DurationDesignator); 7] = [
    ("year", DurationDesignator::Years),
    ("month", DurationDesignator::Months),
    ("week", DurationDesignator::Weeks),
    ("day", DurationDesignator::Days),
    ("hour", DurationDesignator::Hours),
    ("minute", DurationDesignator::Minutes),
    ("second", DurationDesignator::Seconds),
];

/// The whole numbers of the ISO 8601 duration `text` by input suffix, `None`
/// for one the form's whole-number inputs cannot say: a negative one or one
/// with a fraction.
pub(super) fn duration_components(text: &str) -> Option<BTreeMap<&'static str, u64>> {
    let duration = Iso8601Duration {
        value: text.to_owned(),
    };
    if duration.is_negative()? {
        return None;
    }
    duration
        .parts()?
        .into_iter()
        .map(|part| {
            let (suffix, _) = COMPONENTS
                .iter()
                .find(|(_, designator)| *designator == part.designator)?;
            Some((*suffix, part.text.parse().ok()?))
        })
        .collect()
}

/// The ISO 8601 text of the duration of `components`.
pub(super) fn duration_text(components: &BTreeMap<&str, u64>) -> String {
    let mut text = String::from("P");
    let mut time = false;
    for (suffix, designator) in COMPONENTS {
        let Some(count) = components.get(suffix) else {
            continue;
        };
        if designator.is_time() && !time {
            time = true;
            text.push('T');
        }
        text.push_str(&count.to_string());
        text.push(designator.letter());
    }
    text
}
