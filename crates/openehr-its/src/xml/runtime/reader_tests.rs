// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the reader holds of a document as it opens and reads its elements.

use std::borrow::Cow;

use super::{XmlEvent, XmlReader};

/// An open element keeps its name as the document holds it, prefix, empty
/// element, attributes and multi-byte text before it included, with no copy.
#[test]
fn an_open_element_borrows_its_name() {
    let xml = "<?xml version=\"1.0\"?>\n<v1:a xmlns:v1=\"urn:x\">é<!-- b --><b k=\"1\"/>\n<v1:c\n/><![CDATA[<d>]]><d>e</d></v1:a>";
    let mut reader = XmlReader::new(xml);
    let mut names = Vec::new();
    loop {
        match reader.read().expect("well-formed") {
            XmlEvent::Start(start) => {
                let frame = reader.frames.last().expect("the element is open");
                assert!(matches!(frame.element, Cow::Borrowed(_)), "{}", start.name);
                assert_eq!(frame.element, start.name);
                names.push(start.name);
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    assert_eq!(names, ["a", "b", "c", "d"]);
}

/// Attributes and text are read where the document holds them; one written
/// with a reference in it is held as what it stands for.
#[test]
fn attributes_and_text_are_borrowed_but_for_a_reference() {
    let mut reader = XmlReader::new("<a k=\"é1\" m=\"x&amp;y\">text</a>");
    let XmlEvent::Start(start) = reader.read().expect("well-formed") else {
        panic!("the start tag comes first");
    };
    assert!(
        matches!(start.attrs.as_slice(), [
            (Cow::Borrowed("k"), Cow::Borrowed("é1")),
            (Cow::Borrowed("m"), Cow::Owned(read)),
        ] if read == "x&y"),
        "{start:?}"
    );
    assert!(matches!(
        reader.read().expect("well-formed"),
        XmlEvent::Text(Cow::Borrowed("text"))
    ));
}

/// The path of each element as the reader opens it.
fn opened_paths(xml: &str) -> Vec<String> {
    let mut reader = XmlReader::new(xml);
    let mut paths = Vec::new();
    loop {
        match reader.read().expect("well-formed") {
            XmlEvent::Start(_) => paths.push(reader.located_open().path),
            XmlEvent::Eof => return paths,
            _ => {}
        }
    }
}

/// Each child is numbered among the earlier siblings of its own name, a
/// repeated name continuing its count and a new name starting at 1.
#[test]
fn siblings_are_numbered_per_name_in_document_order() {
    let paths = opened_paths("<a><b/><c/><b><d/><d/></b><c/><b/></a>");
    assert_eq!(
        paths,
        [
            "/a",
            "/a/b[1]",
            "/a/c[1]",
            "/a/b[2]",
            "/a/b[2]/d[1]",
            "/a/b[2]/d[2]",
            "/a/c[2]",
            "/a/b[3]",
        ]
    );
}
