// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Leaf domain-constraint validation: the AOM 1.4 `C_DV_*` and `C_PRIMITIVE`
//! leaf checks (`master04-constraint_model_package.adoc`), approximated from the
//! WebTemplate `inputs`. Value well-formedness stays with the RM-invariant pass.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::cmp::Ordering;
use std::collections::BTreeSet;

use openehr_base::v1_3::base_types::definitions::definitions_impl::LOCAL_TERMINOLOGY_ID;
use openehr_base::v1_3::foundation_types::time::iso8601_duration::Iso8601Duration;
use openehr_term::code_identity::same_code;
use serde_json::Value;

use super::unchecked::{Standing, same_terminology, standing};
use super::{ValidationKind, Validator};
use crate::flat::instance::Instance;
use crate::flat::webtemplate::constraint::pattern_matches;
use crate::flat::webtemplate::duration_allowed_fields;
use crate::flat::webtemplate::model::{
    WebTemplateCodedValue, WebTemplateInput, WebTemplateInputType, WebTemplateNode,
    WebTemplateRange,
};

pub(super) fn check_inputs<'i, I: Instance<'i>>(
    v: &mut Validator,
    instance: I,
    wt: &WebTemplateNode,
) {
    let rm = wt.rm_type.split('<').next().unwrap_or(&wt.rm_type);
    match rm {
        "DV_CODED_TEXT" => check_coded_text(v, instance, wt),
        // RM `data_types` §DV_STATE: the state's code sits on its `value`.
        "DV_STATE" => {
            if let Some(value) = instance.attr("value") {
                check_coded_text(v, value, wt);
            }
        }
        "CODE_PHRASE" => check_code_phrase(v, instance, wt),
        "DV_ORDINAL" | "DV_SCALE" => check_ordinal(v, instance, wt),
        "DV_QUANTITY" => check_quantity(v, instance, wt),
        "DV_COUNT" => check_count(v, instance, wt),
        "DV_PROPORTION" => check_proportion(v, instance, wt),
        "DV_TEXT" | "DV_URI" | "DV_EHR_URI" => check_text(v, instance, wt),
        "DV_BOOLEAN" => check_boolean(v, instance, wt),
        "DV_IDENTIFIER" => {
            check_string_parts(v, instance, wt, &["id", "type", "issuer", "assigner"]);
        }
        // NOTE: AOM 1.4 §`C_STRING`; master17.6 `CONT-DV_PARSABLE-validate_value_formalism`.
        "DV_PARSABLE" => check_string_parts(v, instance, wt, &["value", "formalism"]),
        "DV_DATE" | "DV_TIME" | "DV_DATE_TIME" => check_temporal(v, instance, wt),
        "DV_DURATION" => check_duration(v, instance, wt),
        _ => {}
    }
    // Constraints captured outside the `inputs` mapping (builder
    // `capture_leaf_constraints`): C_INTEGER/C_REAL lists on numeric data and
    // C_CODE_PHRASE lists on coded attributes (e.g. DV_MULTIMEDIA.media_type).
    check_numeric_lists(v, instance, wt);
    check_numeric_ranges(v, instance, wt);
    check_code_lists(v, instance, wt);
}

/// `C_INTEGER`/`C_REAL` ranges the `inputs` do not carry (`DV_MULTIMEDIA.size`;
/// an ADL 2 union of ranges, AOM2 `master04.5` §C_ORDERED).
fn check_numeric_ranges<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let attrs: BTreeSet<&str> = wt.numeric_ranges.iter().map(|(a, _)| a.as_str()).collect();
    for attr in attrs {
        let Some(value) = instance.attr(attr).and_then(Instance::as_f64) else {
            continue;
        };
        let ranges = || {
            let of_attr = wt.numeric_ranges.iter().filter(|(a, _)| a == attr);
            of_attr.map(|(_, range)| range)
        };
        if !ranges().any(|range| in_range(value, range)) {
            outside(v, wt, &format!("{attr} {value}"), ranges());
        }
    }
}

/// Reports that `what` is in none of `ranges`, and names them.
fn outside<'a>(
    v: &mut Validator,
    wt: &WebTemplateNode,
    what: &str,
    ranges: impl IntoIterator<Item = &'a WebTemplateRange>,
) {
    let shown: Vec<String> = ranges.into_iter().map(shown).collect();
    v.push(
        &wt.aql_path,
        format!(
            "{what} is outside the constrained range: {}",
            shown.join(" or ")
        ),
        ValidationKind::RangeError,
    );
}

/// A range as a refusal names it, such as `>= 0 and < 1000`.
fn shown(range: &WebTemplateRange) -> String {
    let limit = |op: &Option<String>, bound: &Option<Value>| {
        let bound = bound.as_ref()?;
        let text = bound
            .as_str()
            .map_or_else(|| bound.to_string(), str::to_owned);
        Some(format!("{} {text}", op.as_deref().unwrap_or_default()))
    };
    let limits = [
        limit(&range.min_op, &range.min),
        limit(&range.max_op, &range.max),
    ];
    limits
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" and ")
}

