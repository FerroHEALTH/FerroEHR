// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Expression Language evaluator over a test data context.

use std::sync::Arc;

use openehr_lang::v1_1::el::ast::parse_expression;
use openehr_lang::v1_1::el::check::check;
use openehr_lang::v1_1::el::eval::evaluate;
use openehr_lang::v1_1::el::types::{ElType, Scope, TypeEnv};
use openehr_lang::v1_1::el::value::{
    ElEvalError, ElEvalErrorKind, ElObject, ElValue, ValueEnv, ValueScope,
};

/// A model instance the context hands out.
struct Patient {
    name: &'static str,
}

/// A data context: `t` and `f` are the Booleans, `u` is an absent Boolean,
/// `readings` a list of reals, `patient` a model instance.
struct Context {
    patient: ElObject,
}

impl Context {
    fn new() -> Self {
        Self {
            patient: ElObject::new("PATIENT", Arc::new(Patient { name: "Ada" })),
        }
    }
}

impl ValueEnv for Context {
    fn feature(
        &self,
        scope: ValueScope<'_>,
        name: &str,
        args: Option<&[Option<ElValue>]>,
        at: usize,
    ) -> Result<Option<ElValue>, ElEvalError> {
        let value = match (scope, name, args) {
            (ValueScope::Context, "t", None) => Some(ElValue::Boolean(true)),
            (ValueScope::Context, "f", None) => Some(ElValue::Boolean(false)),
            (ValueScope::Context, "u" | "missing", None) => None,
            (ValueScope::Context, "count", None) => Some(ElValue::Integer(7)),
            (ValueScope::Context, "weight", None) => Some(ElValue::Real(72.5)),
            (ValueScope::Context, "name", None) => Some(ElValue::String("Ada".to_owned())),
            (ValueScope::Context, "code", None) => {
                Some(ElValue::TerminologyCode("#high".to_owned()))
            }
            (ValueScope::Context, "readings", None) => Some(ElValue::List(vec![
                ElValue::Real(120.0),
                ElValue::Real(150.0),
            ])),
            (ValueScope::Context, "empty", None) => Some(ElValue::List(Vec::new())),
            (ValueScope::Context, "patient", None) => Some(ElValue::Object(self.patient.clone())),
            (ValueScope::Value(ElValue::Object(object)), "name", None) => object
                .downcast::<Patient>()
                .map(|patient| ElValue::String(patient.name.to_owned())),
            (ValueScope::Context, "double", Some([Some(ElValue::Integer(x))])) => {
                Some(ElValue::Integer(x * 2))
            }
            (ValueScope::Type("Env"), "current_date", None) => {
                Some(ElValue::Date("2026-12-09".to_owned()))
            }
            _ => {
                return Err(ElEvalError {
                    at,
                    kind: ElEvalErrorKind::Unresolved {
                        name: name.to_owned(),
                    },
                });
            }
        };
        Ok(value)
    }

    fn is_type(&self, name: &str) -> bool {
        name == "Env"
    }
}

/// The value of `src`, or the parse or evaluation error as text.
fn value_of(src: &str) -> Result<Option<ElValue>, String> {
    let expr = parse_expression(src).map_err(|e| format!("parse: {e}"))?;
    evaluate(&expr, &Context::new()).map_err(|e| format!("{:?}", e.kind))
}

fn yields(src: &str, expected: &ElValue) {
    assert_eq!(value_of(src), Ok(Some(expected.clone())), "{src}");
}

fn boolean(src: &str) -> Option<bool> {
    match value_of(src) {
        Ok(Some(ElValue::Boolean(held))) => Some(held),
        _ => None,
    }
}

/// The kind of the evaluation error `src` raises.
fn failure(src: &str) -> Option<ElEvalErrorKind> {
    let expr = parse_expression(src).ok()?;
    evaluate(&expr, &Context::new()).err().map(|e| e.kind)
}

