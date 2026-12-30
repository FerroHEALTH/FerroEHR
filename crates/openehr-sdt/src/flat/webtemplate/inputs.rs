// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! RM-type → `inputs` mapping (`simplified_formats master04` §"Web Template
//! Metadata", §"Attribute Suffixes").
//!
//! The `inputs` describe the constraint: `defaultValue` comes only from an
//! archetype assumed value inside the constraint (AOM 1.4
//! `Assumed_value_valid`), only `local` value sets become a coded `list`, and a
//! code the archetype does not define is labelled by its code string (no
//! openEHR spec governs that fallback: our own design).

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use indexmap::IndexMap;
use openehr_base::v1_3::foundation_types::time::iso8601_duration::Iso8601Duration;
use openehr_its::opt14::types::{
    CAttribute, CObject, CPrimitive, CString, Intervalofinteger, Intervalofreal, OrdinalSymbol,
};
use openehr_term::code_identity::same_code;

use super::limits;
use super::model::{
    WebTemplateBindingCodedValue, WebTemplateCodedValue, WebTemplateInput, WebTemplateInputType,
    WebTemplateRange, WebTemplateTimes, WebTemplateValidation,
};

/// The range of an interval of the OPT 1.4 model, by the function `$range` of [`limits`].
macro_rules! ends {
    ($iv:expr, $range:ident) => {{
        let iv = $iv;
        let lower = iv.lower.as_ref().filter(|_| !iv.lower_unbounded);
        let upper = iv.upper.as_ref().filter(|_| !iv.upper_unbounded);
        limits::$range(
            (
                lower.map(ToOwned::to_owned),
                iv.lower_included != Some(false),
            ),
            (
                upper.map(ToOwned::to_owned),
                iv.upper_included != Some(false),
            ),
        )
    }};
}

/// Resolves rubric text for a `(terminology, code)` pair (the archetype
/// ontology, in the builder). Non-`local` terminologies and unknown codes yield
/// `None`, and the label falls back to the code string.
pub(crate) trait Labels {
    fn text(&self, terminology: &str, code: &str) -> Option<String>;
    fn localized(&self, terminology: &str, code: &str) -> IndexMap<String, String>;
    /// External terminology bindings for `code` (the archetype ontology's
    /// `term_bindings`), keyed by terminology — populating each coded value's
    /// `termBindings` (master04 §"Web Template Metadata").
    fn term_bindings(&self, code: &str) -> IndexMap<String, WebTemplateBindingCodedValue>;
}

/// The openEHR terminology group an `openehr`-coded RM attribute binds to (the
/// `has_code_for_group_id` RM invariants).
///
/// TERM 3.1.0 codes are not unique across groups (SPECPR-51: `532` is
/// `complete` and `completed`), so rubrics resolve from the right group.
pub(crate) fn openehr_group(owning_rm_type: &str, attr: &str) -> Option<&'static str> {
    match (owning_rm_type, attr) {
        ("ISM_TRANSITION", "current_state") => Some("instruction_states"),
        ("ISM_TRANSITION", "transition") => Some("instruction_transitions"),
        ("COMPOSITION", "category") => Some("composition_category"),
        ("EVENT_CONTEXT", "setting") => Some("setting"),
        ("PARTICIPATION", "function") => Some("participation_function"),
        ("PARTICIPATION", "mode") => Some("participation_mode"),
        ("EVENT" | "POINT_EVENT" | "INTERVAL_EVENT", "math_function") => {
            Some("event_math_function")
        }
        ("TERM_MAPPING", "purpose") => Some("term_mapping_purpose"),
        ("AUDIT_DETAILS", "change_type") => Some("audit_change_type"),
        ("ATTESTATION", "reason") => Some("attestation_reason"),
        ("PARTY_RELATED", "relationship") => Some("subject_relationship"),
        _ => None,
    }
}

