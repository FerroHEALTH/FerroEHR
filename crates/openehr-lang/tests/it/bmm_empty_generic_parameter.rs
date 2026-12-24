// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A BMM type name with an empty generic parameter, such as `Interval<,Time>`:
//! both `BMM_MODEL` readers refuse a schema that defines a class under one, and
//! in both models it conforms to nothing.
//!
//! No openEHR spec governs such a name (our own design): `BMM_DEFINITIONS`
//! (`org.openehr.lang.bmm3.bmm_definitions.adoc` §Constants) states the
//! delimiters `<`, `,` and `>` only, and `LANG/docs/bmm3/master06-core-types.adoc`
//! §Type Conformance leaves `create_type_name_from_string` undefined.

#![expect(
    clippy::panic_in_result_fn,
    reason = "an assertion is how these tests fail"
)]

use openehr_lang::v1_1::bmm_persistence::create_bmm3_model::create_bmm3_model;
use openehr_lang::v1_1::bmm_persistence::create_model::create_bmm_model;
use openehr_lang::v1_1::bmm_persistence::error::PBmmReadError;
use openehr_lang::v1_1::bmm_persistence::p_bmm_schema::PBmmSchema;
use openehr_lang::v1_1::bmm_persistence::reader::read_schema;

/// Pairs of a descendant and an ancestor name in which one of the two has an
/// empty generic parameter.
const MALFORMED: [(&str, &str); 10] = [
    ("INTERVAL<>", "INTERVAL"),
    ("INTERVAL<,INTEGER>", "INTERVAL<ORDERED>"),
    ("INTERVAL<INTEGER,>", "INTERVAL<ORDERED>"),
    ("INTERVAL<,INTEGER>", "INTERVAL<,INTEGER>"),
    ("INTERVAL< >", "Any"),
    ("INTERVAL<INTERVAL<>>", "INTERVAL"),
    ("INTERVAL", "INTERVAL<>"),
    ("INTERVAL<INTEGER>", "INTERVAL<>"),
    ("INTERVAL<INTEGER>", "INTERVAL<ORDERED,>"),
    ("INTERVAL<INTEGER>", "INTERVAL<,ORDERED>"),
];

/// A schema of `Any`, `ORDERED`, `INTEGER`, a generic `INTERVAL<T>` and the
/// class `extra`, whose definition body the caller supplies.
fn schema(extra: &str, body: &str) -> Result<PBmmSchema, PBmmReadError> {
    read_schema(&format!(
        r#"
        bmm_version = <"2.4">
        rm_publisher = <"test">
        schema_name = <"empty_parameter">
        rm_release = <"1.0.0">
        packages = <
            ["test"] = <
                name = <"test">
                classes = <"Any", "ORDERED", "INTEGER", "INTERVAL", "{extra}">
            >
        >
        class_definitions = <
            ["Any"] = < name = <"Any"> >
            ["ORDERED"] = < name = <"ORDERED"> ancestors = <"Any"> >
            ["INTEGER"] = < name = <"INTEGER"> ancestors = <"ORDERED"> >
            ["INTERVAL"] = <
                name = <"INTERVAL">
                ancestors = <"Any">
                generic_parameter_defs = <
                    ["T"] = < name = <"T"> conforms_to_type = <"ORDERED"> >
                >
            >
            ["{extra}"] = < name = <"{extra}"> {body} >
        >
        "#
    ))
}

/// The refusal of a class `class` whose type name is `type_name`.
fn refusal(class: &str, type_name: &str) -> PBmmReadError {
    PBmmReadError::EmptyGenericParameter {
        class: class.to_owned(),
        type_name: type_name.to_owned(),
    }
}

#[test]
fn the_bmm2_reader_refuses_a_class_name_with_an_empty_parameter() -> Result<(), PBmmReadError> {
    let name = "RANGE<,INTEGER>";
    let refused = create_bmm_model(&schema(name, "")?).err();
    assert_eq!(refused, Some(refusal(name, name)));
    Ok(())
}

#[test]
fn the_bmm3_reader_refuses_a_class_name_with_an_empty_parameter() -> Result<(), PBmmReadError> {
    let name = "RANGE<,INTEGER>";
    let refused = create_bmm3_model(&schema(name, "")?).err();
    assert_eq!(refused, Some(refusal(name, name)));
    Ok(())
}

/// A formal generic parameter without a name.
const UNNAMED_FORMAL: &str = r#"generic_parameter_defs = < [""] = < name = <""> > >"#;

#[test]
fn the_bmm2_reader_refuses_an_unnamed_formal_parameter() -> Result<(), PBmmReadError> {
    let refused = create_bmm_model(&schema("RANGE", UNNAMED_FORMAL)?).err();
    assert_eq!(refused, Some(refusal("RANGE", "RANGE<>")));
    Ok(())
}

#[test]
fn the_bmm3_reader_refuses_an_unnamed_formal_parameter() -> Result<(), PBmmReadError> {
    let refused = create_bmm3_model(&schema("RANGE", UNNAMED_FORMAL)?).err();
    assert_eq!(refused, Some(refusal("RANGE", "RANGE<>")));
    Ok(())
}

#[test]
fn a_bmm2_name_with_an_empty_parameter_conforms_to_nothing() -> Result<(), PBmmReadError> {
    let model = create_bmm_model(&schema("RANGE", "")?)?;
    assert!(model.type_conforms_to("INTERVAL<INTEGER>", "INTERVAL<ORDERED>"));
    for (descendant, ancestor) in MALFORMED {
        assert!(
            !model.type_conforms_to(descendant, ancestor),
            "{descendant} conforms to {ancestor}"
        );
    }
    Ok(())
}

#[test]
fn a_bmm3_name_with_an_empty_parameter_conforms_to_nothing() -> Result<(), PBmmReadError> {
    let model = create_bmm3_model(&schema("RANGE", "")?)?;
    assert!(model.type_conforms_to("INTERVAL<INTEGER>", "INTERVAL<ORDERED>"));
    for (descendant, ancestor) in MALFORMED {
        assert!(
            !model.type_conforms_to(descendant, ancestor),
            "{descendant} conforms to {ancestor}"
        );
    }
    Ok(())
}