/// The texts of a closed list as a refusal names them.
fn listed(input: &WebTemplateInput) -> String {
    let texts: Vec<&str> = input.list.iter().map(|cv| cv.value.as_str()).collect();
    texts.join(", ")
}

/// `C_INTEGER.list` / `C_REAL.list` membership on the leaf's numeric data
/// (AOM 1.4 `master04-constraint_model_package.adoc` §`C_INTEGER/§C_REAL)`: the
/// instance datum must be one of the enumerated values.
fn check_numeric_lists<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    for (attr, list) in &wt.numeric_lists {
        let Some(value) = instance.attr(attr).and_then(Instance::as_f64) else {
            continue;
        };
        if !list.iter().any(|allowed| (allowed - value).abs() < 1e-9) {
            v.push(
                &wt.aql_path,
                format!("{attr} {value} is not in the constrained value list {list:?}"),
                ValidationKind::CodedValue,
            );
        }
    }
}

/// The `C_CODE_PHRASE` of a coded RM attribute the `inputs` do not model: its
/// terminology, then its code list (AOM 1.4 §`C_CODE_PHRASE`).
fn check_code_lists<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    for cl in &wt.code_lists {
        let Some(cp) = instance.attr(&cl.attr) else {
            continue;
        };
        let code = cp.str_at("code_string");
        let term = cp
            .attr("terminology_id")
            .and_then(|t| t.attr("value"))
            .and_then(Instance::as_str);
        let Some(code) = code else { continue };
        if let (Some(named), Some(term)) = (&cl.terminology, term)
            && !v.is_of(&wt.aql_path, std::slice::from_ref(named), (code, term))
        {
            continue;
        }
        if terminology_matches(cl.terminology.as_deref(), term)
            && !cl.codes.is_empty()
            && !cl.codes.iter().any(|c| same_code(term, c, code))
        {
            v.push(
                &wt.aql_path,
                format!(
                    "{} code '{code}' is not in the constrained code list",
                    cl.attr
                ),
                ValidationKind::CodedValue,
            );
        }
    }
}

/// Whether an instance code's terminology matches the constraint's terminology
/// (`None` on the constraint side means the archetype-`local` terminology).
pub(super) fn terminology_matches(constraint: Option<&str>, instance: Option<&str>) -> bool {
    match constraint {
        None | Some(LOCAL_TERMINOLOGY_ID | "") => {
            matches!(instance, None | Some(LOCAL_TERMINOLOGY_ID | ""))
        }
        Some(t) => instance.is_some_and(|i| same_terminology(t, i)),
    }
}

// ── coded text / code phrase / ordinal ─────────────────────────────────────────

fn check_coded_text<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    if let (Some(input), Some(value)) = (&wt.string_constraint, instance.str_at("value")) {
        check_string_constraints(v, wt, input, value);
    }
    let Some(code_input) = input_with_suffix(wt, "code") else {
        return;
    };
    let code = instance
        .attr("defining_code")
        .and_then(|c| c.attr("code_string"))
        .and_then(Instance::as_str);
    let terminology = instance
        .attr("defining_code")
        .and_then(|c| c.attr("terminology_id"))
        .and_then(|t| t.attr("value"))
        .and_then(Instance::as_str);
    check_code_membership(
        v,
        &wt.aql_path,
        wt.coded_terminologies.as_deref(),
        code_input,
        (code, terminology),
    );
}

fn check_code_phrase<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(code_input) = input_with_suffix(wt, "code").or_else(|| wt.inputs.first()) else {
        return;
    };
    let code = instance.str_at("code_string");
    let terminology = instance
        .attr("terminology_id")
        .and_then(|t| t.attr("value"))
        .and_then(Instance::as_str);
    check_code_membership(
        v,
        &wt.aql_path,
        wt.coded_terminologies.as_deref(),
        code_input,
        (code, terminology),
    );
}