/// Build the `inputs` (and `proportion_types`) for a leaf node; `group` is the
/// coded value's openEHR terminology group ([`openehr_group`]).
pub(crate) fn build_inputs(
    rm_type: &str,
    co: &CObject,
    labels: &dyn Labels,
    group: Option<&str>,
) -> (Vec<WebTemplateInput>, Vec<String>) {
    // Strip any generic argument (`DV_INTERVAL<DV_QUANTITY>` → `DV_INTERVAL`).
    let base = rm_type.split('<').next().unwrap_or(rm_type);
    let mut proportion_types = Vec::new();
    let inputs = match base {
        "DV_TEXT" | "DV_MULTIMEDIA" | "DV_URI" | "DV_EHR_URI" => {
            vec![text_input(co, "value", None)]
        }
        "DV_CODED_TEXT" | "DV_STATE" | "CODE_PHRASE" => coded_text_inputs(co, labels, group),
        "DV_QUANTITY" => quantity_inputs(co, labels),
        "DV_COUNT" => vec![count_input(co)],
        "DV_PROPORTION" => proportion_inputs(co, &mut proportion_types),
        "DV_ORDINAL" => vec![ordinal_input(co, labels, false)],
        "DV_SCALE" => vec![ordinal_input(co, labels, true)],
        "DV_BOOLEAN" => vec![boolean_input(co)],
        "DV_DATE" => vec![temporal_input(co, WebTemplateInputType::Date)],
        "DV_DATE_TIME" => vec![temporal_input(co, WebTemplateInputType::Datetime)],
        "DV_TIME" => vec![temporal_input(co, WebTemplateInputType::Time)],
        "DV_DURATION" => duration_inputs(co),
        "DV_IDENTIFIER" => ["id", "type", "issuer", "assigner"]
            .into_iter()
            .map(|s| text_input(co, s, Some(s)))
            .collect(),
        "DV_PARSABLE" => ["value", "formalism"]
            .into_iter()
            .map(|s| text_input(co, s, Some(s)))
            .collect(),
        // master05 §§PARTY_SELF, PARTY_IDENTIFIED, PARTY_RELATED; `relationship` is a
        // sub-path, not a suffix.
        "PARTY_PROXY" | "PARTY_IDENTIFIED" | "PARTY_RELATED" => {
            ["id", "id_scheme", "id_namespace", "name"]
                .into_iter()
                .map(|s| text_input(co, s, Some(s)))
                .collect()
        }
        _ => Vec::new(),
    };
    (inputs, proportion_types)
}

// ── DV_TEXT / string ─────────────────────────────────────────────────────────

/// The input of a `C_STRING` a `C_PRIMITIVE_OBJECT` puts on an RM String
/// attribute, `None` for any other object or a `C_STRING` with neither a
/// pattern nor a list.
pub(crate) fn string_constraint(co: &CObject) -> Option<Box<WebTemplateInput>> {
    let CObject::CPrimitiveObject(p) = co else {
        return None;
    };
    let item = p.item.as_deref()?;
    let CPrimitive::CString(cs) = item else {
        return None;
    };
    (cs.pattern.is_some() || !cs.list.is_empty())
        .then(|| Box::new(limits::text_input(one_string(cs), None)))
}

/// The closed list or the pattern a template puts on the `value` of a `DV_CODED_TEXT`, beside
/// what it says of the code (ADL 1.4 `master05-cadl.adoc` §List of Strings).
pub(crate) fn coded_value_constraint(co: &CObject) -> Option<Box<WebTemplateInput>> {
    let input = text_input(co, "value", None);
    let closed = !input.list.is_empty() && input.list_open != Some(true);
    (closed || input.validation.is_some()).then(|| Box::new(input))
}

/// What one `C_STRING` admits.
fn one_string(cs: &CString) -> limits::Texts {
    limits::Texts {
        list: cs.list.clone(),
        open: cs.list_open == Some(true),
        pattern: cs.pattern.clone(),
    }
}

/// The input of the string attribute `name`, whose `C_STRING`s are alternatives.
fn text_input(co: &CObject, name: &str, suffix: Option<&str>) -> WebTemplateInput {
    let strings: Vec<&CString> = primitives_under(co, name)
        .filter_map(|primitive| match primitive {
            CPrimitive::CString(cs) => Some(cs),
            _ => None,
        })
        .collect();
    match strings.as_slice() {
        [] => WebTemplateInput::new(WebTemplateInputType::Text, suffix),
        [cs] => {
            let mut input = limits::text_input(one_string(cs), suffix);
            input.default_value = cs
                .assumed_value
                .as_deref()
                .filter(|v| cs.list.is_empty() || cs.list.iter().any(|item| item == v))
                .map(|v| default_string(&v));
            input
        }
        several => {
            let free = several.iter().any(|cs| {
                cs.list_open == Some(true) || (cs.list.is_empty() && cs.pattern.is_none())
            });
            let list = several.iter().flat_map(|cs| cs.list.clone()).collect();
            let patterns: Vec<&str> = several
                .iter()
                .filter_map(|cs| cs.pattern.as_deref())
                .collect();
            limits::text_input(limits::any_text(list, &patterns, free), suffix)
        }
    }
}

/// The `defaultValue` wire form of an assumed value: a string, as the released
/// `web_template/Input.yaml` declares the member.
pub(super) fn default_string<T: ToString + ?Sized>(value: &T) -> serde_json::Value {
    serde_json::Value::String(value.to_string())
}

