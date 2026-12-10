// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! The shapes the `FerroTASK` #321, #323 and #335 patches give the GDL2 class
//! tables round-trip through the emitted canonical-JSON impls:
//! `VARIABLE.attribute` and `path`, `NULL_CONSTANT`, `DATE_CONSTANT`, the
//! `UNARY_MINUS` operator, and a `GUIDELINE` with its language, description
//! and ontology in the JSON form.

use openehr_cds::v2_0::expression::assertion::Assertion;
use openehr_cds::v2_0::expression::expression_item::ExpressionItem;
use openehr_cds::v2_0::expression::operator_kind::OperatorKind;
use openehr_cds::v2_0::guideline::guideline::Guideline;
use openehr_cds::v2_0::terminology::terminology::Terminology;
use serde_json::{Value, json};

fn variable(code: &str, name: &str) -> Value {
    json!({ "_type": "VARIABLE", "name": name, "code": code })
}

/// `value` read as a `T`, and the `T` written back.
fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(
    value: &Value,
) -> serde_json::Result<(T, Value)> {
    let read: T = serde_json::from_value(value.clone())?;
    let written = serde_json::to_value(&read)?;
    Ok((read, written))
}

#[test]
fn a_variable_with_an_attribute_round_trips() {
    let mut v = variable("gt0003", "BMI");
    v["attribute"] = json!("magnitude");
    let (read, written) = round_trip::<ExpressionItem>(&v).expect("the value reads and writes");
    assert_eq!(written, v, "the value writes as it reads");
    let ExpressionItem::Variable(read) = read else {
        panic!("a VARIABLE reads as one: {read:?}");
    };
    assert_eq!(read.attribute.as_deref(), Some("magnitude"));
    assert_eq!(read.path, None);
}

#[test]
fn a_path_operand_compared_with_null_round_trips() {
    let mut operand = variable("gt0002", "");
    operand["path"] = json!("/data[at0001]/items[at0002.1]");
    let assertion = json!({
        "_type": "ASSERTION",
        "expression": {
            "_type": "BINARY_OPERATOR",
            "operator": "INEQUALITY",
            "left": operand,
            "right": { "_type": "NULL_CONSTANT" }
        }
    });
    let (read, written) = round_trip::<Assertion>(&assertion).expect("the value reads and writes");
    assert_eq!(written, assertion, "the value writes as it reads");
    let ExpressionItem::BinaryOperator(op) = read.expression else {
        panic!("the expression reads as a BINARY_OPERATOR");
    };
    assert!(matches!(*op.right, ExpressionItem::NullConstant(_)));
    let ExpressionItem::Variable(left) = *op.left else {
        panic!("the left operand reads as a VARIABLE");
    };
    assert_eq!(left.path.as_deref(), Some("/data[at0001]/items[at0002.1]"));
    assert_eq!(left.attribute, None);
}

#[test]
fn a_unary_minus_over_a_date_constant_comparison_round_trips() {
    let value = json!({
        "_type": "BINARY_OPERATOR",
        "operator": "LESS_THAN",
        "left": { "_type": "DATE_CONSTANT", "name": "(2013-04-20)", "value": { "_type": "Iso8601_date", "value": "2013-04-20" } },
        "right": {
            "_type": "UNARY_OPERATOR",
            "operator": "UNARY_MINUS",
            "operand": { "_type": "REAL_CONSTANT", "name": "1.0E-6", "value": 1.0e-6 }
        }
    });
    let (read, written) = round_trip::<ExpressionItem>(&value).expect("the value reads and writes");
    assert_eq!(written, value, "the value writes as it reads");
    let ExpressionItem::BinaryOperator(op) = read else {
        panic!("the expression reads as a BINARY_OPERATOR");
    };
    let ExpressionItem::DateConstant(date) = &*op.left else {
        panic!("the left operand reads as a DATE_CONSTANT");
    };
    assert_eq!(date.name, "(2013-04-20)");
    let ExpressionItem::UnaryOperator(minus) = &*op.right else {
        panic!("the right operand reads as a UNARY_OPERATOR");
    };
    assert_eq!(minus.operator, OperatorKind::UnaryMinus);
}