/// `DV_ORDINAL` / `DV_SCALE` against a `C_DV_ORDINAL` / `C_DV_SCALE` list.
///
/// The instance's (symbol, value) pair must match one entry
/// (`org.openehr.am.aom14.ordinal.adoc` §ORDINAL; `AOM2/master04.3` §Tuple
/// Constraints: "as pairs not just as allowable alternatives").
fn check_ordinal<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(input) = wt.inputs.first() else {
        return;
    };
    if input.list.is_empty() || input.list_open == Some(true) {
        return;
    }
    let Some((terminology, code)) = symbol_code(instance) else {
        return;
    };

    // Entries whose symbol is the instance's code phrase: the terminology and
    // the code together (RM `data_types` §CODE_PHRASE), so `external::at0003`
    // is no member of a list of `local::` codes.
    let same_symbol: Vec<&WebTemplateCodedValue> = input
        .list
        .iter()
        .filter(|cv| same_code(terminology, &cv.value, code))
        .filter(|cv| {
            let listed = cv.terminology.as_deref().or(input.terminology.as_deref());
            terminology_matches(listed, terminology)
        })
        .collect();
    if same_symbol.is_empty() {
        let named = listed_terminologies(input);
        if let Some(terminology) = terminology
            && standing(named.iter().map(String::as_str), terminology) == Standing::Unknown
        {
            v.unjudged(&wt.aql_path, &named, (code, terminology));
            return;
        }
        let shown = terminology.map_or_else(|| code.to_owned(), |t| format!("{t}::{code}"));
        v.push(
            &wt.aql_path,
            format!("ordinal symbol '{shown}' is not in the constrained value set"),
            ValidationKind::CodedValue,
        );
        return;
    }
    // A DV_SCALE constrained without the ITS-XML `C_DV_SCALE` extension names only
    // `symbol` codes (RM `data_types` §`DV_SCALE`); the pair check below is for a
    // list that pairs each symbol with a number.
    if same_symbol
        .iter()
        .all(|cv| cv.scale.is_none() && cv.ordinal.is_none())
    {
        return;
    }
    // The symbol is known; require the (symbol, value) pair to match one entry.
    let is_scale = wt.rm_type.starts_with("DV_SCALE");
    let Some(inst_value) = instance.attr("value") else {
        return; // value absent — the RM-invariant pass owns structural presence.
    };
    let pair_ok = same_symbol
        .iter()
        .any(|cv| paired_value_matches(cv, is_scale, inst_value));
    if !pair_ok {
        v.push(
            &wt.aql_path,
            format!(
                "ordinal (symbol '{code}', value {}) does not match a \
                 constrained (symbol, value) pair",
                inst_value.render()
            ),
            ValidationKind::CodedValue,
        );
    }
}

/// The terminologies the entries of `input` are of, each once.
fn listed_terminologies(input: &WebTemplateInput) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for cv in &input.list {
        let listed = cv
            .terminology
            .as_deref()
            .or(input.terminology.as_deref())
            .unwrap_or(LOCAL_TERMINOLOGY_ID);
        if !named.iter().any(|held| held == listed) {
            named.push(listed.to_owned());
        }
    }
    named
}

/// The instance's ordinal symbol as its terminology id and code string
/// (`symbol/defining_code`), `None` when the symbol carries no code.
fn symbol_code<'i, I: Instance<'i>>(instance: I) -> Option<(Option<&'i str>, &'i str)> {
    let defining_code = instance
        .attr("symbol")
        .and_then(|s| s.attr("defining_code"))?;
    let terminology = defining_code
        .attr("terminology_id")
        .and_then(|t| t.attr("value"))
        .and_then(Instance::as_str);
    let code = defining_code.str_at("code_string")?;
    Some((terminology, code))
}

/// Whether one constrained entry's paired numeric equals the instance value.
fn paired_value_matches<'i, I: Instance<'i>>(
    entry: &WebTemplateCodedValue,
    is_scale: bool,
    inst_value: I,
) -> bool {
    if is_scale {
        return matches!(
            (entry.scale, inst_value.as_f64()),
            (Some(s), Some(iv)) if (s - iv).abs() < 1e-9
        );
    }
    matches!(
        (entry.ordinal, inst_value.as_i64()),
        (Some(o), Some(iv)) if i64::from(o) == iv
    )
}

/// Report a code of a terminology the constraint excludes, and one outside the
/// closed list of its own terminology.
///
/// AOM 1.4 `c_coded_text.adoc`: `code_list` holds "codes from the terminology. No
/// list means any code from the terminology is allowed". `named` are the
/// terminologies the constraint names, `None` when it leaves them open.
pub(super) fn check_code_membership(
    v: &mut Validator,
    path: &str,
    named: Option<&[String]>,
    input: &WebTemplateInput,
    (code, terminology): (Option<&str>, Option<&str>),
) {
    if input.list_open == Some(true) {
        return;
    }
    let Some(code) = code else { return };
    if let (Some(named), Some(terminology)) = (named, terminology)
        && !v.is_of(path, named, (code, terminology))
    {
        return;
    }
    if !input.list.is_empty()
        && terminology_matches(input.terminology.as_deref(), terminology)
        && !input
            .list
            .iter()
            .any(|cv| same_code(terminology, &cv.value, code))
    {
        v.push(
            path,
            format!("coded value '{code}' is not in the constrained value set"),
            ValidationKind::CodedValue,
        );
    }
}

// ── quantity / count / proportion ──────────────────────────────────────────────