#[test]
fn the_logical_operators_are_kleene_three_valued() {
    // The crate's own reading of an absent operand: unknown, with Kleene's
    // strong tables; `u` is absent.
    let table = [
        ("not u", None),
        ("t and u", None),
        ("f and u", Some(false)),
        ("u and f", Some(false)),
        ("u and u", None),
        ("t or u", Some(true)),
        ("u or t", Some(true)),
        ("f or u", None),
        ("t xor u", None),
        ("u xor f", None),
        ("f implies u", Some(true)),
        ("u implies t", Some(true)),
        ("t implies u", None),
        ("u implies f", None),
    ];
    for (src, expected) in table {
        assert_eq!(value_of(src), Ok(expected.map(ElValue::Boolean)), "{src}");
    }
    // Two known operands follow the BASE `Boolean` functions.
    for (src, expected) in [
        ("t and f", false),
        ("t or f", true),
        ("t xor f", true),
        ("t xor t", false),
        ("t implies f", false),
        ("not f", true),
    ] {
        assert_eq!(boolean(src), Some(expected), "{src}");
    }
}

#[test]
fn a_decided_logical_operator_skips_its_right_operand() {
    // The right operand would divide by zero.
    assert_eq!(boolean("f and 1 / 0 > 1"), Some(false));
    assert_eq!(boolean("t or 1 / 0 > 1"), Some(true));
    assert_eq!(boolean("f implies 1 / 0 > 1"), Some(true));
    assert!(matches!(
        failure("t and 1 / 0 > 1"),
        Some(ElEvalErrorKind::DivisionByZero { .. })
    ));
}

#[test]
fn unknown_spreads_through_the_other_operators() {
    for src in [
        "missing + 1",
        "missing = 1",
        "missing < 1",
        "missing matches {1}",
        "missing ? 1 : 2",
        "missing.name",
        "[missing, 1]",
    ] {
        assert_eq!(value_of(src).ok(), Some(None), "{src}");
    }
    // `∃` answers whether a value is there.
    assert_eq!(boolean("\u{2203} missing"), Some(false));
    assert_eq!(boolean("\u{2203} name"), Some(true));
}

#[test]
fn arithmetic_follows_the_foundation_functions() {
    yields("100 - 5", &ElValue::Integer(95));
    yields("count * 2 + 1", &ElValue::Integer(15));
    yields("count + 0.5", &ElValue::Real(7.5));
    // BASE `Integer.divide` and `exponent` return a `Double`.
    yields("7 / 2", &ElValue::Double(3.5));
    yields("2 ^ 10", &ElValue::Double(1024.0));
    yields("1.5 / 2", &ElValue::Double(0.75));
    yields("-7 % 3", &ElValue::Integer(2));
    yields("name + \"!\"", &ElValue::String("Ada!".to_owned()));
    assert!(matches!(
        failure("1 / 0"),
        Some(ElEvalErrorKind::DivisionByZero { .. })
    ));
    assert!(matches!(
        failure("1.5 / 0"),
        Some(ElEvalErrorKind::DivisionByZero { .. })
    ));
    assert!(matches!(
        failure("5 % 0"),
        Some(ElEvalErrorKind::DivisionByZero { .. })
    ));
    assert!(matches!(
        failure("9223372036854775807 + 1"),
        Some(ElEvalErrorKind::Overflow { .. })
    ));
    assert!(matches!(
        failure("-8 ^ 0.5"),
        Some(ElEvalErrorKind::NotFinite { .. })
    ));
    assert!(matches!(
        failure("name - 1"),
        Some(ElEvalErrorKind::Operands { .. })
    ));
}

