// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, clippy::panic, reason = "a test that fails loud")]

//! What a sender's document says beside what its type holds is refused, never
//! dropped, while a document a store holds already is read as before.
//! A request payload "MUST conform to the published XSDs" (ITS-REST
//! `docs/overview/Resources.md` §XML Format), whose complex types hold elements
//! alone and whose single-valued elements occur once (XML Schema 1.1 Part 1
//! §3.4.4.2).

use openehr_base::omission::from_sender;
use openehr_base::prelude::TranslationDetails;
use openehr_its::json::from_canonical_json;
use openehr_its::xml::runtime::{Namespace, XmlError, from_xml, from_xml_rooted, to_xml};
use openehr_rm::prelude::{Composition, DvTextData};

fn text(inner: &str) -> Result<DvTextData, XmlError> {
    let _sender = from_sender();
    stored_text(inner)
}

/// [`text`] of a document nobody sends.
fn stored_text(inner: &str) -> Result<DvTextData, XmlError> {
    from_xml_rooted(
        &format!("<name xmlns=\"http://schemas.openehr.org/v1\">{inner}</name>"),
        "name",
    )
}

/// The path the refusal points at and what it says of the element there.
fn refused<T: std::fmt::Debug>(read: Result<T, XmlError>) -> (String, String) {
    match read.expect_err("the document is refused") {
        XmlError::Content { location, detail } => (location.path, detail),
        other => panic!("a refusal of the content, got {other:?}"),
    }
}

#[test]
fn a_second_single_valued_element_is_refused() {
    let (path, detail) = refused(text("<value>first</value><value>second</value>"));
    assert_eq!(path, "/name/value[2]");
    assert!(detail.contains("occurs again in DV_TEXT"), "{detail}");
}

/// The refusal names the type and never the text, which may be clinical.
#[test]
fn text_beside_child_elements_is_refused_without_quoting_it() {
    for stray in ["stray", "<![CDATA[stray]]>", "&#160;", "&amp;"] {
        let (path, detail) = refused(text(&format!("<value>kept</value>{stray}")));
        assert_eq!(path, "/name", "{stray}");
        assert!(
            detail.contains("text beside its child elements") && !detail.contains("stray"),
            "{stray}: {detail}"
        );
    }
}

/// White space between elements lays a document out (XML 1.0 §2.10), also as a
/// reference and around a comment.
#[test]
fn white_space_between_elements_says_nothing() {
    for (before, after) in [
        ("\r\n\t ", " \n"),
        ("&#32;", "&#x9;"),
        (" <!-- a note --> ", ""),
    ] {
        let read = text(&format!("{before}<value>  kept  </value>{after}"))
            .expect("white space lays a document out");
        assert_eq!(read.value, "  kept  ", "{before:?} {after:?}");
    }
}

fn translation(authors: &str) -> Result<TranslationDetails, XmlError> {
    let _sender = from_sender();
    stored_translation(authors)
}

/// [`translation`] of a document nobody sends.
fn stored_translation(authors: &str) -> Result<TranslationDetails, XmlError> {
    from_xml(&format!(
        "<translations xmlns=\"http://schemas.openehr.org/v1\">\
         <language><terminology_id><value>ISO_639-1</value></terminology_id>\
         <code_string>de</code_string></language>{authors}</translations>"
    ))
}

/// The schema lets a dictionary key occur again. A repeat that says the same
/// loses nothing; one with another value cannot be kept beside the first.
#[test]
fn a_dictionary_key_with_a_second_value_is_refused() {
    let same = translation("<author id=\"name\">Ada</author><author id=\"name\">Ada</author>")
        .expect("the same entry twice");
    assert_eq!(same.author.get("name").map(String::as_str), Some("Ada"));

    let (path, detail) = refused(translation(
        "<author id=\"name\">Ada</author><author id=\"name\">Eve</author>",
    ));
    assert_eq!(path, "/translations/author[2]");
    assert!(
        detail.contains("a second value") && !detail.contains("Eve"),
        "{detail}"
    );
}

#[test]
fn a_second_value_of_an_object_id_is_refused() {
    let _sender = from_sender();
    let (path, detail) = refused(from_xml::<TranslationDetails>(
        "<translations xmlns=\"http://schemas.openehr.org/v1\">\
         <language><terminology_id><value>ISO_639-1</value><value>other</value></terminology_id>\
         <code_string>de</code_string></language><author id=\"name\">Ada</author></translations>",
    ));
    assert_eq!(path, "/translations/language[1]/terminology_id[1]/value[2]");
    assert!(detail.contains("occurs again"), "{detail}");
}

