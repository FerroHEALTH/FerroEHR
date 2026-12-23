// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The operational templates specifications-ITS-XML ships beside its AM
//! Release-1.4 schemas (`examples/AOM1/operational/`): each valid one reads,
//! and each one under `invalid/` is refused for the defect it was made with,
//! except the one whose elements are only in another order.

#![expect(
    clippy::expect_used,
    reason = "fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use std::path::PathBuf;

use openehr_its::opt14::types::{
    CAttribute, CObject, CPrimitive, CQuantityItem, OperationalTemplate, OrdinalSymbol,
    ValidityKindAom14,
};
use openehr_its::xml::runtime::XmlError;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/openehr/ITS-XML/examples/AOM1/operational")
        .join(name)
}

fn source(name: &str) -> String {
    std::fs::read_to_string(path(name)).expect("the vendored ITS-XML example")
}

fn read(name: &str) -> OperationalTemplate {
    openehr_its::opt14::from_xml(&source(name)).expect("the example is valid upstream")
}

fn refusal(name: &str) -> XmlError {
    openehr_its::opt14::from_xml(&source(&format!("invalid/{name}")))
        .expect_err("the example is invalid upstream")
}

/// Every leaf constraint under `attributes`, in document order.
fn leaves(attributes: &[CAttribute]) -> Vec<&CObject> {
    let mut out = Vec::new();
    for attribute in attributes {
        let children = match attribute {
            CAttribute::CSingleAttribute(a) => &a.children,
            CAttribute::CMultipleAttribute(a) => &a.children,
        };
        for child in children {
            match child {
                CObject::CComplexObject(o) => out.extend(leaves(&o.attributes)),
                CObject::CArchetypeRoot(o) => out.extend(leaves(&o.attributes)),
                leaf => out.push(leaf),
            }
        }
    }
    out
}

/// The value and code of one list entry.
fn pair<V: Copy>(value: V, symbol: &OrdinalSymbol) -> (V, String) {
    (value, symbol.code().code_string.clone())
}

/// `C_DV_ORDINAL` and `C_DV_SCALE` read with every pair of the document
/// (SPECPR-492).
#[test]
fn ordinals_and_scales_read_with_their_pairs() {
    let opt = read("ordinal_scale_minimal.v0.opt");
    let mut ordinals = Vec::new();
    let mut scales = Vec::new();
    for leaf in leaves(&opt.definition.attributes) {
        match leaf {
            CObject::CDvOrdinal(o) => {
                ordinals.extend(o.list.iter().map(|e| pair(e.value, &e.symbol)));
            }
            CObject::CDvScale(s) => {
                scales.extend(s.list.iter().map(|e| pair(e.value, &e.symbol)));
            }
            _ => {}
        }
    }
    assert_eq!(ordinals.first(), Some(&(-1, "at0005".to_owned())));
    assert!(
        scales
            .iter()
            .any(|(value, _)| value.total_cmp(&-1.0).is_eq()),
        "the scale values read as Real: {scales:?}"
    );
    let written = openehr_its::opt14::to_xml(&opt).expect("the template serializes");
    let again = openehr_its::opt14::from_xml(&written).expect("its own output reads");
    assert_eq!(again, opt, "the round trip keeps every constraint");
}

/// `C_QUANTITY_ITEM.units_system` and `units_display_name` read into the model
/// (SPECAM-109), and stay absent where the document has none.
#[test]
fn quantity_items_read_their_units_system_and_display_name() {
    let opt = read("quantity_units_minimal.v0.opt");
    let items: Vec<&CQuantityItem> = leaves(&opt.definition.attributes)
        .into_iter()
        .filter_map(|leaf| match leaf {
            CObject::CDvQuantity(q) => Some(&q.list),
            _ => None,
        })
        .flatten()
        .collect();
    let read: Vec<(&str, Option<&str>, Option<&str>)> = items
        .iter()
        .map(|i| {
            (
                i.units.as_str(),
                i.units_system.as_deref(),
                i.units_display_name.as_deref(),
            )
        })
        .collect();
    let ucum = Some("http://unitsofmeasure.org");
    assert_eq!(
        read,
        vec![
            ("kg", ucum, Some("kg")),
            ("[lb_av]", ucum, Some("lb")),
            ("g", None, None)
        ]
    );
}

/// `match_negated` reads in both positions the schema gives it (SPECPR-516).
#[test]
fn match_negated_reads_in_both_positions() {
    let opt = read("match_negated_minimal.v0.opt");
    let written = openehr_its::opt14::to_xml(&opt).expect("the template serializes");
    assert!(
        !written.contains("<match_negated"),
        "the legacy element is not written"
    );
}

