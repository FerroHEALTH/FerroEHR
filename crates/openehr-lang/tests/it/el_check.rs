// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Expression Language type checker over a test environment.

use std::collections::BTreeMap;

use openehr_lang::v1_1::el::ast::parse_expression;
use openehr_lang::v1_1::el::check::{check, conforms};
use openehr_lang::v1_1::el::types::{ElType, ElTypeErrorKind, Scope, TypeEnv};

/// A data context of named variables, a few model features, and one model
/// type hierarchy (`DV_CODED_TEXT` conforms to `DV_TEXT`).
struct Context {
    variables: BTreeMap<&'static str, ElType>,
}

impl Context {
    fn new() -> Self {
        let variables = BTreeMap::from([
            ("flag", ElType::Boolean),
            ("other_flag", ElType::Boolean),
            ("count", ElType::Integer),
            ("big", ElType::Integer64),
            ("weight", ElType::Real),
            ("ratio", ElType::Double),
            ("name", ElType::String),
            ("initial", ElType::Character),
            ("birth", ElType::Date),
            ("seen", ElType::DateTime),
            ("at_time", ElType::Time),
            ("age", ElType::Duration),
            ("code", ElType::TerminologyCode),
            ("readings", ElType::List(Box::new(ElType::Real))),
            ("tags", ElType::Set(Box::new(ElType::String))),
            ("text", ElType::Model("DV_TEXT".to_owned())),
            ("coded", ElType::Model("DV_CODED_TEXT".to_owned())),
            ("Max_count", ElType::Integer),
        ]);
        Self { variables }
    }
}

impl TypeEnv for Context {
    fn feature(&self, scope: Scope<'_>, name: &str, args: Option<&[ElType]>) -> Option<ElType> {
        match (scope, name, args) {
            (Scope::Context, _, None) => self.variables.get(name).cloned(),
            (Scope::Context, "in_range", Some([ElType::TerminologyCode])) => Some(ElType::Boolean),
            (Scope::Value(ElType::Model(owner)), "value", None) if owner.starts_with("DV_") => {
                Some(ElType::String)
            }
            (Scope::Value(ElType::List(_)), "count", None) => Some(ElType::Integer),
            (Scope::Type("Env"), "current_date", None) => Some(ElType::Date),
            _ => None,
        }
    }

    fn bound_variable(&self, name: &str) -> Option<ElType> {
        (name == "heart_rate").then_some(ElType::Real)
    }

    fn self_type(&self) -> Option<ElType> {
        Some(ElType::Model("DV_TEXT".to_owned()))
    }

    fn is_type(&self, name: &str) -> bool {
        name == "Env"
    }

    fn model_conforms(&self, sub: &str, sup: &str) -> bool {
        sub == "DV_CODED_TEXT" && sup == "DV_TEXT"
    }
}

/// The type of `src`, or the parse or type error as text.
fn type_of(src: &str) -> Result<ElType, String> {
    let expr = parse_expression(src).map_err(|e| format!("parse: {e}"))?;
    check(&expr, &Context::new()).map_err(|e| format!("{:?}", e.kind))
}

fn accepts(src: &str, expected: &ElType) {
    assert_eq!(type_of(src), Ok(expected.clone()), "{src}");
}

/// The kind of the type error `src` raises, or `None` when it types.
fn refusal(src: &str) -> Option<ElTypeErrorKind> {
    let expr = parse_expression(src).ok()?;
    check(&expr, &Context::new()).err().map(|error| error.kind)
}

fn refuses(src: &str) -> ElTypeErrorKind {
    let kind = refusal(src);
    assert!(
        kind.is_some(),
        "{src} should be refused: {:?}",
        type_of(src)
    );
    kind.unwrap_or(ElTypeErrorKind::NoSuchVariable {
        name: "unreachable",
    })
}

#[test]
fn literals_take_their_foundation_types() {
    // LANG EL `master04-terminal_entities.adoc` §Literals.
    accepts("True", &ElType::Boolean);
    accepts("10", &ElType::Integer);
    accepts("5e09", &ElType::Integer64);
    accepts("10.0", &ElType::Real);
    accepts("22.5%", &ElType::Real);
    accepts("\"s\"", &ElType::String);
    accepts("'c'", &ElType::Character);
    accepts("2004-08-12", &ElType::Date);
    accepts("2004-08-12T12:00:59+0100", &ElType::DateTime);
    accepts("12:00:59", &ElType::Time);
    accepts("P2Y8M", &ElType::Duration);
    accepts("#snomed_ct::389086002", &ElType::TerminologyCode);
    accepts("(1, 2)", &ElType::List(Box::new(ElType::Integer)));
    accepts("{\"a\"}", &ElType::Set(Box::new(ElType::String)));
    accepts("[1.5, 2.5]", &ElType::Array(Box::new(ElType::Real)));
    accepts("|1..5|", &ElType::Interval(Box::new(ElType::Integer)));
    accepts("()", &ElType::List(Box::new(ElType::Any)));
    accepts(
        "[1, \"a\"]",
        &ElType::Tuple(vec![ElType::Integer, ElType::String]),
    );
}

