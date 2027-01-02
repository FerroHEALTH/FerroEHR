// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The example value of a `DV_DATE`, `DV_TIME` or `DV_DATE_TIME` leaf.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use serde_json::Value;

use crate::flat::validation::order::temporal_in_range;
use crate::flat::validation::temporal::{canonical_pattern, split_date_time};
use crate::flat::webtemplate::model::WebTemplateNode;

/// A deterministic temporal example honouring the leaf's pattern (`XX` parts omitted, a number
/// as it stands, `Z` for each zone) and `timezone_validity` (`1003` drops the designator).
pub(super) fn example_temporal(node: &WebTemplateNode, rm: &str) -> String {
    let pattern = node
        .inputs
        .first()
        .and_then(|i| i.validation.as_ref())
        .and_then(|v| v.pattern.as_ref())
        .or_else(|| node.times.first()?.pattern.as_ref())
        .map(|p| canonical_pattern(p));
    let (pat_date, pat_time, _) = split_date_time(pattern.as_deref().unwrap_or_default());
    let tz = if node.tz_validity == Some(1003) {
        ""
    } else {
        "Z"
    };
    let date = temporal_segments(pat_date, date_segments(pat_date), '-');
    let value = match rm {
        "DV_DATE" => date,
        "DV_TIME" => format!("{}{tz}", temporal_segments(pat_time, TIME_SEGMENTS, ':')),
        // DV_DATE_TIME: a time part prohibited outright (pattern `…TXX:…`)
        // truncates to the date.
        _ if pat_time.starts_with("XX") => date,
        _ => format!(
            "{date}T{}{tz}",
            temporal_segments(pat_time, TIME_SEGMENTS, ':')
        ),
    };
    // NOTE: AOM 1.4 `C_DATE_TIME.range`: outside the template's range, the example takes
    // its included lower bound, else its included upper bound.
    let range = node
        .inputs
        .first()
        .and_then(|i| i.validation.as_ref())
        .and_then(|v| v.range.as_ref())
        .or_else(|| node.times.first()?.ranges.first());
    match range {
        Some(r) if !temporal_in_range(rm, &value, r) => {
            [(&r.min, &r.min_op, ">"), (&r.max, &r.max_op, "<")]
                .into_iter()
                .find_map(|(b, op, open)| {
                    b.as_ref()
                        .and_then(Value::as_str)
                        .filter(|_| op.as_deref() != Some(open))
                })
                .map_or(value, str::to_owned)
        }
        _ => value,
    }
}

/// The example date's segments, coarsest first: a day that the pattern gives as a number exists
/// in the year and month beside it.
fn date_segments(pattern: &str) -> [&'static str; 3] {
    match pattern.rsplit('-').next() {
        Some("29") => ["2024", "02", "03"],
        Some("30" | "31") => ["2022", "01", "03"],
        _ => ["2022", "02", "03"],
    }
}

/// The example time's segments, coarsest first.
const TIME_SEGMENTS: [&str; 3] = ["04", "05", "06"];

/// Renders one temporal half up to the first segment the pattern marks `XX`,
/// since ISO 8601 partial precision truncates right to left. A number in the
/// pattern is the value's own.
fn temporal_segments(pattern: &str, full: [&str; 3], separator: char) -> String {
    let mut segments = pattern.splitn(3, separator);
    let mut out = String::new();
    for (i, part) in full.into_iter().enumerate() {
        let segment = segments.next().unwrap_or_default();
        if i > 0 {
            if segment == "XX" {
                break;
            }
            out.push(separator);
        }
        let given = !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit());
        out.push_str(if given { segment } else { part });
    }
    out
}
