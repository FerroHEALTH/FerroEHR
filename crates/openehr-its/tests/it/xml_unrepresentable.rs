// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, reason = "a test fixture that fails loud")]

//! A value holding a character outside XML 1.0's `Char` production has no XML
//! form: the writer refuses it rather than write a document no XML parser
//! accepts (W3C XML 1.0 §2.2 Characters, §4.1 Character References). Every
//! other character is written and read back unchanged: a carriage return as
//! a reference that end-of-line handling leaves alone (§2.11), and a tab or
//! line feed in an attribute as one that attribute-value normalization leaves
//! alone (§3.3.3).

use openehr_its::json::from_canonical_json;
use openehr_its::xml::runtime::{Namespace, XmlError, from_xml_rooted, to_xml};
use openehr_rm::prelude::{DvTextData, Element};

/// A `DV_TEXT` whose value is `text`.
fn text(text: &str) -> DvTextData {
    let json = serde_json::json!({ "_type": "DV_TEXT", "value": text }).to_string();
    from_canonical_json(&json).expect("a DV_TEXT")
}

#[test]
fn a_character_outside_xml_char_is_refused() {
    for character in ['\u{1}', '\u{8}', '\u{B}', '\u{1F}', '\u{FFFE}', '\u{FFFF}'] {
        let value = text(&format!("before {character} after"));
        match to_xml(&value, "value", Namespace::V2) {
            Err(XmlError::Unrepresentable { character: found }) => {
                assert_eq!(found, character);
            }
            other => panic!("U+{:04X}: {other:?}", u32::from(character)),
        }
    }
}

#[test]
fn every_xml_character_is_written_and_read_back() {
    let all =
        "tab \t lf \n cr \r quote \" apos ' amp & lt < gt > CJK 中文 emoji 🩺 \u{FFFD} \u{E000}";
    let value = text(all);
    let xml = to_xml(&value, "value", Namespace::V2).expect("the value has an XML form");
    let back: DvTextData = from_xml_rooted(&xml, "value").expect("the document reads back");
    assert_eq!(back, value);
    assert!(
        xml.contains("cr &#13; quote"),
        "a carriage return is a reference, so end-of-line handling keeps it: {xml}"
    );
}

#[test]
fn a_tab_or_line_feed_in_an_attribute_is_written_as_a_reference() {
    let json = serde_json::json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "n" },
        "archetype_node_id": "at\tone\ntwo"
    })
    .to_string();
    let element: Element = from_canonical_json(&json).expect("an ELEMENT");
    let xml = to_xml(&element, "items", Namespace::V2).expect("the element has an XML form");
    assert!(
        xml.contains(r#"archetype_node_id="at&#9;one&#10;two""#),
        "{xml}"
    );
    let back: Element = from_xml_rooted(&xml, "items").expect("the document reads back");
    assert_eq!(back, element);
}

#[test]
fn a_character_outside_xml_char_in_an_attribute_is_refused() {
    for character in ['\u{1}', '\u{1F}', '\u{FFFE}'] {
        let json = serde_json::json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "n" },
            "archetype_node_id": format!("at{character}0001")
        })
        .to_string();
        let element: Element = from_canonical_json(&json).expect("an ELEMENT");
        match to_xml(&element, "items", Namespace::V2) {
            Err(XmlError::Unrepresentable { character: found }) => {
                assert_eq!(found, character);
            }
            other => panic!("U+{:04X}: {other:?}", u32::from(character)),
        }
    }
}