/// The `defaultValue` of a coded input: the assumed code of `terminology` when
/// the constraint lists it (or lists none).
pub(super) fn assumed_code(
    terminology: Option<&str>,
    assumed: Option<&str>,
    code_list: &[String],
) -> Option<serde_json::Value> {
    assumed
        .filter(|code| {
            code_list.is_empty() || code_list.iter().any(|c| same_code(terminology, c, code))
        })
        .map(|v| default_string(&v))
}

// ── DV_CODED_TEXT ────────────────────────────────────────────────────────────

fn coded_text_inputs(
    co: &CObject,
    labels: &dyn Labels,
    group: Option<&str>,
) -> Vec<WebTemplateInput> {
    // The node's own CObject may be a CODE_PHRASE, else look under `defining_code`.
    let code_phrases: Vec<&CObject> = match co {
        CObject::CCodePhrase(_) | CObject::CCodeReference(_) => vec![co],
        _ => code_phrases_under(co, "defining_code"),
    };

    let mut inputs = Vec::new();
    match code_phrases.first() {
        Some(CObject::CCodeReference(r)) => {
            let uri = reference_set_uri(&r.reference_set_uri);
            inputs.extend(external_terminology_inputs(uri.as_deref()));
            set_code_default(
                &mut inputs,
                assumed_code(
                    None,
                    r.assumed_value.as_ref().map(|a| a.code_string.as_str()),
                    &[],
                ),
            );
        }
        Some(CObject::CCodePhrase(cp)) => {
            let terminology = cp.terminology_id.as_ref().map(|t| t.value.clone());
            let codes = coded_values(terminology.as_deref(), &cp.code_list, labels, group);
            if codes.is_empty() {
                inputs.extend(external_terminology_inputs(terminology.as_deref()));
            } else {
                let mut input =
                    WebTemplateInput::new(WebTemplateInputType::CodedText, Some("code"));
                input.list = codes;
                if let Some(term) = &terminology
                    && !term.is_empty()
                    && term != "local"
                {
                    input.terminology = Some(term.clone());
                }
                inputs.push(input);
            }
            set_code_default(
                &mut inputs,
                assumed_code(
                    terminology.as_deref(),
                    cp.assumed_value.as_ref().map(|a| a.code_string.as_str()),
                    &cp.code_list,
                ),
            );
        }
        // No `defining_code` constraint (or some other object): free-text coded
        // input pair (`code`/`value`, per master04 §"Attribute Suffixes").
        None | Some(_) => {
            inputs.extend(external_terminology_inputs(None));
            if let CObject::CDvState(state) = co {
                let assumed = state
                    .assumed_value
                    .as_ref()
                    .map(|s| s.value.defining_code.code_string.as_str());
                set_code_default(&mut inputs, assumed_code(None, assumed, &[]));
            }
        }
    }

    // A `value` C_STRING with listOpen opens every input's list.
    if let Some(CPrimitive::CString(cs)) = primitive_under(co, "value")
        && cs.list_open == Some(true)
    {
        for input in &mut inputs {
            input.list_open = Some(true);
        }
    }
    inputs
}

/// Sets `default` on the `code` input of a coded input set.
fn set_code_default(inputs: &mut [WebTemplateInput], default: Option<serde_json::Value>) {
    if let Some(code) = inputs
        .iter_mut()
        .find(|input| input.suffix.as_deref() == Some("code"))
    {
        code.default_value = default;
    }
}

fn external_terminology_inputs(terminology: Option<&str>) -> Vec<WebTemplateInput> {
    let mut code = WebTemplateInput::new(WebTemplateInputType::Text, Some("code"));
    code.terminology = terminology.map(str::to_owned);
    let mut value = WebTemplateInput::new(WebTemplateInputType::Text, Some("value"));
    value.terminology = terminology.map(str::to_owned);
    vec![code, value]
}

/// The terminology id a `C_CODE_REFERENCE.referenceSetUri` names: the bare
/// `terminology:SNOMED-CT` form, or the authority of
/// `terminology://snomed-ct/hierarchy?…` (`QUERY/docs/AQL/master03-syntax.adoc`).
fn reference_set_uri(uri: &str) -> Option<String> {
    if uri.is_empty() {
        return None;
    }
    let Some(rest) = uri.strip_prefix("terminology:") else {
        return Some(uri.to_owned());
    };
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let id = rest.split(['/', '?', '#']).next().unwrap_or("");
    (!id.is_empty()).then(|| id.to_owned())
}