fn check_quantity<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let unit = instance.str_at("units");
    let unit_input = input_with_suffix(wt, "unit");

    // Unit membership against an enumerated C_QUANTITY_ITEM unit list.
    let has_unit_list =
        unit_input.is_some_and(|ui| !ui.list.is_empty() && ui.list_open != Some(true));
    if let (Some(ui), Some(u)) = (unit_input, unit)
        && has_unit_list
        && !ui.list.iter().any(|cv| cv.value == u)
    {
        v.push(
            &wt.aql_path,
            format!(
                "unit '{u}' is not among the constrained units: {}",
                listed(ui)
            ),
            ValidationKind::CodedValue,
        );
    }

    // A pattern on the units (`C_STRING.pattern`); their list is checked above.
    if let (Some(input), Some(unit)) = (unit_input, unit) {
        check_string_constraints(v, wt, input, unit);
    }

    // NOTE: `org.openehr.am.aom14.c_quantity.adoc` gives `property` no valid_value:
    // our own check over `PropertyUnitData.xml`, refusing only a dimensional mismatch.
    if let (Some(property), Some(u)) = (&wt.quantity_property, unit)
        && !has_unit_list
    {
        let bundle = openehr_term::bundle::openehr();
        let unit_matches =
            |pu: &&openehr_term::bundle::Unit| pu.text == u || pu.ucum.as_deref() == Some(u);
        // Only enforce when the constrained property is known to the table
        // (otherwise we cannot say what its units are — tolerate).
        let allowed = bundle.units_for_property(property);
        let in_property = allowed.iter().any(unit_matches);
        let known_elsewhere = bundle
            .property_units()
            .units
            .iter()
            .any(|pu| unit_matches(&pu));
        if !allowed.is_empty() && !in_property && known_elsewhere {
            v.push(
                &wt.aql_path,
                format!("unit '{u}' is not a valid unit for the constrained property '{property}'"),
                ValidationKind::CodedValue,
            );
        }
    }

    // Magnitude range: prefer the magnitude input's own range, else the range on
    // the coded value for the instance's unit.
    if let Some(mag) = instance.attr("magnitude").and_then(Instance::as_f64) {
        let range = input_with_suffix(wt, "magnitude")
            .and_then(|i| i.validation.as_ref())
            .and_then(|val| val.range.as_ref())
            .or_else(|| unit_scoped_range(unit_input, unit));
        if let Some(range) = range
            && !in_range(mag, range)
        {
            outside(v, wt, &format!("magnitude {mag}"), [range]);
        }
    }

    // `C_QUANTITY_ITEM.precision` (`OpenehrProfile.xsd`); an absent precision
    // violates nothing.
    if let Some(prec) = instance.attr("precision").and_then(Instance::as_f64) {
        let range = input_with_suffix(wt, "magnitude")
            .and_then(|i| i.validation.as_ref())
            .and_then(|val| val.precision.as_ref())
            .or_else(|| unit_scoped_precision(unit_input, unit));
        if let Some(range) = range
            && !takes_precision(prec, range)
        {
            outside(v, wt, &format!("precision {prec}"), [range]);
        }
    }
}

fn unit_scoped_range<'a>(
    unit_input: Option<&'a WebTemplateInput>,
    unit: Option<&str>,
) -> Option<&'a WebTemplateRange> {
    let (ui, u) = (unit_input?, unit?);
    ui.list
        .iter()
        .find(|cv| cv.value == u)
        .and_then(|cv| cv.validation.as_ref())
        .and_then(|val| val.range.as_ref())
}

/// The precision interval scoped to the instance's unit, when the constraint
/// carries per-unit validation (the `master04` example model attaches both
/// `range` and `precision` to each coded unit value).
fn unit_scoped_precision<'a>(
    unit_input: Option<&'a WebTemplateInput>,
    unit: Option<&str>,
) -> Option<&'a WebTemplateRange> {
    let (ui, u) = (unit_input?, unit?);
    ui.list
        .iter()
        .find(|cv| cv.value == u)
        .and_then(|cv| cv.validation.as_ref())
        .and_then(|val| val.precision.as_ref())
}

fn check_count<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(mag) = instance.attr("magnitude").and_then(Instance::as_f64) else {
        return;
    };
    if let Some(range) = wt
        .inputs
        .first()
        .and_then(|i| i.validation.as_ref())
        .and_then(|val| val.range.as_ref())
        && !in_range(mag, range)
    {
        outside(v, wt, &format!("count {mag}"), [range]);
    }
}

