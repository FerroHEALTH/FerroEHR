// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an ordinal `<symbol>` may carry in an OPT 1.4 document.
//!
//! ITS-XML `AM/Release-1.4/OpenehrProfile.xsd` types `C_DV_ORDINAL.list` as
//! `ORDINAL`, whose `symbol` is an `ORDINAL_SYMBOL` in one of two shapes: a
//! `DV_CODED_TEXT` whose `value` is optional and whose `defining_code` is
//! mandatory, or a bare `CODE_PHRASE` (SPECPR-492). "An empty or absent value
//! means that no text is given."

#![expect(
    clippy::expect_used,
    reason = "fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_its::opt14::types::{CAttribute, CObject, OperationalTemplate, OrdinalSymbol};
use openehr_its::xml::runtime::XmlError;

/// A vendored SDK template whose first `C_DV_ORDINAL` constrains its list with
/// symbols in the exported shape: an empty `<value/>` beside the code.
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/sdk/Test_all_types.opt"
);

/// The `defining_code` of the fixture's first ordinal symbol, written flat.
const DEFINING_CODE: &str = "<defining_code><terminology_id><value>local</value>\
                             </terminology_id><code_string>at0014</code_string></defining_code>";

/// The same code as a bare `CODE_PHRASE`.
const BARE_CODE: &str = "<terminology_id><value>local</value></terminology_id>\
                         <code_string>at0014</code_string>";

/// The first ordinal symbol `template` constrains.
fn first_symbol(template: &OperationalTemplate) -> &OrdinalSymbol {
    fn find(attributes: &[CAttribute]) -> Option<&OrdinalSymbol> {
        attributes.iter().find_map(|attribute| {
            let children = match attribute {
                CAttribute::CSingleAttribute(a) => &a.children,
                CAttribute::CMultipleAttribute(a) => &a.children,
            };
            children.iter().find_map(|child| match child {
                CObject::CDvOrdinal(o) => o.list.first().map(|entry| &entry.symbol),
                CObject::CComplexObject(o) => find(&o.attributes),
                CObject::CArchetypeRoot(o) => find(&o.attributes),
                _ => None,
            })
        })
    }
    find(&template.definition.attributes).expect("the fixture constrains an ordinal")
}

/// The fixture with the content of its first ordinal `<symbol>` replaced by
/// `body`, leaving every other symbol in the document untouched.
fn with_first_symbol(body: &str) -> String {
    let source = std::fs::read_to_string(FIXTURE).expect("the vendored SDK template");
    let (head, rest) = source
        .split_once("<symbol>")
        .expect("the fixture constrains an ordinal");
    let (_, tail) = rest
        .split_once("</symbol>")
        .expect("the symbol element closes");
    format!("{head}<symbol>{body}</symbol>{tail}")
}

#[test]
fn a_symbol_without_its_value_is_accepted_and_has_no_text() {
    let template = openehr_its::opt14::from_xml(&with_first_symbol(DEFINING_CODE))
        .expect("the coded-text shape may leave its value out");
    let symbol = first_symbol(&template);
    assert_eq!(symbol.code().code_string, "at0014");
    assert_eq!(symbol.text(), None);
    let written = openehr_its::opt14::to_xml(&template).expect("the template serializes");
    assert!(
        written.contains("<symbol><defining_code>"),
        "the absent value stays absent"
    );
}

#[test]
fn a_bare_code_phrase_symbol_is_accepted_and_keeps_its_shape() {
    let template = openehr_its::opt14::from_xml(&with_first_symbol(BARE_CODE))
        .expect("a symbol may be a bare CODE_PHRASE");
    let symbol = first_symbol(&template);
    assert!(
        matches!(symbol, OrdinalSymbol::CodePhrase(_)),
        "got {symbol:?}"
    );
    assert_eq!(symbol.code().code_string, "at0014");
    let written = openehr_its::opt14::to_xml(&template).expect("the template serializes");
    assert!(
        written.contains("<symbol><terminology_id><value>local</value></terminology_id>"),
        "the CODE_PHRASE shape did not survive the read"
    );
}

#[test]
fn a_symbol_mixing_both_shapes_is_refused() {
    for mixed in [
        format!("{BARE_CODE}{DEFINING_CODE}"),
        format!("{DEFINING_CODE}{BARE_CODE}"),
    ] {
        let err = openehr_its::opt14::from_xml(&with_first_symbol(&mixed))
            .expect_err("the shapes are a choice");
        assert!(
            matches!(err, XmlError::UndeclaredChild { .. }),
            "got {err:?}"
        );
    }
}

#[test]
fn a_symbol_with_an_empty_value_is_accepted() {
    let opt = with_first_symbol(&format!("<value/>{DEFINING_CODE}"));
    let template =
        openehr_its::opt14::from_xml(&opt).expect("an empty <value/> satisfies the schema");
    let round_trip = openehr_its::opt14::to_xml(&template).expect("the template serializes");
    assert!(
        round_trip.contains("<symbol><value></value><defining_code>")
            || round_trip.contains("<symbol><value/><defining_code>"),
        "the empty symbol value did not survive the read: {}",
        round_trip
            .split("<symbol>")
            .nth(1)
            .unwrap_or("no symbol in the output")
    );
}

#[test]
fn a_symbol_without_its_defining_code_is_refused() {
    let opt = with_first_symbol("<value/>");
    let err = openehr_its::opt14::from_xml(&opt)
        .expect_err("an ordinal symbol without <defining_code> has no code");
    assert!(matches!(err, XmlError::MissingChild { .. }), "got {err:?}");
    let message = err.to_string();
    assert!(
        message.contains(
            "is missing mandatory child <defining_code> (ORDINAL_SYMBOL_CODED_TEXT.defining_code)"
        ),
        "{message}"
    );
}

#[test]
fn an_inlined_symbol_value_keeps_its_text() {
    let opt = with_first_symbol(&format!(
        "<value>ordinal symbol rubric</value>{DEFINING_CODE}"
    ));
    let template =
        openehr_its::opt14::from_xml(&opt).expect("a symbol may carry the rubric inline");
    let round_trip = openehr_its::opt14::to_xml(&template).expect("the template serializes");
    assert!(
        round_trip.contains("<symbol><value>ordinal symbol rubric</value>"),
        "the inlined symbol text did not survive the read"
    );
}