/// `timezone_validity` reads from a word and from a Release-1.0.2 integer code
/// alike, and is written as the code both published schemas accept
/// (SPECPR-516).
#[test]
fn timezone_validity_reads_words_and_codes() {
    let opt = read("timezone_validity_minimal.v0.opt");
    let kinds: Vec<ValidityKindAom14> = leaves(&opt.definition.attributes)
        .into_iter()
        .filter_map(|leaf| match leaf {
            CObject::CPrimitiveObject(p) => match p.item.as_deref()? {
                CPrimitive::CDate(c) => c.timezone_validity,
                CPrimitive::CTime(c) => c.timezone_validity,
                CPrimitive::CDateTime(c) => c.timezone_validity,
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ValidityKindAom14::Disallowed,
            ValidityKindAom14::Mandatory,
            ValidityKindAom14::Optional
        ]
    );
    let written = openehr_its::opt14::to_xml(&opt).expect("the template serializes");
    for code in ["1001", "1002", "1003"] {
        assert!(
            written.contains(&format!("<timezone_validity>{code}</timezone_validity>")),
            "{code} is not written"
        );
    }
}

/// `prohibited`, the BASE word, is the AOM 1.4 `disallowed`.
#[test]
fn prohibited_is_the_base_word_for_disallowed() {
    assert_eq!(
        ValidityKindAom14::from_wire("prohibited"),
        Ok(ValidityKindAom14::Disallowed)
    );
    assert!(
        ValidityKindAom14::from_wire(" mandatory ").is_err(),
        "the words are xs:string values, which keep their whitespace"
    );
}

#[test]
fn a_true_match_negated_is_refused() {
    let err = refusal("match_negated_true.opt");
    assert!(
        matches!(err, XmlError::FixedValue { value: true, .. }),
        "got {err:?}"
    );
}

#[test]
fn an_ordinal_or_scale_without_its_value_is_refused() {
    for (name, class) in [
        ("ordinal_missing_value.opt", "ORDINAL"),
        ("scale_missing_value.opt", "SCALE"),
    ] {
        let err = refusal(name);
        assert!(
            matches!(&err, XmlError::MissingChild { owner, child, .. } if owner == class && child == "value"),
            "{name}: got {err:?}"
        );
    }
}

#[test]
fn an_ordinal_value_that_is_no_integer_is_refused() {
    let err = refusal("ordinal_value_not_integer.opt");
    assert!(matches!(err, XmlError::ParseSource { .. }), "got {err:?}");
}

#[test]
fn a_symbol_without_a_code_is_refused() {
    let err = refusal("symbol_without_code.opt");
    assert!(
        matches!(&err, XmlError::MissingChild { child, .. } if child == "defining_code"),
        "got {err:?}"
    );
}

#[test]
fn an_unknown_timezone_validity_is_refused() {
    for name in [
        "timezone_validity_unknown_code.opt",
        "timezone_validity_unknown_word.opt",
    ] {
        let err = refusal(name);
        assert!(
            err.to_string().contains("VALIDITY_KIND_AOM14"),
            "{name}: got {err}"
        );
    }
}

#[test]
fn an_empty_units_system_is_refused() {
    let err = refusal("units_system_empty.opt");
    assert!(matches!(err, XmlError::Content { .. }), "got {err:?}");
}

/// A `C_PRIMITIVE_OBJECT` without its `item` reads and is written back
/// without one: the item is optional in the v1 `Archetype.xsd` and mandatory
/// in the v2 one (SPECPR-432), and the reader takes what either allows.
#[test]
fn a_primitive_object_without_its_item_reads() {
    let valid = source("timezone_validity_minimal.v0.opt");
    let (head, rest) = valid.split_once("<item ").expect("the fixture has an item");
    let (_, tail) = rest.split_once("</item>").expect("the item closes");
    let opt = openehr_its::opt14::from_xml(&format!("{head}{tail}")).expect("the item is optional");
    let written = openehr_its::opt14::to_xml(&opt).expect("the template serializes");
    let items = |xml: &str| xml.matches("<item ").count();
    assert_eq!(items(&written), items(&valid) - 1, "no item is made up");
}

/// An empty `formatting` on an ordinal symbol reads: the v1 `BaseTypes.xsd`
/// types it `xs:string`, the v2 schemas `NonEmptyString`.
#[test]
fn an_empty_symbol_formatting_reads() {
    let valid = source("ordinal_scale_minimal.v0.opt");
    let (head, tail) = valid
        .split_once("<defining_code>")
        .expect("the fixture has a coded symbol");
    openehr_its::opt14::from_xml(&format!("{head}<formatting/><defining_code>{tail}"))
        .expect("the v1 schema allows an empty formatting");
}

/// A constraint binding that is no RFC 3986 URI reads:
/// `CONSTRAINT_BINDING_ITEM.value` is `xs:string` (SPECPR-47).
#[test]
fn a_constraint_binding_that_is_no_uri_reads() {
    let binding = "terminology:SNOMED-CT?subset=blood pressure {position}";
    let opt = source("quantity_units_minimal.v0.opt").replacen(
        "</definition>",
        &format!(
            "</definition><ontology archetype_id=\"openEHR-EHR-OBSERVATION.synthetic.v1\">\
             <constraint_bindings terminology=\"SNOMED-CT\"><items code=\"ac0001\">\
             <value>{binding}</value></items></constraint_bindings></ontology>"
        ),
        1,
    );
    let opt = openehr_its::opt14::from_xml(&opt).expect("the binding is a plain string");
    let written = openehr_its::opt14::to_xml(&opt).expect("the template serializes");
    assert!(written.contains(binding), "the binding is kept verbatim");
}

/// Child elements in another order than the schema's `xs:sequence` read to the
/// same template, so a stored template from another system keeps loading.
// NOTE: FerroEHR #7991: ITS-XML makes this example invalid for its order alone; the reader accepts it by decision, the writer keeps the schema order.
#[test]
fn a_template_with_its_elements_in_another_order_reads_the_same() {
    let name = "quantity_units_minimal.v0.opt";
    let other = source("invalid/units_display_name_before_units_system.opt");
    assert_ne!(
        other,
        source(name),
        "the two examples differ in their order"
    );
    let opt = openehr_its::opt14::from_xml(&other).expect("the order is not checked");
    assert_eq!(opt, read(name));
}
