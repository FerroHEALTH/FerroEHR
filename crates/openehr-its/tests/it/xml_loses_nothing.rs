// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, reason = "a test fixture that fails loud")]

//! The XML readers read all a document holds or refuse it. A request payload
//! "MUST conform to the published XSDs" (ITS-REST `docs/overview/Resources.md`
//! §XML Format), whose complex types hold elements alone and whose
//! single-valued elements occur once (XML Schema 1.1 Part 1 §3.4.4.2).

use openehr_base::prelude::TranslationDetails;
use openehr_its::xml::runtime::{Namespace, XmlError, from_xml, from_xml_rooted, to_xml};
use openehr_rm::prelude::{Composition, DvTextData};

fn text(inner: &str) -> Result<DvTextData, XmlError> {
    from_xml_rooted(
        &format!("<name xmlns=\"http://schemas.openehr.org/v1\">{inner}</name>"),
        "name",
    )
}

/// XML 1.0 §2.7: a CDATA section holds character data, markup characters and
/// all, wherever character data may stand.
#[test]
fn a_cdata_section_reads_as_the_text_it_holds() {
    for (written, read) in [
        ("<![CDATA[Hypertension]]>", "Hypertension"),
        ("Hyper<![CDATA[tension]]>", "Hypertension"),
        ("<![CDATA[a < b & c]]>", "a < b & c"),
        ("<![CDATA[&amp;]]>", "&amp;"),
    ] {
        let value = text(&format!("<value>{written}</value>")).expect("CDATA is text");
        assert_eq!(value.value, read, "{written}");
    }
}

#[test]
fn a_second_single_valued_element_is_refused() {
    let err =
        text("<value>first</value><value>second</value>").expect_err("DV_TEXT holds one value");
    assert!(
        matches!(&err, XmlError::RepeatedChild { owner, child } if owner == "DV_TEXT" && child == "value"),
        "got {err:?}"
    );
}

/// The refusal names the type and never the text, which may be clinical.
#[test]
fn text_beside_child_elements_is_refused_without_quoting_it() {
    for stray in ["stray", "<![CDATA[stray]]>", "&#160;"] {
        let err =
            text(&format!("<value>kept</value>{stray}")).expect_err("DV_TEXT holds elements alone");
        assert!(
            matches!(&err, XmlError::TextBesideChildren { owner } if owner == "DV_TEXT"),
            "{stray}: got {err:?}"
        );
        assert!(!err.to_string().contains("stray"), "{err}");
    }
    let laid_out = text("\r\n\t <value>kept</value> \n").expect("white space lays a document out");
    assert_eq!(laid_out.value, "kept");
}

fn translation(authors: &str) -> Result<TranslationDetails, XmlError> {
    from_xml(&format!(
        "<translations xmlns=\"http://schemas.openehr.org/v1\">\
         <language><terminology_id><value>ISO_639-1</value></terminology_id>\
         <code_string>de</code_string></language>{authors}</translations>"
    ))
}

/// The schema lets a dictionary key occur again. A repeat that says the same
/// loses nothing; one with another value cannot be kept beside the first.
#[test]
fn a_repeated_dictionary_key_with_another_value_is_refused() {
    let same = translation("<author id=\"name\">Ada</author><author id=\"name\">Ada</author>")
        .expect("the same entry twice");
    assert_eq!(same.author.get("name").map(String::as_str), Some("Ada"));

    let err = translation("<author id=\"name\">Ada</author><author id=\"name\">Eve</author>")
        .expect_err("one key holds one value");
    assert!(
        matches!(&err, XmlError::RepeatedChild { child, .. } if child == "author"),
        "got {err:?}"
    );
}

#[test]
fn a_second_value_of_an_object_id_is_refused() {
    let err = from_xml::<TranslationDetails>(
        "<translations xmlns=\"http://schemas.openehr.org/v1\">\
         <language><terminology_id><value>ISO_639-1</value><value>other</value></terminology_id>\
         <code_string>de</code_string></language><author id=\"name\">Ada</author></translations>",
    )
    .expect_err("a TERMINOLOGY_ID holds one value");
    assert!(
        matches!(&err, XmlError::RepeatedChild { child, .. } if child == "value"),
        "got {err:?}"
    );
}