fn coded_values(
    terminology: Option<&str>,
    codes: &[String],
    labels: &dyn Labels,
    group: Option<&str>,
) -> Vec<WebTemplateCodedValue> {
    let term = terminology.unwrap_or("local");
    codes
        .iter()
        .map(|code| {
            let mut cv = coded_value(term, code, labels, group);
            // Per-coded-value external term bindings (master04 §"Web Template
            // Metadata": a `list[]` entry's `termBindings`): the coded-text path
            // adds them; ordinals/scales do not.
            cv.term_bindings = labels.term_bindings(code);
            cv
        })
        .collect()
}

fn coded_value(
    terminology: &str,
    code: &str,
    labels: &dyn Labels,
    group: Option<&str>,
) -> WebTemplateCodedValue {
    // The artefact's term definitions, then the TERM 3.1.0 rubric from the
    // attribute's group, then the bare code (no openEHR spec governs the fallback).
    let label = labels
        .text(terminology, code)
        .or_else(|| {
            (terminology == "openehr")
                .then(|| {
                    let bundle = openehr_term::bundle::openehr();
                    group
                        .and_then(|g| bundle.rubric(g, code, "en"))
                        .or_else(|| bundle.concept_rubric(code, "en"))
                        .map(str::to_owned)
                })
                .flatten()
        })
        .unwrap_or_else(|| code.to_owned());
    let mut cv = WebTemplateCodedValue::new(code, Some(label)).with_terminology(terminology);
    cv.localized_labels = labels.localized(terminology, code);
    cv
}

// ── DV_QUANTITY ──────────────────────────────────────────────────────────────

fn quantity_inputs(co: &CObject, labels: &dyn Labels) -> Vec<WebTemplateInput> {
    let mut magnitude = WebTemplateInput::new(WebTemplateInputType::Decimal, Some("magnitude"));
    if let CObject::CDvQuantity(q) = co {
        let mut units = WebTemplateInput::new(WebTemplateInputType::CodedText, Some("unit"));
        for item in &q.list {
            // NOTE: AOM 1.4 §C_QUANTITY_ITEM Class: `units_display_name` is the displayable form of `units`.
            let label = item.units_display_name.as_ref().unwrap_or(&item.units);
            let mut value = WebTemplateCodedValue::new(&item.units, Some(label.clone()));
            let mut validation = WebTemplateValidation::default();
            if let Some(p) = item.precision.as_ref().and_then(int_range) {
                validation.precision = Some(p);
            }
            if let Some(r) = item.magnitude.as_ref().and_then(decimal_range) {
                validation.range = Some(r);
            }
            if !validation.is_empty() {
                value.validation = Some(validation);
            }
            value.localized_labels = labels.localized("local", &item.units);
            units.list.push(value);
        }
        // A single allowed unit promotes its range/precision onto the magnitude.
        if let [only] = units.list.as_slice() {
            magnitude.validation.clone_from(&only.validation);
        }
        if let Some(assumed) = q.assumed_value.as_ref().filter(|a| {
            q.list.is_empty()
                || q.list.iter().any(|item| {
                    item.units == a.units
                        && item
                            .magnitude
                            .as_ref()
                            .is_none_or(|iv| real_admits(iv, a.magnitude))
                })
        }) {
            magnitude.default_value = Some(default_string(&assumed.magnitude));
            units.default_value = Some(default_string(&assumed.units));
        }
        vec![magnitude, units]
    } else {
        vec![plain_magnitude(co, magnitude), plain_units(co)]
    }
}

/// The units a `DV_QUANTITY` constrained attribute by attribute takes: the closed list, or
/// the pattern, of its `C_STRING` (ADL 1.4 `master05-cadl.adoc` §List of Strings).
fn plain_units(co: &CObject) -> WebTemplateInput {
    let mut units = text_input(co, "units", Some("unit"));
    let open = units.list_open.take() == Some(true);
    if !units.list.is_empty() {
        units.input_type = WebTemplateInputType::CodedText;
        units.list_open = open.then_some(true);
    }
    units
}

/// `magnitude` with the ranges a `DV_QUANTITY` constrained attribute by attribute gives its
/// magnitude and its precision.
fn plain_magnitude(co: &CObject, mut magnitude: WebTemplateInput) -> WebTemplateInput {
    let mut validation = WebTemplateValidation::default();
    if let Some(CPrimitive::CReal(real)) = primitive_under(co, "magnitude") {
        validation.range = real.range.as_ref().and_then(decimal_range);
        magnitude.default_value = real
            .assumed_value
            .filter(|v| real.range.as_ref().is_none_or(|iv| real_admits(iv, *v)))
            .map(|v| default_string(&v));
    }
    if let Some(CPrimitive::CInteger(whole)) = primitive_under(co, "precision") {
        validation.precision = whole.range.as_ref().and_then(int_range);
    }
    magnitude.validation = (!validation.is_empty()).then_some(validation);
    magnitude
}