#[test]
fn the_numbers_have_the_foundation_sizes() {
    // BASE `foundation_types` §Primitive Types: `Integer` is 32-bit,
    // `Integer64` 64-bit, `Real` 32-bit and `Double` 64-bit.
    yields("2147483647", &ElValue::Integer(i32::MAX));
    yields("-2147483648", &ElValue::Integer(i32::MIN));
    yields("2147483648", &ElValue::Integer64(2_147_483_648));
    yields("-2147483649", &ElValue::Integer64(-2_147_483_649));
    yields("2147483648 + 1", &ElValue::Integer64(2_147_483_649));
    yields(
        "2147483647 + 2147483648",
        &ElValue::Integer64(4_294_967_295),
    );
    yields("2147483648 % 3", &ElValue::Integer64(2));
    yields("0.1", &ElValue::Real(0.1));
    yields("1.0e39", &ElValue::Double(1.0e39));
    yields(
        "0.1 + 1.0e39",
        &ElValue::Double(f64::from(0.1_f32) + 1.0e39),
    );
    // An `Integer64` and a `Real` meet at `Real`, where the half is lost.
    yields("2147483648 + 0.5", &ElValue::Real(2.0_f32.powi(31)));
    // An `Integer` result outside 32 bits overflows, as an `Integer64` one
    // outside 64 bits does.
    for src in [
        "2147483647 + 1",
        "-2147483648 - 1",
        "65536 * 65536",
        "-2147483648 % -1",
        "9223372036854775807 + 1",
    ] {
        assert!(
            matches!(failure(src), Some(ElEvalErrorKind::Overflow { .. })),
            "{src}"
        );
    }
    // A `Real` result outside binary32 has no finite result.
    assert!(matches!(
        failure("3.0e38 * 2.0"),
        Some(ElEvalErrorKind::NotFinite { .. })
    ));
    // Numbers of different sizes compare by value.
    assert_eq!(boolean("2147483648 > 2147483647"), Some(true));
    assert_eq!(boolean("2147483648 = 2147483648.0"), Some(true));
    assert_eq!(boolean("1 = 1.0e39"), Some(false));
}

#[test]
fn the_evaluator_gives_the_type_the_checker_gives() {
    struct NoNames;
    impl TypeEnv for NoNames {
        fn feature(&self, _: Scope<'_>, _: &str, _: Option<&[ElType]>) -> Option<ElType> {
            None
        }
    }
    let kind = |value: &ElValue| match value {
        ElValue::Integer(_) => ElType::Integer,
        ElValue::Integer64(_) => ElType::Integer64,
        ElValue::Real(_) => ElType::Real,
        ElValue::Double(_) => ElType::Double,
        _ => ElType::Any,
    };
    for src in [
        "1",
        "2147483648",
        "0.5",
        "1.0e39",
        "1 + 1",
        "1 + 2147483648",
        "1 + 0.5",
        "2147483648 * 0.5",
        "0.5 - 1.0e39",
        "7 / 2",
        "0.5 / 0.25",
        "2 ^ 3",
        "7 % 2",
        "2147483648 % 7",
    ] {
        let expr = parse_expression(src).expect("the source parses");
        let typed = check(&expr, &NoNames).expect("the source type-checks");
        let value = value_of(src)
            .expect("the source evaluates")
            .expect("the source has a value");
        assert_eq!(kind(&value), typed, "{src}");
    }
}

#[test]
fn a_transcendental_result_has_one_bit_pattern() {
    // `^` goes through the pure-Rust `libm`, so these bits hold on every
    // release target; a platform `pow` could differ in the last place.
    let bits = |src: &str| match value_of(src) {
        Ok(Some(ElValue::Double(value))) => Some(value.to_bits()),
        _ => None,
    };
    assert_eq!(bits("2 ^ 0.5"), Some(0x3FF6_A09E_667F_3BCD));
    assert_eq!(bits("10 ^ -2"), Some(0x3F84_7AE1_47AE_147B));
    // The literal `1.0001` is a `Real`, so the base is the binary32 nearest
    // to it, 1.000100016593933…, widened exactly to a `Double`.
    assert_eq!(bits("1.0001 ^ 10000"), Some(0x4005_BFAF_C42F_7690));
    assert_eq!(bits("9223372036854775807 / 3"), Some(0x43C5_5555_5555_5555));
}

