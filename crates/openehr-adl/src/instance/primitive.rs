// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `valid_value` of each `C_PRIMITIVE_OBJECT` descendant over a canonical-JSON
//! value (`AOM2/master04.2` §Primitive Types; `ADL2/master04.5`).

#![expect(
    clippy::disallowed_types,
    reason = "the instance is openEHR canonical JSON by definition (ITS-JSON), walked against a \
              class table for any class model, so serde_json::Value IS the subject matter (#1694)"
)]

use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_terminology_code::CTerminologyCode;
use openehr_am::v2_4::aom2::constraint_model::primitive::constraint_status::ConstraintStatus;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use openehr_base::prelude::Interval;
use serde_json::Value;

use super::temporal;
use crate::aom::interval::real_interval_contains;
use crate::odin::{regex_inner, regex_of};

/// The terminology id an archetype-local code carries in data (`ADL2/master08`).
const LOCAL: &str = "local";

/// The assumed primitive type a primitive node constrains, for messages.
pub(super) fn type_label(node: &CObject) -> &'static str {
    match node {
        CObject::CBoolean(_) => "Boolean",
        CObject::CInteger(_) => "Integer",
        CObject::CReal(_) => "Real",
        CObject::CString(_) => "String",
        CObject::CTerminologyCode(_) => "Terminology_code",
        CObject::CDate(_) => "Date",
        CObject::CTime(_) => "Time",
        CObject::CDateTime(_) => "Date_time",
        CObject::CDuration(_) => "Duration",
        CObject::ArchetypeSlot(_)
        | CObject::CComplexObject(_)
        | CObject::CComplexObjectProxy(_) => "object",
    }
}

/// Whether the JSON kind of `value` is the one the primitive `node` constrains
/// (`AOM2/master04.2` §RM Primitive Type Equivalences).
pub(super) fn kind_admits(value: &Value, node: &CObject) -> bool {
    match node {
        CObject::CBoolean(_) => value.is_boolean(),
        CObject::CInteger(_) => value.is_i64() || value.is_u64(),
        CObject::CReal(_) => value.is_number(),
        CObject::CString(_)
        | CObject::CDate(_)
        | CObject::CTime(_)
        | CObject::CDateTime(_)
        | CObject::CDuration(_) => value.is_string(),
        CObject::CTerminologyCode(_) => code_of(value).is_some(),
        CObject::ArchetypeSlot(_)
        | CObject::CComplexObject(_)
        | CObject::CComplexObjectProxy(_) => false,
    }
}

/// The violation of the primitive `node` by `value`, or `None` when it is
/// valid; `terminology` resolves a local value set.
pub(super) fn violation(
    value: &Value,
    node: &CObject,
    terminology: &ArchetypeTerminology,
) -> Option<String> {
    match node {
        CObject::CBoolean(c) => {
            let v = value.as_bool()?;
            let allowed = c.constraint.as_deref().unwrap_or_default();
            (!allowed.is_empty() && !allowed.contains(&v))
                .then(|| format!("{v} is not one of {allowed:?}"))
        }
        CObject::CInteger(c) => {
            let v = value.as_i64()?;
            let ranges = c.constraint.as_deref().unwrap_or_default();
            (!ranges.is_empty() && !ranges.iter().any(|iv| integer_in(iv, v)))
                .then(|| format!("{v} is outside the permitted integer values"))
        }
        CObject::CReal(c) => {
            let v = value.as_f64()?;
            let ranges = c.constraint.as_deref().unwrap_or_default();
            (!ranges.is_empty() && !ranges.iter().any(|iv| real_interval_contains(iv, v)))
                .then(|| format!("{v} is outside the permitted real values"))
        }
        CObject::CString(c) => {
            string_violation(value.as_str()?, c.constraint.as_deref().unwrap_or_default())
        }
        CObject::CDate(c) => temporal::date(value.as_str()?, c),
        CObject::CTime(c) => temporal::time(value.as_str()?, c),
        CObject::CDateTime(c) => temporal::date_time(value.as_str()?, c),
        CObject::CDuration(c) => temporal::duration(value.as_str()?, c),
        CObject::CTerminologyCode(c) => code_violation(value, c, terminology),
        CObject::ArchetypeSlot(_)
        | CObject::CComplexObject(_)
        | CObject::CComplexObjectProxy(_) => None,
    }
}

