// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a caller is told of a record its subject restricted (Regulation (EU)
//! 2025/327, Art. 8 and 10): over every kind of caller, purpose, reason, care,
//! default and controller rule, a refusal reads as for the same record without
//! the restriction, and the data read as absent only where that one is served.

use serde_json::{Value, json};

use ferroehr::access_eval::procedure::{Caller, Outcome};
use ferroehr::access_eval::scope::Item;
use openehr_rm::draft::access_control::terminology::{CallerKind, Refusal};

use super::{
    CATEGORIES, Case, GUARDIAN, NURSE, OBJECT, OTHER, PURPOSE, caller, coded, directive, object,
    performing, policy, read, rule, settings,
};

/// Every kind of caller a restriction or an opt-out may bind, and those it
/// does not.
fn callers() -> Vec<(&'static str, Caller)> {
    vec![
        (
            "a nurse",
            performing(CallerKind::Professional, NURSE, "nurse"),
        ),
        (
            "a professional of no role",
            caller(CallerKind::Professional, NURSE),
        ),
        ("a system", caller(CallerKind::System, NURSE)),
        (
            "an access service",
            caller(CallerKind::AccessService, NURSE),
        ),
        (
            "a representative",
            caller(CallerKind::Representative, GUARDIAN),
        ),
    ]
}

/// The controller's policies: with and without a care relationship and a
/// purpose required, a deny rule of the nurse with its legal ground, and an
/// emergency justification.
fn policies() -> Vec<(String, Value)> {
    let deny = rule(
        "deny",
        &json!({ "applies_to": [{ "role": coded("urn:example:roles", "nurse") }],
                 "legal_grounds": [coded(CATEGORIES, "statute")] }),
    );
    let emergency = json!([{ "_type": "ACCESS_JUSTIFICATION", "emergency": true,
        "purposes": [coded(PURPOSE, "ETREAT")] }]);
    let mut all = Vec::new();
    for care in [false, true] {
        for purpose in [false, true] {
            for rules in [json!(null), json!([deny])] {
                let mut members = json!({ "care_relationship_required": care,
                    "purpose_required": purpose, "justifications": emergency });
                if !rules.is_null() {
                    members["rules"] = rules.clone();
                }
                all.push((
                    format!(
                        "care {care}, purpose {purpose}, a rule {}",
                        !rules.is_null()
                    ),
                    members,
                ));
            }
        }
    }
    all
}

/// The directives by which a subject hides data: all of it or one template,
/// with and without the emergency override, and the opt-out.
fn hiding() -> Vec<(&'static str, Value)> {
    let part = json!([{ "templates": ["psych_note.v1"] }]);
    vec![
        ("all", directive("restriction", "deny", &json!({}))),
        (
            "all, but in an emergency",
            directive(
                "restriction",
                "deny",
                &json!({ "emergency_override": true }),
            ),
        ),
        (
            "a part",
            directive("restriction", "deny", &json!({ "data": part })),
        ),
        ("an opt-out", directive("opt_out", "deny", &json!({}))),
    ]
}

#[test]
fn a_refusal_reads_as_for_a_record_nobody_restricted() {
    let items = [
        ("the EHR", Item::Ehr),
        ("a hidden object", object(OBJECT, Some("psych_note.v1"))),
        ("another object", object(OTHER, Some("lab_hiv.v1"))),
    ];
    let (mut same, mut absent) = (0_usize, 0_usize);
    for (named, caller) in callers() {
        for (required, members) in policies() {
            for (hides, directive) in hiding() {
                for default in ["open", "restricted", "consent_required"] {
                    for cared in [false, true] {
                        for purpose in [None, Some("TREAT"), Some("ETREAT")] {
                            for reasoned in [false, true] {
                                let case = |directives: &[Value]| Case {
                                    cared,
                                    policy: Some(policy(&members)),
                                    ..Case::of(settings(default, directives, &[], &[]))
                                };
                                let mut asked = read(purpose);
                                asked.reasoned = reasoned;
                                let ordinary = case(&[]).verdict(&caller, asked);
                                let hidden =
                                    case(std::slice::from_ref(&directive)).verdict(&caller, asked);
                                for (which, item) in &items {
                                    let at = format!(
                                        "{named}, {required}, hides {hides}, {default}, cared \
                                         {cared}, {purpose:?}, reason {reasoned}: {which}"
                                    );
                                    let told = hidden.answer(item);
                                    let decided = hidden.outcome(item);
                                    let plain = ordinary.answer(item);
                                    assert_eq!(plain.outcome, ordinary.outcome(item), "{at}");
                                    match plain.outcome {
                                        Outcome::Refused(refusal) => {
                                            assert_eq!(told.outcome, plain.outcome, "{at}");
                                            assert_ne!(decided, Outcome::Admit, "{at}");
                                            if refusal == Refusal::PolicyDenied {
                                                assert_eq!(
                                                    told.rule.map(|rule| &rule.by),
                                                    plain.rule.map(|rule| &rule.by),
                                                    "{at}: the grounds"
                                                );
                                            }
                                            same += usize::from(decided != plain.outcome);
                                        }
                                        Outcome::Admit | Outcome::Absent(_) => {
                                            assert_eq!(told.outcome, decided, "{at}");
                                            absent += usize::from(decided != Outcome::Admit);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // Both halves of the rule were met, so neither assertion stood idle.
    assert_ne!(same, 0, "no hidden refusal");
    assert_ne!(absent, 0, "nothing read as absent");
}