fn check_proportion<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    // `proportionTypes` (AOM 1.4 §C_INTEGER on `DV_PROPORTION.type`); empty means
    // unconstrained.
    if !wt.proportion_types.is_empty()
        && let Some(kind) = instance.attr("type").and_then(Instance::as_i64)
    {
        let name = usize::try_from(kind)
            .ok()
            .and_then(|k| crate::flat::webtemplate::PROPORTION_KINDS.get(k));
        if name.is_none_or(|n| !wt.proportion_types.iter().any(|p| p == n)) {
            v.push(
                &wt.aql_path,
                format!(
                    "proportion type {kind} is not among the permitted kinds [{}]",
                    wt.proportion_types.join(", ")
                ),
                ValidationKind::CodedValue,
            );
        }
    }
    // DV_PROPORTION.precision against the constrained interval, the same
    // contract as DV_QUANTITY (the `|precision` suffix in `master05`'s
    // DV_PROPORTION table; RM attribute 0..1, absent violates nothing).
    if let Some(prec) = instance.attr("precision").and_then(Instance::as_f64)
        && let Some(range) = wt
            .inputs
            .iter()
            .find_map(|i| i.validation.as_ref().and_then(|val| val.precision.as_ref()))
        && !takes_precision(prec, range)
    {
        outside(v, wt, &format!("precision {prec}"), [range]);
    }
    for part in ["numerator", "denominator"] {
        let Some(value) = instance.attr(part).and_then(Instance::as_f64) else {
            continue;
        };
        let input = input_with_suffix(wt, part);
        // NOTE: RM `dv_proportion.adoc`, `is_integral`: "True if the `numerator` and
        // `denominator` values are integers"; the input is one of whole numbers then.
        if input.is_some_and(|i| i.input_type == WebTemplateInputType::Integer)
            && value.fract() != 0.0
        {
            v.push(
                &wt.aql_path,
                format!("{part} {value} is not a whole number, as the template asks for"),
                ValidationKind::RangeError,
            );
        }
        if let Some(range) = input
            .and_then(|i| i.validation.as_ref())
            .and_then(|val| val.range.as_ref())
            && !in_range(value, range)
        {
            outside(v, wt, &format!("{part} {value}"), [range]);
        }
    }
}

// ── text / boolean / identifier ────────────────────────────────────────────────

fn check_text<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(input) = wt.inputs.first() else {
        return;
    };
    let Some(value) = instance.str_at("value") else {
        return;
    };
    check_string_constraints(v, wt, input, value);
}

fn check_boolean<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(input) = wt.inputs.first() else {
        return;
    };
    let Some(value) = instance.attr("value").and_then(Instance::as_bool) else {
        return;
    };
    // A list restricts booleans to a single literal ("true" / "false").
    if !input.list.is_empty() && !input.list.iter().any(|cv| cv.value == value.to_string()) {
        v.push(
            &wt.aql_path,
            format!("boolean value {value} is not permitted"),
            ValidationKind::CodedValue,
        );
    }
}

/// The `C_STRING` constraints of the suffixes `parts` on their string values
/// (`DV_IDENTIFIER` and `DV_PARSABLE`, AOM 1.4 §`C_STRING`).
fn check_string_parts<'i, I: Instance<'i>>(
    v: &mut Validator,
    instance: I,
    wt: &WebTemplateNode,
    parts: &[&str],
) {
    for part in parts {
        let Some(input) = input_with_suffix(wt, part) else {
            continue;
        };
        let Some(value) = instance.str_at(part) else {
            continue;
        };
        check_string_constraints(v, wt, input, value);
    }
}

// ── temporal (C_DATE / C_TIME / C_DATE_TIME / C_DURATION, AOM 1.4) ────────────

/// `DV_DATE`/`DV_TIME`/`DV_DATE_TIME` against the `C_*` pattern and ISO range
/// (AOM 1.4 §"Constraints on dates and times").
fn check_temporal<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(value) = instance.str_at("value") else {
        return;
    };
    if let Some(validation) = wt.inputs.first().and_then(|i| i.validation.as_ref()) {
        if let Some(pattern) = &validation.pattern
            && let Some(breach) = temporal_pattern_breach(pattern, value)
        {
            v.push(
                &wt.aql_path,
                format!(
                    "temporal value '{value}' does not satisfy the pattern '{pattern}': {}. \
                     {PATTERN_KEY}",
                    breach.explain(pattern)
                ),
                ValidationKind::PatternError,
            );
        }
        if let Some(range) = &validation.range
            && !temporal_in_range(value, range)
        {
            outside(v, wt, &format!("temporal value '{value}'"), [range]);
        }
    }
    if !wt.time_ranges.is_empty() && !wt.time_ranges.iter().any(|r| temporal_in_range(value, r)) {
        outside(v, wt, &format!("temporal value '{value}'"), &wt.time_ranges);
    }
    check_timezone_validity(v, wt, value);
}