// ── DV_COUNT ─────────────────────────────────────────────────────────────────

fn count_input(co: &CObject) -> WebTemplateInput {
    let mut input = WebTemplateInput::new(WebTemplateInputType::Integer, None);
    if let Some(CPrimitive::CInteger(ci)) = primitive_under(co, "magnitude") {
        if let Some(range) = ci.range.as_ref().and_then(int_range) {
            input.validation = Some(WebTemplateValidation {
                range: Some(range),
                ..Default::default()
            });
        }
        input.default_value = ci
            .assumed_value
            .filter(|v| ci.list.is_empty() || ci.list.contains(v))
            .filter(|v| ci.range.as_ref().is_none_or(|iv| int_admits(iv, *v)))
            .map(|v| default_string(&v));
    }
    input
}

// ── DV_ORDINAL / DV_SCALE ────────────────────────────────────────────────────

fn ordinal_input(co: &CObject, labels: &dyn Labels, scale: bool) -> WebTemplateInput {
    let mut input = WebTemplateInput::new(WebTemplateInputType::CodedText, None);
    let assumed = match co {
        CObject::CDvOrdinal(ord) => {
            for entry in &ord.list {
                let mut cv = symbol_value(&entry.symbol, labels);
                if scale {
                    cv.scale = Some(f64::from(entry.value));
                } else {
                    cv.ordinal = Some(entry.value);
                }
                input.list.push(cv);
            }
            ord.assumed_value.as_ref().map(|a| &a.symbol)
        }
        CObject::CDvScale(sc) => {
            for entry in &sc.list {
                let mut cv = symbol_value(&entry.symbol, labels);
                cv.scale = Some(entry.value);
                input.list.push(cv);
            }
            sc.assumed_value.as_ref().map(|a| &a.symbol)
        }
        _ => {
            push_generic_ordinal_codes(co, labels, &mut input);
            return input;
        }
    };
    let listed: Vec<String> = input.list.iter().map(|cv| cv.value.clone()).collect();
    input.default_value = assumed_code(
        None,
        assumed.map(|s| s.code().code_string.as_str()),
        &listed,
    );
    input
}

/// The option an ordinal or scale symbol stands for, labelled with its own
/// text where it has one.
fn symbol_value(symbol: &OrdinalSymbol, labels: &dyn Labels) -> WebTemplateCodedValue {
    let code = symbol.code();
    let mut cv = coded_value(&code.terminology_id.value, &code.code_string, labels, None);
    if let Some(text) = symbol.text() {
        cv.label = Some(text.to_owned());
    }
    cv
}

/// The coded values of the generic `C_COMPLEX_OBJECT` ordinal/scale form.
///
/// A template that writes no `C_DV_SCALE` (an ITS-XML extension AOM 1.4 does
/// not define) constrains `symbol.defining_code` alone: its code list becomes
/// the coded `list`, with no paired numeric.
fn push_generic_ordinal_codes(co: &CObject, labels: &dyn Labels, input: &mut WebTemplateInput) {
    for symbol_child in attr_children(co, "symbol") {
        for dc_child in attr_children(symbol_child, "defining_code") {
            let CObject::CCodePhrase(cp) = dc_child else {
                continue;
            };
            let term = cp.terminology_id.as_ref().map(|t| t.value.clone());
            for code in &cp.code_list {
                let cv = coded_value(term.as_deref().unwrap_or("local"), code, labels, None);
                if let Some(t) = &term
                    && !t.is_empty()
                    && t != "local"
                {
                    input.terminology = Some(t.clone());
                }
                input.list.push(cv);
            }
            if input.default_value.is_none() {
                input.default_value = assumed_code(
                    term.as_deref(),
                    cp.assumed_value.as_ref().map(|a| a.code_string.as_str()),
                    &cp.code_list,
                );
            }
        }
    }
}

// ── DV_BOOLEAN ───────────────────────────────────────────────────────────────

fn boolean_input(co: &CObject) -> WebTemplateInput {
    let mut input = WebTemplateInput::new(WebTemplateInputType::Boolean, None);
    if let Some(CPrimitive::CBoolean(cb)) = primitive_under(co, "value") {
        if cb.false_valid && !cb.true_valid {
            input.list.push(WebTemplateCodedValue::new(
                "false",
                Some("false".to_owned()),
            ));
        } else if cb.true_valid && !cb.false_valid {
            input
                .list
                .push(WebTemplateCodedValue::new("true", Some("true".to_owned())));
        }
        input.default_value = cb
            .assumed_value
            .filter(|v| if *v { cb.true_valid } else { cb.false_valid })
            .map(|v| default_string(&v));
    }
    input
}