/// The two spellings of `ENTRY.workflow_id` are one attribute.
#[test]
fn an_attribute_given_under_both_its_spellings_is_refused() {
    let composition: Composition = from_canonical_json(include_str!(
        "../vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .expect("the vendored composition");
    let xml = to_xml(&composition, "composition", Namespace::V1).expect("its XML form");
    let (before, content) = xml.split_once("<content ").expect("it has content");
    let (tag, rest) = content.split_once('>').expect("the start tag closes");
    let flow = "<id xsi:type=\"GENERIC_ID\"><value>flow-1</value><scheme>s</scheme></id>\
                <namespace>local</namespace><type>ANY</type>";
    let _sender = from_sender();
    let (_, detail) = refused(from_xml::<Composition>(&format!(
        "{before}<content {tag}><work_flow_id>{flow}</work_flow_id>\
         <workflow_id>{flow}</workflow_id>{rest}"
    )));
    assert!(detail.contains("occurs again in EVALUATION"), "{detail}");
}

/// XML Schema 1.1 Part 1 §3.3.4.3: only a `nillable` element may carry
/// `xsi:nil`, and the schemas declare none.
#[test]
fn a_nil_element_is_refused_under_any_prefix() {
    for (prefix, nil) in [("xsi", "true"), ("xsi", "false"), ("i", "true")] {
        let (path, detail) = refused(text(&format!(
            "<value xmlns:{prefix}=\"http://www.w3.org/2001/XMLSchema-instance\" \
             {prefix}:nil=\"{nil}\"/>"
        )));
        assert_eq!(path, "/name/value[1]");
        assert!(detail.contains("xsi:nil"), "{detail}");
    }
}

/// The refusal names the attribute and never its value. A prefix says nothing for it
/// but the two that XML and XML Schema give a meaning.
#[test]
fn an_attribute_the_schemas_do_not_declare_is_refused() {
    let document = |attributes: &str| {
        format!(
            "<translations xmlns=\"http://schemas.openehr.org/v1\">\
             <language><terminology_id><value>ISO_639-1</value></terminology_id>\
             <code_string {attributes}>de</code_string></language>\
             <author id=\"name\">Ada</author></translations>"
        )
    };
    for (attributes, named) in [
        ("comment=\"stray\"", "comment"),
        ("xml:lang=\"stray\"", "xml:lang"),
        ("xmlns:a=\"urn:a\" a:note=\"stray\"", "a:note"),
    ] {
        let _sender = from_sender();
        let (path, detail) = refused(from_xml::<TranslationDetails>(&document(attributes)));
        assert_eq!(path, "/translations/language[1]/code_string[1]", "{named}");
        assert!(
            detail.contains(&format!("the attribute {named},")) && !detail.contains("stray"),
            "{named}: {detail}"
        );
    }
    let layout =
        document("xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\" i:schemaLocation=\"a b\"");
    let _sender = from_sender();
    from_xml::<TranslationDetails>(&layout).expect("a schema location says nothing of the data");
}

/// A stored document with such an attribute is read, without it.
#[test]
fn a_stored_document_with_an_undeclared_attribute_is_read() {
    let read: TranslationDetails = from_xml(
        "<translations xmlns=\"http://schemas.openehr.org/v1\" note=\"stray\">\
         <language><terminology_id><value>ISO_639-1</value></terminology_id>\
         <code_string>de</code_string></language><author id=\"name\">Ada</author></translations>",
    )
    .expect("a stored document is read");
    assert_eq!(read.author.get("name").map(String::as_str), Some("Ada"));
}

/// A store may hold a document from before these rules, and it is read: loose text and
/// `xsi:nil` say nothing, and the last of two values is kept.
#[test]
fn a_stored_document_is_read_as_before() {
    for (inner, value) in [
        ("<value>first</value><value>second</value>", "second"),
        ("<value>kept</value>stray", "kept"),
        (
            "<value xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
             xsi:nil=\"false\">kept</value>",
            "kept",
        ),
    ] {
        let read = stored_text(inner).unwrap_or_else(|e| panic!("{inner}: {e}"));
        assert_eq!(read.value, value, "{inner}");
    }
    let read =
        stored_translation("<author id=\"name\">Ada</author><author id=\"name\">Eve</author>")
            .expect("the last value is kept");
    assert_eq!(read.author.get("name").map(String::as_str), Some("Eve"));
}