/// `C_TIME`/`C_DATE_TIME` `timezone_validity`: `1001` requires a timezone
/// designator, `1003` forbids one (`org.openehr.am.aom14.c_time.adoc`).
fn check_timezone_validity(v: &mut Validator, wt: &WebTemplateNode, value: &str) {
    let Some(tzv) = wt.tz_validity else { return };
    let has_tz = has_timezone(value);
    match tzv {
        1001 if !has_tz => v.push(
            &wt.aql_path,
            format!("temporal value '{value}' is missing a mandatory timezone"),
            ValidationKind::PatternError,
        ),
        1003 if has_tz => v.push(
            &wt.aql_path,
            format!("temporal value '{value}' carries a timezone the constraint disallows"),
            ValidationKind::PatternError,
        ),
        _ => {}
    }
}

/// Whether an ISO-8601 date-time / time value carries a timezone designator
/// (`Z`, or a `+hh:mm` / `-hh:mm` offset on the time part — the date part's `-`
/// separators are never a timezone).
fn has_timezone(value: &str) -> bool {
    let time = match value.split_once('T') {
        Some((_, t)) => t,
        None if value.contains(':') => value, // a bare DV_TIME
        None => return false,
    };
    time.ends_with('Z') || time.ends_with('z') || time.rfind(['+', '-']).is_some()
}

/// `DV_DURATION`: the fields the `C_DURATION` pattern allows, and the ranges
/// ([`WebTemplateNode::time_ranges`]), compared on total seconds.
fn check_duration<'i, I: Instance<'i>>(v: &mut Validator, instance: I, wt: &WebTemplateNode) {
    let Some(value) = instance.str_at("value") else {
        return;
    };
    // A malformed duration is the RM-invariant pass's to refuse.
    let Some(fields) = duration_fields(value) else {
        return;
    };
    let allowed = allowed_duration_fields(wt);
    for (name, _) in fields.iter().filter(|(_, n)| *n != 0.0) {
        if !allowed.contains(name) {
            v.push(
                &wt.aql_path,
                format!(
                    "duration '{value}' uses the '{name}' field the C_DURATION pattern does not \
                     allow, only: {}",
                    allowed.join(", ")
                ),
                ValidationKind::PatternError,
            );
        }
    }
    let Some(seconds) = duration_seconds(value).filter(|_| !wt.time_ranges.is_empty()) else {
        return;
    };
    let admits = |range: &WebTemplateRange| {
        within(range, |bound| {
            seconds.partial_cmp(&duration_seconds(bound.as_str()?)?)
        })
    };
    if !wt.time_ranges.iter().any(admits) {
        outside(v, wt, &format!("duration '{value}'"), &wt.time_ranges);
    }
}

/// The fields a duration under `wt` may have: those with an input of their own, else those of
/// the pattern on the one input an ADL 2 template gives.
pub(crate) fn allowed_duration_fields(wt: &WebTemplateNode) -> Vec<&str> {
    let split: Vec<&str> = wt
        .inputs
        .iter()
        .filter_map(|input| input.suffix.as_deref())
        .collect();
    if !split.is_empty() {
        return split;
    }
    let pattern = wt
        .inputs
        .first()
        .and_then(|input| input.validation.as_ref()?.pattern.as_deref());
    duration_allowed_fields(pattern)
}

/// Parse an ISO-8601 duration into its named fields (the RM `DV_DURATION` value
/// syntax); `None` when the string is not a duration.
fn duration_fields(value: &str) -> Option<Vec<(&'static str, f64)>> {
    let rest = value.strip_prefix('-').unwrap_or(value);
    let rest = rest.strip_prefix('P')?;
    let (date_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, t),
        None => (rest, ""),
    };
    let mut out = Vec::new();
    push_duration_part(date_part, false, &mut out)?;
    push_duration_part(time_part, true, &mut out)?;
    Some(out)
}

/// Appends one half of an ISO-8601 duration to `out`; `in_time` reads `M` as
/// minutes. [`None`] on an unparseable half.
fn push_duration_part(part: &str, in_time: bool, out: &mut Vec<(&'static str, f64)>) -> Option<()> {
    let mut num = String::new();
    for ch in part.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == ',' {
            num.push(if ch == ',' { '.' } else { ch });
            continue;
        }
        let n: f64 = num.parse().ok()?;
        num.clear();
        out.push((duration_field_name(ch, in_time)?, n));
    }
    if num.is_empty() { Some(()) } else { None }
}

/// The `DV_DURATION` field one ISO-8601 designator names, if it names one.
fn duration_field_name(designator: char, in_time: bool) -> Option<&'static str> {
    match (designator, in_time) {
        ('Y', false) => Some("year"),
        ('M', false) => Some("month"),
        ('W', false) => Some("week"),
        ('D', false) => Some("day"),
        ('H', true) => Some("hour"),
        ('M', true) => Some("minute"),
        ('S', true) => Some("second"),
        _ => None,
    }
}