#[test]
fn the_arithmetic_operators_follow_the_foundation_signatures() {
    // `+`, `-`, `*`: the wider numeric type (`master03-basics.adoc`
    // §Primitive Types, "Automatic type promotion from Integer to Real").
    accepts("count + 1", &ElType::Integer);
    accepts("count - big", &ElType::Integer64);
    accepts("count * weight", &ElType::Real);
    accepts("weight + ratio", &ElType::Double);
    // BASE `Integer.divide` and `exponent` return `Double`; `modulo` is
    // integral.
    accepts("count / 2", &ElType::Double);
    accepts("count ^ 2", &ElType::Double);
    accepts("count % 2", &ElType::Integer);
    accepts("big % count", &ElType::Integer64);
    for refused in [
        "count + flag",
        "name - name",
        "flag * 2",
        "name / 2",
        "weight % 2",
        "count ^ name",
    ] {
        assert!(
            matches!(refuses(refused), ElTypeErrorKind::Operands { .. }),
            "{refused}"
        );
    }
}

#[test]
fn the_string_and_temporal_operators_follow_the_el_table() {
    // `master05-expressions.adoc` §Primitive Operators, the second table.
    accepts("name + \"x\"", &ElType::String);
    accepts("birth + P1Y", &ElType::Date);
    accepts("birth - P1Y", &ElType::Date);
    accepts("birth - 2000-01-01", &ElType::Duration);
    accepts("seen + PT1H", &ElType::DateTime);
    accepts("seen - seen", &ElType::Duration);
    accepts("at_time + PT1M", &ElType::Time);
    accepts("at_time - at_time", &ElType::Duration);
    accepts("age + P1D", &ElType::Duration);
    accepts("age - P1D", &ElType::Duration);
    // BASE `Iso8601_duration.multiply` and `divide` take a `Real`.
    accepts("age * 2", &ElType::Duration);
    accepts("age / 2.0", &ElType::Duration);
    for refused in [
        "birth + 1",
        "birth - seen",
        "name + 1",
        "age * age",
        "P1D - birth",
    ] {
        assert!(
            matches!(refuses(refused), ElTypeErrorKind::Operands { .. }),
            "{refused}"
        );
    }
}

#[test]
fn the_relational_operators_compare_what_the_foundation_orders() {
    for accepted in [
        "count = 1",
        "count != weight",
        "name = \"a\"",
        "code = #x",
        "coded = text",
        "count < weight",
        "big <= 5",
        "name > \"a\"",
        "initial >= 'a'",
        "birth < 2004-01-01",
        "seen <= seen",
        "at_time > 12:00:00",
        "age >= P1D",
    ] {
        accepts(accepted, &ElType::Boolean);
    }
    for refused in [
        "count = name",
        "flag != 1",
        "flag < other_flag",
        "code < code",
        "birth < seen",
        "readings > readings",
    ] {
        assert!(
            matches!(refuses(refused), ElTypeErrorKind::Operands { .. }),
            "{refused}"
        );
    }
}

#[test]
fn the_logical_operators_take_booleans() {
    for accepted in [
        "flag and other_flag",
        "flag or other_flag",
        "flag xor other_flag",
        "flag implies other_flag",
        "not flag",
        "\u{2203} text",
    ] {
        accepts(accepted, &ElType::Boolean);
    }
    for refused in [
        "flag and 1",
        "count or flag",
        "name xor flag",
        "flag implies count",
        "not count",
    ] {
        assert!(
            matches!(refuses(refused), ElTypeErrorKind::Operands { .. }),
            "{refused}"
        );
    }
}

#[test]
fn names_resolve_through_the_environment() {
    accepts("$heart_rate", &ElType::Real);
    accepts("Self", &ElType::Model("DV_TEXT".to_owned()));
    accepts("text.value", &ElType::String);
    accepts("readings.count", &ElType::Integer);
    accepts("in_range (#high)", &ElType::Boolean);
    accepts("Max_count", &ElType::Integer);
    // A plain upper-case scoper that is no constant reads as a type.
    accepts("Env.current_date", &ElType::Date);
    assert_eq!(
        refuses("nowhere"),
        ElTypeErrorKind::Unresolved {
            name: "nowhere".to_owned()
        }
    );
    assert!(matches!(
        refuses("in_range (1)"),
        ElTypeErrorKind::Unresolved { .. }
    ));
    assert!(matches!(
        refuses("Result"),
        ElTypeErrorKind::NoSuchVariable { name: "Result" }
    ));
}