// ── temporal (DATE / DATETIME / TIME) ────────────────────────────────────────

/// What the dates, times or durations constrained on `value` admit.
pub(super) fn times(co: &CObject) -> Vec<WebTemplateTimes> {
    let one = |primitive: &CPrimitive| {
        let (pattern, range) = match primitive {
            CPrimitive::CDate(c) => (&c.pattern, c.range.as_ref().and_then(|iv| ends!(iv, range))),
            CPrimitive::CDateTime(c) => {
                (&c.pattern, c.range.as_ref().and_then(|iv| ends!(iv, range)))
            }
            CPrimitive::CTime(c) => (&c.pattern, c.range.as_ref().and_then(|iv| ends!(iv, range))),
            CPrimitive::CDuration(c) => {
                (&c.pattern, c.range.as_ref().and_then(|iv| ends!(iv, range)))
            }
            _ => return None,
        };
        Some(WebTemplateTimes {
            pattern: pattern.clone(),
            ranges: range.into_iter().collect(),
        })
    };
    limits::any_time(primitives_under(co, "value").filter_map(one).collect())
}

fn temporal_input(co: &CObject, ty: WebTemplateInputType) -> WebTemplateInput {
    let assumed = match primitive_under(co, "value") {
        Some(CPrimitive::CDate(c)) => c.assumed_value.as_deref(),
        Some(CPrimitive::CDateTime(c)) => c.assumed_value.as_deref(),
        Some(CPrimitive::CTime(c)) => c.assumed_value.as_deref(),
        _ => None,
    };
    time_input(ty, times(co), assumed.map(|v| default_string(&v)))
}

/// The input of a date or a time that `times` constrains. It carries one constraint of one
/// range; any others are the node's `times`.
pub(super) fn time_input(
    ty: WebTemplateInputType,
    times: Vec<WebTemplateTimes>,
    default_value: Option<serde_json::Value>,
) -> WebTemplateInput {
    let mut input = WebTemplateInput::new(ty, None);
    let validation = WebTemplateValidation {
        pattern: limits::sole_pattern(&times),
        range: match times.as_slice() {
            [only] if only.ranges.len() == 1 => only.ranges.first().cloned(),
            _ => None,
        },
        ..Default::default()
    };
    input.validation = (!validation.is_empty()).then_some(validation);
    input.default_value = default_value;
    input
}

// ── DV_DURATION ──────────────────────────────────────────────────────────────

/// The `DV_DURATION` per-field input order (note DAY precedes WEEK). No openEHR
/// spec governs the per-field split or its order — our own design/extension.
const DURATION_FIELDS: [(&str, char); 7] = [
    ("year", 'Y'),
    ("month", 'M'),
    ("day", 'D'),
    ("week", 'W'),
    ("hour", 'H'),
    ("minute", 'm'),
    ("second", 'S'),
];

/// The per-field inputs of a `DV_DURATION` nothing constrains.
pub(super) fn open_duration_inputs() -> Vec<WebTemplateInput> {
    DURATION_FIELDS
        .iter()
        .map(|(name, _)| WebTemplateInput::new(WebTemplateInputType::Integer, Some(name)))
        .collect()
}

/// The per-field `DV_DURATION` inputs, each field's `defaultValue` taken from
/// the matching component of the constraint's assumed ISO 8601 duration.
fn duration_inputs(co: &CObject) -> Vec<WebTemplateInput> {
    let assumed = match primitive_under(co, "value") {
        Some(CPrimitive::CDuration(d)) => d
            .assumed_value
            .clone()
            .map(|value| Iso8601Duration { value }),
        _ => None,
    };
    let pattern = limits::sole_pattern(&times(co));
    let allowed = duration_allowed_fields(pattern.as_deref());
    DURATION_FIELDS
        .iter()
        .filter(|(name, _)| allowed.contains(name))
        .map(|(name, _)| {
            let mut input = WebTemplateInput::new(WebTemplateInputType::Integer, Some(name));
            input.default_value = assumed
                .as_ref()
                .and_then(|d| duration_component(d, name))
                .map(|v| default_string(&v));
            input
        })
        .collect()
}

/// The count of one named field of a duration, or `None` when it does not parse.
fn duration_component(duration: &Iso8601Duration, field: &str) -> Option<u64> {
    match field {
        "year" => duration.years(),
        "month" => duration.months(),
        "week" => duration.weeks(),
        "day" => duration.days(),
        "hour" => duration.hours(),
        "minute" => duration.minutes(),
        "second" => duration.seconds(),
        _ => None,
    }
}