fn ontology() -> Value {
    json!({
        "_type": "TERMINOLOGY",
        "term_definitions": {
            "en": {
                "_type": "TERM_DEFINITIONS",
                "id": "en",
                "terms": {
                    "gt0001": { "_type": "TERM", "id": "gt0001", "text": "Calculate BMI" },
                    "gt0003": {
                        "_type": "TERM",
                        "id": "gt0003",
                        "text": "BMI",
                        "description": "Body mass index",
                        "other_items": { "comment": "kg/m2" }
                    }
                }
            }
        },
        "term_bindings": {
            "SNOMED-CT": {
                "_type": "TERM_BINDING",
                "id": "SNOMED-CT",
                "bindings": {
                    "gt0003": {
                        "_type": "TERM_BINDING_CODES",
                        "id": "gt0003",
                        "codes": ["SNOMED-CT::60621009"],
                        "termText": "Body mass index",
                        "uri": "http://snomed.info/id/60621009"
                    }
                }
            }
        }
    })
}

#[test]
fn an_ontology_with_term_definitions_and_bindings_round_trips() {
    let (read, written) =
        round_trip::<Terminology>(&ontology()).expect("the value reads and writes");
    assert_eq!(written, ontology(), "the value writes as it reads");
    let en = read.term_definitions.get("en").expect("the en definitions");
    assert_eq!(en.terms.len(), 2);
    let codes = read
        .term_bindings
        .as_ref()
        .and_then(|b| b.get("SNOMED-CT"))
        .and_then(|b| b.bindings.as_ref())
        .and_then(|b| b.get("gt0003"))
        .expect("the gt0003 binding");
    assert_eq!(codes.term_text.as_deref(), Some("Body mass index"));
}

fn guideline() -> Value {
    json!({
        "_type": "GUIDELINE",
        "id": "calculate_bmi.v0",
        "language": {
            "_type": "GUIDELINE_LANGUAGE",
            "original_language": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
                "code_string": "en"
            }
        },
        "description": {
            "_type": "GDL2_RESOURCE_DESCRIPTION",
            "original_author": { "name": "A. Author", "date": "2019-01-24" },
            "other_contributors": ["B. Contributor"],
            "lifecycle_state": "Initial",
            "other_details": { "references": "NIH Publication No. 98-4083" },
            "details": {
                "en": {
                    "_type": "GDL2_RESOURCE_DESCRIPTION_ITEM",
                    "id": "en",
                    "purpose": "To calculate the body mass index.",
                    "keywords": ["BMI"],
                    "use": "Adults and children.",
                    "misuse": "Not for classification.",
                    "copyright": "(c) the author"
                }
            }
        },
        "gdl_version": "2.0",
        "concept": "gt0001",
        "definition": {
            "_type": "GUIDELINE_DEFINITION",
            "data_bindings": {
                "gt0002": {
                    "_type": "DATA_BINDING",
                    "id": "gt0002",
                    "model_id": "openEHR-EHR-OBSERVATION.body_mass_index.v2",
                    "elements": {
                        "gt0003": {
                            "_type": "GDL2_ELEMENT",
                            "id": "gt0003",
                            "path": "/data/events/data/items[at0004]/value",
                            "data_type": "DV_QUANTITY",
                            "units": ["kg/m2"]
                        },
                        "gt0004": {
                            "_type": "GDL2_ELEMENT",
                            "id": "gt0004",
                            "path": "/data/events/data/items[at0005]/value",
                            "allowed_values": ["local::at0006"]
                        }
                    },
                    "type": "OUTPUT"
                }
            },
            "rules": {
                "gt0005": {
                    "_type": "RULE",
                    "id": "gt0005",
                    "description": "Sets the BMI",
                    "priority": 1
                }
            },
            "templates": {
                "gt0006": {
                    "_type": "OUTPUT_TEMPLATE",
                    "id": "gt0006",
                    "model_id": "org.hl7.fhir.r4.model.Observation",
                    "object": "{\"resourceType\": \"Observation\", \"status\": \"final\"}"
                }
            }
        },
        "ontology": ontology()
    })
}

#[test]
fn a_guideline_in_the_json_form_round_trips() {
    let (read, written) =
        round_trip::<Guideline>(&guideline()).expect("the value reads and writes");
    assert_eq!(written, guideline(), "the value writes as it reads");
    assert_eq!(read.language.original_language.code_string, "en");
    let description = read.description.as_ref().expect("the description");
    let en = description.details.get("en").expect("the en details");
    assert_eq!(en.use_.as_deref(), Some("Adults and children."));
}

#[test]
fn a_guideline_without_its_language_is_refused() {
    let mut value = guideline();
    value.as_object_mut().expect("an object").remove("language");
    assert!(serde_json::from_value::<Guideline>(value).is_err());
}