/// The signed length of a duration in seconds, a year of 365.24 and a month of 30.42 days
/// (RM `dv_duration.adoc`, `magnitude`; BASE `time_definitions.adoc`).
pub(crate) fn duration_seconds(value: &str) -> Option<f64> {
    let value = value.to_owned();
    Iso8601Duration { value }.to_seconds()
}

/// The one-line key to the temporal pattern symbols a refusal quotes (ADL 1.4
/// `master05-cadl.adoc` §"Date, Time and Date/Time" Patterns).
const PATTERN_KEY: &str = "Pattern key: a letter field (yyyy, mm, dd, HH, MM, SS) is required, \
                           ?? is optional, XX is not allowed.";

/// The date and time fields of a temporal pattern, in pattern order.
const DATE_FIELDS: [&str; 3] = ["year", "month", "day"];
const TIME_FIELDS: [&str; 3] = ["hour", "minute", "second"];

/// How a temporal value breaks its pattern: the fields it carries that the
/// pattern marks `XX`, and the fields the pattern requires that it lacks.
#[derive(Debug, Default, PartialEq, Eq)]
struct PatternBreach {
    not_allowed: Vec<&'static str>,
    missing: Vec<&'static str>,
}

impl PatternBreach {
    /// Explains the breach in plain words.
    fn explain(&self, pattern: &str) -> String {
        let mut parts = Vec::new();
        let (pat_date, pat_time) = split_date_time(pattern);
        let time_disallowed = !pat_time.is_empty() && pat_time.split(':').all(|seg| seg == "XX");
        if time_disallowed && self.not_allowed.iter().any(|f| TIME_FIELDS.contains(f)) {
            if pat_date.is_empty() {
                parts.push("the template allows no time here".to_owned());
            } else {
                parts
                    .push("the template allows a date only; a time is not allowed here".to_owned());
            }
            let date_extra: Vec<&str> = self
                .not_allowed
                .iter()
                .copied()
                .filter(|f| DATE_FIELDS.contains(f))
                .collect();
            if !date_extra.is_empty() {
                parts.push(format!("{} not allowed here", fields_phrase(&date_extra)));
            }
        } else if !self.not_allowed.is_empty() {
            parts.push(format!(
                "the value carries {}, which the template does not allow here",
                fields_phrase(&self.not_allowed)
            ));
        }
        if !self.missing.is_empty() {
            parts.push(format!(
                "the template requires {}, which the value lacks",
                fields_phrase(&self.missing)
            ));
        }
        parts.join("; ")
    }
}

/// Joins field names as an English list: `hour`, `hour and minute`, `hour,
/// minute and second`.
fn fields_phrase(fields: &[&str]) -> String {
    match fields {
        [] => String::new(),
        [one] => format!("the {one}"),
        [init @ .., last] => format!("the {} and {last}", init.join(", ")),
    }
}

/// How a temporal value breaks an AOM 1.4 pattern (`??` optional, `XX` not
/// allowed), or `None`. Only field presence is judged.
fn temporal_pattern_breach(pattern: &str, value: &str) -> Option<PatternBreach> {
    let (pat_date, pat_time) = split_date_time(pattern);
    let (val_date, val_time) = split_date_time(value);
    // An hour-only time ("10") against a pure-time pattern is a time (ADL 1.4
    // `master05-cadl.adoc` §"Date, Time and Date/Time").
    let (val_date, val_time) = if pat_date.is_empty()
        && !pat_time.is_empty()
        && !val_date.is_empty()
        && val_time.is_empty()
    {
        ("", val_date)
    } else {
        (val_date, val_time)
    };
    let mut breach = PatternBreach::default();
    // Date part: year is always required, so its segment is skipped;
    // month/day are judged per the pattern segment. Time part: hours, minutes
    // and seconds are all judged.
    judge_segments(pat_date, val_date, '-', 1, &DATE_FIELDS, &mut breach);
    judge_segments(pat_time, val_time, ':', 0, &TIME_FIELDS, &mut breach);
    (breach != PatternBreach::default()).then_some(breach)
}