/// The duration fields allowed by an ISO-8601 duration pattern (a `P…` string
/// with `?`/`{n}` occurrence markers); all fields when there is no pattern. ADL 2 writes the
/// fields in either case (`Pwd`, AM `ADL2/master04.5-cadl_primitive_types.adoc`).
pub(crate) fn duration_allowed_fields(pattern: Option<&str>) -> Vec<&'static str> {
    let Some(pattern) = pattern else {
        return DURATION_FIELDS.iter().map(|(n, _)| *n).collect();
    };
    // Time-part letters follow `T`; `M` before `T` is month, after is minute.
    let mut in_time = false;
    let mut allowed = Vec::new();
    for ch in pattern.chars() {
        match ch.to_ascii_uppercase() {
            'T' => in_time = true,
            'Y' => allowed.push("year"),
            'M' => allowed.push(if in_time { "minute" } else { "month" }),
            'W' => allowed.push("week"),
            'D' => allowed.push("day"),
            'H' => allowed.push("hour"),
            'S' => allowed.push("second"),
            _ => {}
        }
    }
    if allowed.is_empty() {
        DURATION_FIELDS.iter().map(|(n, _)| *n).collect()
    } else {
        allowed
    }
}

// ── DV_PROPORTION ────────────────────────────────────────────────────────────

pub(crate) const PROPORTION_KINDS: [&str; 5] = [
    "ratio",
    "unitary",
    "percent",
    "fraction",
    "integer_fraction",
];

fn proportion_inputs(co: &CObject, proportion_types: &mut Vec<String>) -> Vec<WebTemplateInput> {
    let kinds: Option<Vec<i32>> = primitives_under(co, "type")
        .map(|primitive| match primitive {
            CPrimitive::CInteger(ci) if !ci.list.is_empty() => Some(ci.list.clone()),
            CPrimitive::CInteger(ci) => {
                let range = ci.range.as_ref()?;
                Some((0..5).filter(|kind| int_admits(range, *kind)).collect())
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(|kinds| kinds.concat());
    let type_codes = kinds.unwrap_or_default();
    let is_integral = matches!(primitive_under(co, "is_integral"),
        Some(CPrimitive::CBoolean(b)) if b.true_valid && !b.false_valid);

    *proportion_types = if type_codes.is_empty() {
        PROPORTION_KINDS.iter().map(|s| (*s).to_owned()).collect()
    } else {
        type_codes
            .iter()
            .filter_map(|c| PROPORTION_KINDS.get(usize::try_from(*c).unwrap_or(usize::MAX)))
            .map(|s| (*s).to_owned())
            .collect()
    };

    ["numerator", "denominator"]
        .into_iter()
        .map(|suffix| proportion_part(co, suffix, is_integral))
        .collect()
}

fn proportion_part(co: &CObject, suffix: &str, is_integral: bool) -> WebTemplateInput {
    let ty = if is_integral {
        WebTemplateInputType::Integer
    } else {
        WebTemplateInputType::Decimal
    };
    let mut input = WebTemplateInput::new(ty, Some(suffix));
    let mut validation = WebTemplateValidation::default();
    if let Some(CPrimitive::CReal(cr)) = primitive_under(co, suffix) {
        validation.range = cr.range.as_ref().and_then(decimal_range);
        input.default_value = cr
            .assumed_value
            .filter(|v| cr.range.as_ref().is_none_or(|iv| real_admits(iv, *v)))
            .map(|v| default_string(&v));
    }
    // NOTE: RM `dv_proportion.adoc`: `precision` is that of the numerator and the denominator.
    if let Some(CPrimitive::CInteger(ci)) = primitive_under(co, "precision") {
        validation.precision = ci.range.as_ref().and_then(int_range);
    }
    input.validation = (!validation.is_empty()).then_some(validation);
    input
}

// ── opt14 CObject navigation ─────────────────────────────────────────────────

pub(crate) fn attributes(co: &CObject) -> &[CAttribute] {
    match co {
        CObject::CComplexObject(c) => &c.attributes,
        CObject::CArchetypeRoot(c) => &c.attributes,
        CObject::TComplexObject(c) => &c.attributes,
        _ => &[],
    }
}

pub(crate) fn attr_children<'a>(co: &'a CObject, name: &str) -> impl Iterator<Item = &'a CObject> {
    attributes(co)
        .iter()
        .filter(move |a| attribute_name(a) == name)
        .flat_map(attribute_children)
}

pub(crate) fn attribute_name(a: &CAttribute) -> &str {
    match a {
        CAttribute::CSingleAttribute(s) => &s.rm_attribute_name,
        CAttribute::CMultipleAttribute(m) => &m.rm_attribute_name,
    }
}

pub(crate) fn attribute_children(a: &CAttribute) -> &[CObject] {
    match a {
        CAttribute::CSingleAttribute(s) => &s.children,
        CAttribute::CMultipleAttribute(m) => &m.children,
    }
}

/// The `C_PRIMITIVE`s constrained under the named attribute.
pub(crate) fn primitives_under<'a>(
    co: &'a CObject,
    name: &str,
) -> impl Iterator<Item = &'a CPrimitive> {
    attr_children(co, name).filter_map(|child| match child {
        CObject::CPrimitiveObject(p) => p.item.as_deref(),
        _ => None,
    })
}