/// A composition with one EVALUATION that holds `extra` as well.
fn evaluation_with(extra: &str) -> String {
    let composition: Composition = openehr_its::json::from_canonical_json(include_str!(
        "../vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .expect("the vendored composition");
    let xml = to_xml(&composition, "composition", Namespace::V1).expect("its XML form");
    let (before, content) = xml.split_once("<content ").expect("it has content");
    let (tag, rest) = content.split_once('>').expect("the start tag closes");
    format!("{before}<content {tag}>{extra}{rest}")
}

/// ITS-XML 1.0.2 `Content.xsd` spells `ENTRY.workflow_id` as `work_flow_id`.
#[test]
fn the_schema_spelling_of_workflow_id_is_read() {
    let reference = "<id xsi:type=\"GENERIC_ID\"><value>flow-1</value><scheme>s</scheme></id>\
                     <namespace>local</namespace><type>ANY</type>";
    let read: Composition = from_xml(&evaluation_with(&format!(
        "<work_flow_id>{reference}</work_flow_id>"
    )))
    .expect("a document of the published schema");
    let json = openehr_its::json::to_canonical_json(&read);
    assert!(
        json.contains("\"workflow_id\"") && json.contains("flow-1"),
        "{json}"
    );

    let err = from_xml::<Composition>(&evaluation_with(&format!(
        "<work_flow_id>{reference}</work_flow_id><workflow_id>{reference}</workflow_id>"
    )))
    .expect_err("both spellings are one attribute");
    assert!(
        matches!(&err, XmlError::RepeatedChild { owner, .. } if owner == "EVALUATION"),
        "got {err:?}"
    );
}

/// Comments, processing instructions, references and line ends inside a value
/// (XML 1.0 §2.5, §2.6, §4.1 and §2.11): the value is the character data.
#[test]
fn a_value_is_its_character_data_and_nothing_else() {
    for (written, read) in [
        ("Hyper<!-- a note -->tension", "Hypertension"),
        ("Hyper<?tool state?>tension", "Hypertension"),
        ("a &lt; b &amp; c &#62; &#x64;", "a < b & c > d"),
        ("first\r\nsecond\rthird", "first\nsecond\nthird"),
        ("<![CDATA[first\r\nsecond]]>", "first\nsecond"),
        ("kept&#13;as written", "kept\ras written"),
        ("  spaces kept  ", "  spaces kept  "),
    ] {
        let value = text(&format!("<value>{written}</value>")).expect("character data");
        assert_eq!(value.value, read, "{written:?}");
    }
}

#[test]
fn an_entity_the_document_cannot_resolve_is_refused() {
    text("<value>a &nbsp; b</value>").expect_err("no DTD declares the entity");
}

/// XML Schema 1.1 Part 1 §3.3.4.3: only a `nillable` element may carry
/// `xsi:nil`, and the schemas declare none.
#[test]
fn a_nil_element_is_refused() {
    for nil in ["true", "false"] {
        let err = text(&format!(
            "<value xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:nil=\"{nil}\"/>"
        ))
        .expect_err("no element of the schemas is nillable");
        assert!(
            matches!(&err, XmlError::NilElement { element, .. } if element == "value"),
            "got {err:?}"
        );
    }
}

/// Namespaces in XML 1.0 §4: the prefix a document binds to a namespace has no
/// meaning itself, so `i:type` names the class as `xsi:type` does.
#[test]
fn the_schema_instance_prefix_is_the_documents_own() {
    let composition: Composition = openehr_its::json::from_canonical_json(include_str!(
        "../vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .expect("the vendored composition");
    let xml = to_xml(&composition, "composition", Namespace::V1).expect("its XML form");
    let renamed = xml
        .replace("xmlns:xsi=", "xmlns:i=")
        .replace("xsi:type=", "i:type=");
    assert!(renamed.contains(" i:type="), "{renamed}");
    let read: Composition = from_xml(&renamed).expect("the same document, another prefix");
    assert_eq!(read, composition);
}