#[test]
fn comparisons_order_what_the_foundation_orders() {
    for (src, expected) in [
        ("count = 7", true),
        ("count = 7.0", true),
        ("count != 8", true),
        ("count < weight", true),
        ("name > \"Ab\"", true),
        ("'a' < 'b'", true),
        ("2004-08-12 < 2004-08-13", true),
        ("PT1H > PT30M", true),
        ("code = #high", true),
        ("{1, 2} = {2, 1}", true),
        ("(1, 2) = (2, 1)", false),
        ("patient = patient", true),
    ] {
        assert_eq!(boolean(src), Some(expected), "{src}");
    }
    assert!(matches!(
        failure("code < code"),
        Some(ElEvalErrorKind::Incomparable)
    ));
    assert!(matches!(
        failure("t < f"),
        Some(ElEvalErrorKind::Incomparable)
    ));
}

#[test]
fn temporal_arithmetic_is_the_base_time_functions() {
    // BASE `Iso8601_date.add`, `subtract` and `diff`, and
    // `Iso8601_duration.add`, `multiply` and `divide`.
    yields("2004-08-12 + P1D", &ElValue::Date("2004-08-13".to_owned()));
    yields("2004-08-12 - P1D", &ElValue::Date("2004-08-11".to_owned()));
    yields(
        "2004-08-13 - 2004-08-12",
        &ElValue::Duration("P1D".to_owned()),
    );
    yields("12:00:00 + PT1H", &ElValue::Time("13:00:00".to_owned()));
    yields("PT1H + PT30M", &ElValue::Duration("PT1H30M".to_owned()));
    yields("PT1H * 2", &ElValue::Duration("PT2H".to_owned()));
    yields("PT1H / 2", &ElValue::Duration("PT30M".to_owned()));
    yields("Env.current_date", &ElValue::Date("2026-12-09".to_owned()));
    assert!(matches!(
        failure("2004-08 + P1D"),
        Some(ElEvalErrorKind::Undefined { .. })
    ));
}

#[test]
fn features_and_model_instances_come_from_the_context() {
    yields("patient.name", &ElValue::String("Ada".to_owned()));
    yields("double (21)", &ElValue::Integer(42));
    assert!(matches!(
        failure("nowhere"),
        Some(ElEvalErrorKind::Unresolved { .. })
    ));
}

#[test]
fn the_quantifiers_fold_three_valued() {
    assert_eq!(
        boolean("for_all r : readings \u{00A6} r > 100.0"),
        Some(true)
    );
    assert_eq!(
        boolean("for_all r : readings \u{00A6} r > 140.0"),
        Some(false)
    );
    assert_eq!(
        boolean("there_exists r : readings \u{00A6} r > 140.0"),
        Some(true)
    );
    assert_eq!(
        boolean("there_exists r : readings \u{00A6} r > 200.0"),
        Some(false)
    );
    assert_eq!(boolean("for_all r : empty \u{00A6} r > 1.0"), Some(true));
    assert_eq!(
        boolean("there_exists r : empty \u{00A6} r > 1.0"),
        Some(false)
    );
    // An unknown condition leaves `for_all` unknown unless one fails.
    assert_eq!(value_of("for_all r : readings \u{00A6} u").ok(), Some(None));
    assert_eq!(
        boolean("for_all r : readings \u{00A6} u and r > 140.0"),
        Some(false)
    );
    assert!(matches!(
        failure("for_all r : count \u{00A6} r > 1"),
        Some(ElEvalErrorKind::NotAContainer)
    ));
}

#[test]
fn ternaries_and_condition_tables_pick_the_first_branch_that_holds() {
    yields("count > 5 ? 1 : 0", &ElValue::Integer(1));
    yields("count > 9 ? 1 : 0", &ElValue::Integer(0));
    yields(
        "when\n====\ncount > 9 -> #a,\ncount > 5 -> #b,\n* -> #c\n====\n",
        &ElValue::TerminologyCode("#b".to_owned()),
    );
    yields(
        "when\n====\nf -> 1,\nf -> 2,\n* -> 3\n====\n",
        &ElValue::Integer(3),
    );
    // No branch holds and there is no `*`: no value.
    assert_eq!(
        value_of("when\n====\nf -> 1,\nf -> 2\n====\n").ok(),
        Some(None)
    );
    // An unknown condition before any that holds leaves the table unknown.
    assert_eq!(
        value_of("when\n====\nu -> 1,\nt -> 2\n====\n").ok(),
        Some(None)
    );
    assert!(matches!(
        failure("count ? 1 : 0"),
        Some(ElEvalErrorKind::NotBoolean)
    ));
}