/// Records which fields of one temporal half break its pattern half (ADL 1.4
/// `master05-cadl.adoc` §"Date, Time and Date/Time"); `skip` drops the year.
fn judge_segments(
    pattern: &str,
    value: &str,
    sep: char,
    skip: usize,
    fields: &[&'static str; 3],
    breach: &mut PatternBreach,
) {
    if pattern.is_empty() {
        return;
    }
    let val_count = if value.is_empty() {
        0
    } else {
        value.splitn(3, sep).count()
    };
    for (i, (seg, field)) in pattern
        .splitn(3, sep)
        .zip(fields.iter().copied())
        .enumerate()
        .skip(skip)
    {
        let present = val_count > i;
        match (seg, present) {
            ("XX", true) => breach.not_allowed.push(field),
            ("??" | "XX", _) | (_, true) => {}
            (_, false) => breach.missing.push(field),
        }
    }
}

/// Split a temporal string/pattern into its date and time parts. A value with
/// no `T` that contains `:` is a pure time (`HH:MM:SS`); otherwise a pure date.
fn split_date_time(s: &str) -> (&str, &str) {
    if let Some((d, t)) = s.split_once('T') {
        (d, trim_timezone(t))
    } else if s.contains(':') {
        ("", trim_timezone(s))
    } else {
        (s, "")
    }
}

/// Strip a timezone designator from a time part (`Z`, `+hh:mm`, `-hh:mm`).
fn trim_timezone(t: &str) -> &str {
    let t = t.strip_suffix('Z').unwrap_or(t);
    match t.rfind(['+', '-']).and_then(|i| t.get(..i)) {
        Some(core) => core,
        None => t,
    }
}

/// Whether a temporal value lies within an ISO-string range, compared
/// lexicographically at the shorter precision; a mixed-precision prefix match
/// is in range.
pub(crate) fn temporal_in_range(value: &str, range: &WebTemplateRange) -> bool {
    let norm = |s: &str| -> String {
        let (d, t) = split_date_time(s);
        if t.is_empty() {
            d.to_owned()
        } else if d.is_empty() {
            t.to_owned()
        } else {
            format!("{d}T{t}")
        }
    };
    let val = norm(value);
    let cmp = |bound: &str| -> Ordering {
        let b = norm(bound);
        // Truncate both to the shorter precision. ISO 8601 date/time strings
        // are ASCII, so the byte prefix is always a character boundary.
        let n = val.len().min(b.len());
        val.get(..n).unwrap_or(&val).cmp(b.get(..n).unwrap_or(&b))
    };
    within(range, |bound| bound.as_str().map(cmp))
}

/// Whether a value lies in `range`, by how it compares to a limit; a limit that is absent or
/// does not compare holds nothing back (BASE `interval.adoc`, `has`).
fn within(range: &WebTemplateRange, compare: impl Fn(&Value) -> Option<Ordering>) -> bool {
    let inside = |bound: &Option<Value>, op: &Option<String>, side: Ordering, left_out: &str| {
        let order = bound.as_ref().and_then(&compare);
        order.is_none_or(|order| {
            order == side || (order == Ordering::Equal && op.as_deref() != Some(left_out))
        })
    };
    inside(&range.min, &range.min_op, Ordering::Greater, ">")
        && inside(&range.max, &range.max_op, Ordering::Less, "<")
}

/// A string datum against an enumerated value list and/or a regex pattern.
pub(super) fn check_string_constraints(
    v: &mut Validator,
    wt: &WebTemplateNode,
    input: &WebTemplateInput,
    value: &str,
) {
    if input.input_type == WebTemplateInputType::Text
        && !input.list.is_empty()
        && input.list_open != Some(true)
        && !input.list.iter().any(|cv| cv.value == value)
    {
        v.push(
            &wt.aql_path,
            format!(
                "value '{value}' is not in the constrained value set: {}",
                listed(input)
            ),
            ValidationKind::CodedValue,
        );
    }
    if let Some(pattern) = input
        .validation
        .as_ref()
        .and_then(|val| val.pattern.as_ref())
        && !matches_pattern(pattern, value)
    {
        v.push(
            &wt.aql_path,
            format!("value '{value}' does not match pattern /{pattern}/"),
            ValidationKind::PatternError,
        );
    }
}

/// Whether `value` matches an archetype `C_STRING` regex, anchored at both
/// ends. A pattern that cannot be evaluated matches no value.
pub(crate) fn matches_pattern(pattern: &str, value: &str) -> bool {
    pattern_matches(pattern, value) == Some(true)
}

// ── numeric helpers ─────────────────────────────────────────────────────────────

fn input_with_suffix<'a>(wt: &'a WebTemplateNode, suffix: &str) -> Option<&'a WebTemplateInput> {
    wt.inputs
        .iter()
        .find(|i| i.suffix.as_deref() == Some(suffix))
}

fn as_f64(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// Whether the constraint `range` takes the stated precision `value`; a bound
/// of -1 is none.
///
/// NOTE: openEHR Archetype Profile 1.0.2 §5.4.3, `C_QUANTITY_ITEM.precision`: "A value of -1 means
/// that precision is unconstrained."
fn takes_precision(value: f64, range: &WebTemplateRange) -> bool {
    let bound = |bound: Option<&Value>| bound.and_then(as_f64).filter(|bound| *bound >= 0.0);
    bound(range.min.as_ref()).is_none_or(|min| value >= min)
        && bound(range.max.as_ref()).is_none_or(|max| value <= max)
}

/// Whether `value` lies in a numeric range.
pub(crate) fn in_range(value: f64, range: &WebTemplateRange) -> bool {
    within(range, |bound| value.partial_cmp(&bound.as_f64()?))
}
