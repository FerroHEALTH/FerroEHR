// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, reason = "a test fixture that fails loud")]

//! The XML readers read what a document of the published schemas holds: all
//! the character data of a value (XML 1.0 §2.4), an attribute under the name
//! the schema spells it by, and a class named under any namespace prefix.

use openehr_its::json::{from_canonical_json, to_canonical_json};
use openehr_its::xml::runtime::{Namespace, XmlError, from_xml, from_xml_rooted, to_xml};
use openehr_rm::prelude::{Composition, DvTextData};

fn text(inner: &str) -> Result<DvTextData, XmlError> {
    from_xml_rooted(
        &format!("<name xmlns=\"http://schemas.openehr.org/v1\">{inner}</name>"),
        "name",
    )
}

/// XML 1.0 §2.7 (CDATA), §2.5 (comments), §2.6 (processing instructions), §2.11
/// (line ends) and §4.1 (references).
#[test]
fn a_value_is_all_its_character_data() {
    for (written, read) in [
        ("<![CDATA[Hypertension]]>", "Hypertension"),
        ("Hyper<![CDATA[tension]]>", "Hypertension"),
        ("<![CDATA[Hyper]]><![CDATA[tension]]>", "Hypertension"),
        ("<![CDATA[a < b & c]]>", "a < b & c"),
        ("<![CDATA[&amp;]]>", "&amp;"),
        ("Hyper<!-- a note -->tension", "Hypertension"),
        ("Hyper<?tool state?>tension", "Hypertension"),
        ("a &lt; b &amp; c &#62; &#x64;", "a < b & c > d"),
        ("  spaces kept  ", "  spaces kept  "),
        ("first\r\nsecond\rthird", "first\nsecond\nthird"),
        ("<![CDATA[first\r\nsecond]]>", "first\nsecond"),
        ("kept&#13;as written", "kept\ras written"),
    ] {
        let value = text(&format!("<value>{written}</value>")).expect("character data");
        assert_eq!(value.value, read, "{written:?}");
    }
}

#[test]
fn an_entity_the_document_cannot_resolve_is_refused() {
    text("<value>a &nbsp; b</value>").expect_err("no DTD declares the entity");
}

fn composition() -> Composition {
    from_canonical_json(include_str!(
        "../vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .expect("the vendored composition")
}

/// ITS-XML 1.0.2 `Content.xsd` spells `ENTRY.workflow_id` as `work_flow_id`.
#[test]
fn the_schema_spelling_of_workflow_id_is_read() {
    let xml = to_xml(&composition(), "composition", Namespace::V1).expect("its XML form");
    let (before, content) = xml.split_once("<content ").expect("it has content");
    let (tag, rest) = content.split_once('>').expect("the start tag closes");
    let read: Composition = from_xml(&format!(
        "{before}<content {tag}><work_flow_id><id xsi:type=\"GENERIC_ID\">\
         <value>flow-1</value><scheme>s</scheme></id><namespace>local</namespace>\
         <type>ANY</type></work_flow_id>{rest}"
    ))
    .expect("a document of the published schema");
    let json = to_canonical_json(&read);
    assert!(
        json.contains("\"workflow_id\"") && json.contains("flow-1"),
        "{json}"
    );
}

/// Namespaces in XML 1.0 §4: the prefix a document binds to a namespace has no
/// meaning itself, so `i:type` names the class as `xsi:type` does.
#[test]
fn the_schema_instance_prefix_is_the_documents_own() {
    let composition = composition();
    let xml = to_xml(&composition, "composition", Namespace::V1).expect("its XML form");
    let renamed = xml
        .replace("xmlns:xsi=", "xmlns:i=")
        .replace("xsi:type=", "i:type=");
    assert!(renamed.contains(" i:type="), "{renamed}");
    let read: Composition = from_xml(&renamed).expect("the same document, another prefix");
    assert_eq!(read, composition);
}