/// The `C_PRIMITIVE` under the named attribute when there is one alone; of several, each is
/// an alternative, and none speaks for the attribute.
pub(crate) fn primitive_under<'a>(co: &'a CObject, name: &str) -> Option<&'a CPrimitive> {
    let mut all = primitives_under(co, name);
    all.next().filter(|_| all.next().is_none())
}

/// The ranges of the numbers under the named attribute when it has several objects, a list
/// standing as one range per number; none when one of the objects leaves the number open.
pub(crate) fn alternative_ranges(co: &CObject, name: &str) -> Vec<WebTemplateRange> {
    let several: Vec<&CPrimitive> = primitives_under(co, name).collect();
    if several.len() < 2 {
        return Vec::new();
    }
    let each = several.into_iter().map(|primitive| match primitive {
        CPrimitive::CInteger(ci) if !ci.list.is_empty() => {
            ci.list.iter().map(|n| exactly(*n)).collect()
        }
        CPrimitive::CReal(cr) if !cr.list.is_empty() => {
            cr.list.iter().map(|n| exactly(*n)).collect()
        }
        CPrimitive::CInteger(ci) => ci.range.as_ref().and_then(int_range).map(|r| vec![r]),
        CPrimitive::CReal(cr) => cr.range.as_ref().and_then(decimal_range).map(|r| vec![r]),
        _ => None,
    });
    let ranges: Option<Vec<Vec<_>>> = each.collect();
    ranges.unwrap_or_default().concat()
}

/// The range that holds `number` alone.
fn exactly<T: Copy + Into<serde_json::Value>>(number: T) -> Option<WebTemplateRange> {
    limits::range((Some(number), true), (Some(number), true))
}

/// The `C_CODE_PHRASE`/`C_CODE_REFERENCE` children under the named attribute.
fn code_phrases_under<'a>(co: &'a CObject, name: &str) -> Vec<&'a CObject> {
    attr_children(co, name)
        .filter(|c| matches!(c, CObject::CCodePhrase(_) | CObject::CCodeReference(_)))
        .collect()
}

// ── range helpers ────────────────────────────────────────────────────────────

/// Whether a real interval admits `value`, as [`admits`] reads its bounds.
fn real_admits(iv: &Intervalofreal, value: f64) -> bool {
    admits(
        value,
        (iv.lower, iv.lower_unbounded, iv.lower_included),
        (iv.upper, iv.upper_unbounded, iv.upper_included),
    )
}

/// Whether an integer interval admits `value`, as [`admits`] reads its bounds.
fn int_admits(iv: &Intervalofinteger, value: i32) -> bool {
    admits(
        value,
        (iv.lower, iv.lower_unbounded, iv.lower_included),
        (iv.upper, iv.upper_unbounded, iv.upper_included),
    )
}

/// Whether `value` lies between two bounds, each its value, whether it is
/// unbounded, and whether it is included.
///
/// An absent or unbounded side admits everything, and an absent `*_included`
/// reads as included.
fn admits<T: Copy + PartialOrd>(
    value: T,
    (lower, lower_unbounded, lower_included): (Option<T>, bool, Option<bool>),
    (upper, upper_unbounded, upper_included): (Option<T>, bool, Option<bool>),
) -> bool {
    let above = lower_unbounded
        || lower.is_none_or(|lower| {
            if lower_included == Some(false) {
                value > lower
            } else {
                value >= lower
            }
        });
    let below = upper_unbounded
        || upper.is_none_or(|upper| {
            if upper_included == Some(false) {
                value < upper
            } else {
                value <= upper
            }
        });
    above && below
}

/// The range of whole numbers `iv` holds.
fn int_range(iv: &Intervalofinteger) -> Option<WebTemplateRange> {
    ends!(iv, whole_range)
}

/// The range of decimal numbers `iv` holds.
fn decimal_range(iv: &Intervalofreal) -> Option<WebTemplateRange> {
    ends!(iv, range)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod default_value_tests;