#[test]
fn case_tables_test_their_subject_against_each_range() {
    let table = |subject: &str| {
        format!("case {subject} in\n====\n|>20|: 1,\n|10..20|: 0.75,\n|<10|: 0.5\n====\n")
    };
    yields(&table("25"), &ElValue::Integer(1));
    yields(&table("20"), &ElValue::Real(0.75));
    yields(&table("9.5"), &ElValue::Real(0.5));
    yields(
        "case code in\n====\n#normal: 1,\n#high: 2\n====\n",
        &ElValue::Integer(2),
    );
    yields(
        "case count in\n====\n(1, 2): 1,\n{7, 8}: 2,\n*: 3\n====\n",
        &ElValue::Integer(2),
    );
    yields(
        "case count in\n====\n1: 1,\n*: 3\n====\n",
        &ElValue::Integer(3),
    );
}

#[test]
fn matches_tests_membership_in_its_range() {
    for (src, expected) in [
        ("count matches {|0..10|}", true),
        ("count matches {|>7|}", false),
        ("count matches {|5 +/- 2|}", true),
        ("weight matches {|0.0..<72.5|}", false),
        ("count matches {1, 7}", true),
        ("code matches {#high, #low}", true),
        ("name matches {/A.a/}", true),
        ("name matches {/A/}", false),
        ("name matches {^[A-Z][a-z]+^}", true),
        ("2004-08-12 + P0D matches {yyyy-mm-dd}", true),
    ] {
        let rewritten = src.replace("2004-08-12 + P0D", "Env.current_date");
        assert_eq!(boolean(&rewritten), Some(expected), "{src}");
    }
}

#[test]
fn constraint_patterns_test_the_components_a_value_carries() {
    // ADL2 cADL patterns: letters require, `??` allows, `XX` prohibits.
    let holds = |value: &str, pattern: &str| {
        let src = format!("x matches {{{pattern}}}");
        let expr = parse_expression(&src).ok()?;
        let env = Single(value.to_owned());
        match evaluate(&expr, &env) {
            Ok(Some(ElValue::Boolean(held))) => Some(held),
            _ => None,
        }
    };
    assert_eq!(holds("D2004-08-12", "yyyy-mm-dd"), Some(true));
    assert_eq!(holds("D2004-08", "yyyy-mm-dd"), Some(false));
    assert_eq!(holds("D2004-08", "yyyy-mm-??"), Some(true));
    assert_eq!(holds("D2004-08-12", "yyyy-mm-XX"), Some(false));
    assert_eq!(holds("T10:30", "hh:mm:??"), Some(true));
    assert_eq!(holds("T10:30", "hh:mm:ss"), Some(false));
    assert_eq!(holds("PP1Y2M", "PYM"), Some(true));
    assert_eq!(holds("PP1Y2D", "PYM"), Some(false));
    assert_eq!(holds("PP2Y", "PY/|P1Y..P5Y|"), Some(true));
    assert_eq!(holds("PP9Y", "PY/|P1Y..P5Y|"), Some(false));
}

/// A context with one variable `x`: a date (`D…`), a time (`T…`) or a
/// duration (`P…`).
struct Single(String);

impl ValueEnv for Single {
    fn feature(
        &self,
        _scope: ValueScope<'_>,
        _name: &str,
        _args: Option<&[Option<ElValue>]>,
        _at: usize,
    ) -> Result<Option<ElValue>, ElEvalError> {
        let (kind, text) = self.0.split_at(1);
        Ok(Some(match kind {
            "D" => ElValue::Date(text.to_owned()),
            "T" => ElValue::Time(text.to_owned()),
            _ => ElValue::Duration(text.to_owned()),
        }))
    }
}

#[test]
fn an_invalid_regular_expression_is_a_typed_error() {
    assert!(matches!(
        failure("name matches {/(/}"),
        Some(ElEvalErrorKind::InvalidRegex { .. })
    ));
}