#[test]
fn the_quantifiers_bind_the_item_type() {
    accepts("for_all r : readings \u{00A6} r > 140.0", &ElType::Boolean);
    accepts("there_exists t : tags \u{00A6} t = \"x\"", &ElType::Boolean);
    assert!(matches!(
        refuses("for_all r : readings \u{00A6} r"),
        ElTypeErrorKind::NotBoolean { .. }
    ));
    assert!(matches!(
        refuses("for_all r : count \u{00A6} r > 1"),
        ElTypeErrorKind::NotAContainer { .. }
    ));
    // The variable is out of scope after its quantifier.
    assert!(matches!(
        refuses("(for_all r : readings \u{00A6} r > 1.0) and r > 1.0"),
        ElTypeErrorKind::Unresolved { .. }
    ));
}

#[test]
fn ternaries_and_decision_tables_take_a_common_result_type() {
    accepts("flag ? 1 : 2.5", &ElType::Real);
    accepts("flag ? coded : text", &ElType::Model("DV_TEXT".to_owned()));
    assert!(matches!(
        refuses("count ? 1 : 2"),
        ElTypeErrorKind::NotBoolean { .. }
    ));
    assert!(matches!(
        refuses("flag ? 1 : \"a\""),
        ElTypeErrorKind::NoCommonType { .. }
    ));
    accepts(
        "when\n====\nflag -> #a,\n* -> #b\n====\n",
        &ElType::TerminologyCode,
    );
    assert!(matches!(
        refuses("when\n====\ncount -> 1,\n* -> 2\n====\n"),
        ElTypeErrorKind::NotBoolean { .. }
    ));
    accepts(
        "case weight in\n====\n|>20|: 1,\n|10..20|: 0.75,\n*: 0.5\n====\n",
        &ElType::Real,
    );
    accepts(
        "case code in\n====\n#normal: 1,\n#low: 2\n====\n",
        &ElType::Integer,
    );
    assert!(matches!(
        refuses("case name in\n====\n|1..2|: 1,\n*: 0\n====\n"),
        ElTypeErrorKind::RangeMismatch { .. }
    ));
}

#[test]
fn matches_ranges_over_its_subject_type() {
    for accepted in [
        "count matches {|0..5|}",
        "weight matches {1, 2}",
        "name matches {/a.*/}",
        "name matches {\"a\", \"b\"}",
        "code matches {#a, #b}",
        "birth matches {yyyy-mm-dd}",
        "age matches {PYMD}",
        "seen matches {yyyy-mm-ddThh:mm:ss}",
        "flag matches {True}",
    ] {
        accepts(accepted, &ElType::Boolean);
    }
    for refused in [
        "name matches {|0..5|}",
        "count matches {/a/}",
        "birth matches {hh:mm:ss}",
        "code matches {\"a\"}",
    ] {
        assert!(
            matches!(refuses(refused), ElTypeErrorKind::RangeMismatch { .. }),
            "{refused}"
        );
    }
}

#[test]
fn conformance_promotes_numerics_and_containers() {
    let env = Context::new();
    assert!(conforms(&ElType::Integer, &ElType::Real, &env));
    assert!(!conforms(&ElType::Real, &ElType::Integer, &env));
    assert!(conforms(
        &ElType::Interval(Box::new(ElType::Integer)),
        &ElType::Interval(Box::new(ElType::Real)),
        &env
    ));
    assert!(conforms(
        &ElType::List(Box::new(ElType::Any)),
        &ElType::List(Box::new(ElType::String)),
        &env
    ));
    assert!(conforms(&ElType::String, &ElType::Any, &env));
    assert!(!conforms(&ElType::Any, &ElType::String, &env));
}

#[test]
fn a_type_error_is_located_at_the_ill_typed_node() {
    let expr = parse_expression("flag and count + name").expect("parses");
    let error = check(&expr, &Context::new()).expect_err("ill-typed");
    assert_eq!(error.at, 15);
}

#[test]
fn a_tree_taller_than_the_bound_is_refused_at_parse() {
    // A left-associative chain nests in the tree without nesting in the
    // source.
    let chain = format!(
        "a{}",
        " + a".repeat(openehr_lang::nesting::MAX_NESTING_DEPTH + 1)
    );
    assert!(matches!(
        parse_expression(&chain),
        Err(openehr_lang::v1_1::el::ElError::NestingTooDeep { .. })
    ));
    let within = format!("a{}", " + a".repeat(100));
    assert!(parse_expression(&within).is_ok());
}
