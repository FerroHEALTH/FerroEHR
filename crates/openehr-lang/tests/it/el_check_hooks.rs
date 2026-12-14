// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `TypeEnv` operator and conversion hooks, over an environment shaped
//! like the FerroHEALTH CDS 3.0.0 draft's (master04, "Type rules").

use std::collections::BTreeMap;

use openehr_lang::v1_1::el::ElOperator;
use openehr_lang::v1_1::el::ast::parse_expression;
use openehr_lang::v1_1::el::check::{check, conforms};
use openehr_lang::v1_1::el::types::{ElType, ElTypeErrorKind, Operands, Scope, TypeEnv};

fn model(name: &str) -> ElType {
    ElType::Model(name.to_owned())
}

/// RM values in the data context, with the draft's operator and conversion
/// rules supplied through the two hooks.
struct Cds {
    variables: BTreeMap<&'static str, ElType>,
}

impl Cds {
    fn new() -> Self {
        Self {
            variables: BTreeMap::from([
                ("q1", model("DV_QUANTITY")),
                ("q2", model("DV_QUANTITY")),
                ("d1", model("DV_DATE")),
                ("d2", model("DV_DATE")),
                ("visits", model("DV_COUNT")),
                ("coded", model("DV_CODED_TEXT")),
                ("phrase", model("CODE_PHRASE")),
                ("count", ElType::Integer),
                ("weight", ElType::Real),
                ("flag", ElType::Boolean),
            ]),
        }
    }
}

impl TypeEnv for Cds {
    fn feature(&self, scope: Scope<'_>, name: &str, args: Option<&[ElType]>) -> Option<ElType> {
        match (scope, name, args) {
            (Scope::Context, _, None) => self.variables.get(name).cloned(),
            (Scope::Context, "in_value_set", Some([code])) => {
                conforms(code, &ElType::TerminologyCode, self).then_some(ElType::Boolean)
            }
            _ => None,
        }
    }

    fn operator(&self, operator: ElOperator, operands: Operands<'_>) -> Option<ElType> {
        let Operands::Binary(left, right) = operands else {
            return None;
        };
        let ordered =
            |t: &ElType| matches!(t, ElType::Model(n) if n == "DV_QUANTITY" || n == "DV_DATE");
        match (operator.function, left, right) {
            (
                "less_than" | "less_than_or_equal" | "greater_than" | "greater_than_or_equal",
                l,
                r,
            ) if l == r && ordered(l) => Some(ElType::Boolean),
            ("add" | "subtract", ElType::Model(l), ElType::Model(r))
                if l == "DV_QUANTITY" && r == "DV_QUANTITY" =>
            {
                Some(model("DV_QUANTITY"))
            }
            ("divide", l, r) if l.is_integral() && r.is_integral() => Some(ElType::Real),
            _ => None,
        }
    }

    fn conversion(&self, from: &ElType) -> Option<ElType> {
        match from {
            ElType::Model(name) if name == "DV_COUNT" => Some(ElType::Integer64),
            ElType::Model(name) if name == "DV_CODED_TEXT" || name == "CODE_PHRASE" => {
                Some(ElType::TerminologyCode)
            }
            _ => None,
        }
    }
}

/// The type of `src` or its type error, inside the parse outcome.
fn type_of(src: &str) -> Result<Result<ElType, ElTypeErrorKind>, String> {
    let expr = parse_expression(src).map_err(|e| format!("{src}: {e}"))?;
    Ok(check(&expr, &Cds::new()).map_err(|error| error.kind))
}

#[test]
fn the_operator_hook_types_comparisons_over_rm_ordered_values() {
    assert_eq!(type_of("q1 < q2"), Ok(Ok(ElType::Boolean)));
    assert_eq!(type_of("d1 <= d2"), Ok(Ok(ElType::Boolean)));
    assert_eq!(type_of("q1 >= q2 and flag"), Ok(Ok(ElType::Boolean)));
}

#[test]
fn the_operator_hook_types_quantity_arithmetic() {
    assert_eq!(type_of("q1 + q2"), Ok(Ok(model("DV_QUANTITY"))));
    assert_eq!(type_of("q1 - q2"), Ok(Ok(model("DV_QUANTITY"))));
}

#[test]
fn an_operator_neither_hook_nor_table_types_keeps_its_operands_in_the_refusal() {
    assert_eq!(
        type_of("q1 * q2"),
        Ok(Err(ElTypeErrorKind::Operands {
            operator: "*",
            operands: "DV_QUANTITY and DV_QUANTITY".to_owned(),
        }))
    );
    assert!(matches!(type_of("q1 < d1"), Ok(Err(_))));
}

#[test]
fn the_operator_hook_overrides_a_built_in_result() {
    // The table gives `Double` after BASE `Integer.divide`; the draft says
    // `Real`.
    assert_eq!(type_of("count / 2"), Ok(Ok(ElType::Real)));
    assert_eq!(type_of("weight / 2"), Ok(Ok(ElType::Double)));
}

#[test]
fn a_conversion_makes_a_model_type_conform_where_a_foundation_type_is_expected() {
    let env = Cds::new();
    assert!(conforms(&model("DV_COUNT"), &ElType::Integer64, &env));
    // The converted type promotes as any number does.
    assert!(conforms(&model("DV_COUNT"), &ElType::Real, &env));
    assert!(!conforms(&model("DV_COUNT"), &ElType::Integer, &env));
    assert!(conforms(
        &model("DV_CODED_TEXT"),
        &ElType::TerminologyCode,
        &env
    ));
    assert!(conforms(
        &model("CODE_PHRASE"),
        &ElType::TerminologyCode,
        &env
    ));
    assert!(conforms(
        &ElType::List(Box::new(model("DV_COUNT"))),
        &ElType::List(Box::new(ElType::Integer64)),
        &env
    ));
    assert!(!conforms(&ElType::Integer64, &model("DV_COUNT"), &env));
}

#[test]
fn a_conversion_types_arguments_and_operands() {
    assert_eq!(type_of("in_value_set(coded)"), Ok(Ok(ElType::Boolean)));
    assert_eq!(type_of("in_value_set(phrase)"), Ok(Ok(ElType::Boolean)));
    assert_eq!(type_of("visits + 1"), Ok(Ok(ElType::Integer64)));
    assert_eq!(type_of("visits > count"), Ok(Ok(ElType::Boolean)));
    assert_eq!(type_of("visits = 3"), Ok(Ok(ElType::Boolean)));
    assert_eq!(
        type_of("coded = #snomed_ct::389086002"),
        Ok(Ok(ElType::Boolean))
    );
}

/// The defaults: an environment that answers features only.
struct Plain;

impl TypeEnv for Plain {
    fn feature(&self, scope: Scope<'_>, name: &str, args: Option<&[ElType]>) -> Option<ElType> {
        match (scope, args) {
            (Scope::Context, None) => Cds::new().variables.get(name).cloned(),
            _ => None,
        }
    }
}

#[test]
fn the_default_hooks_change_nothing() {
    let typed = |src: &str| check(&parse_expression(src).expect("parses"), &Plain);
    assert!(typed("q1 < q2").is_err());
    assert!(typed("visits + 1").is_err());
    assert_eq!(typed("count / 2").map_err(|e| e.kind), Ok(ElType::Double));
    assert!(!conforms(&model("DV_COUNT"), &ElType::Integer64, &Plain));
}