/// Whether the integer interval `iv` holds `v`, which may lie outside `i32`.
fn integer_in(iv: &Interval<i32>, v: i64) -> bool {
    match i32::try_from(v) {
        Ok(v) => iv.has(&v),
        Err(_) if v > 0 => iv.upper_unbounded() && iv.lower().is_none_or(|lo| v >= i64::from(*lo)),
        Err(_) => iv.lower_unbounded() && iv.upper().is_none_or(|hi| v <= i64::from(*hi)),
    }
}

/// The `C_STRING` violation of `v`: one delimited regex matched against the
/// whole string, else a case-sensitive list (`ADL2/master04.5` §Constraints on
/// String).
fn string_violation(v: &str, constraint: &[String]) -> Option<String> {
    if constraint.is_empty() {
        return None;
    }
    if let Some(delimited) = regex_of(constraint) {
        let pattern = regex_inner(delimited);
        return match regex::Regex::new(&format!("^(?:{pattern})$")) {
            Ok(re) if re.is_match(v) => None,
            Ok(_) => Some(format!("{v:?} does not match {delimited}")),
            Err(e) => Some(format!(
                "the template's regex {delimited} does not compile: {e}"
            )),
        };
    }
    (!constraint.iter().any(|s| s == v)).then(|| format!("{v:?} is not one of {constraint:?}"))
}

/// The terminology id and code of a `CODE_PHRASE` or `Terminology_code` value.
fn code_of(value: &Value) -> Option<(Option<&str>, &str)> {
    let code = value.get("code_string").and_then(Value::as_str)?;
    let terminology = value.get("terminology_id").and_then(|t| match t {
        Value::String(s) => Some(s.as_str()),
        other => other.get("value").and_then(Value::as_str),
    });
    Some((terminology, code))
}

/// The `C_TERMINOLOGY_CODE` violation of `value`.
///
/// Only a required constraint binds (`AOM2/master04.2` §Constraint Strengths).
/// An at-code admits itself and an ac-code the members of its local value set,
/// both in the `local` terminology. A code of another terminology is admitted
/// only where the archetype binds an admitted code to that terminology, and is
/// then left to a terminology service, as is an ac-code with no local value set
/// (§Terminology Code Resolution).
fn code_violation(
    value: &Value,
    c: &CTerminologyCode,
    terminology: &ArchetypeTerminology,
) -> Option<String> {
    if c.constraint_status
        .as_ref()
        .is_some_and(|s| *s != ConstraintStatus::Required)
    {
        return None;
    }
    let (term_id, code) = code_of(value)?;
    let constraint = c.constraint.as_str();
    let admitted: Vec<&str> = if constraint.starts_with("ac") {
        let set = terminology.value_sets.as_ref()?.get(constraint)?;
        set.members.iter().map(String::as_str).collect()
    } else {
        vec![constraint]
    };
    match term_id {
        None | Some(LOCAL) => (!admitted.contains(&code))
            .then(|| format!("code {code} is not admitted by {constraint}")),
        Some(other) => {
            let bound = terminology
                .term_bindings
                .as_ref()
                .and_then(|b| b.get(other))
                .is_some_and(|codes| {
                    codes
                        .keys()
                        .any(|k| k == constraint || admitted.contains(&k.as_str()))
                });
            (!bound).then(|| {
                format!("code {other}::{code} is not admitted by {constraint}, which binds no {other} code")
            })
        }
    }
}
