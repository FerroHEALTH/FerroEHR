// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The segments of the dump.

use std::convert::Infallible;

use serde_json::{Value, json};

use super::export::Segments;
use super::{ReleasedVersion, version_document_of, version_payload};

/// The number of records in each segment that records of `sizes` bytes make
/// under `limit`, in order, each segment a JSON array under its own name.
fn segments(sizes: &[usize], limit: usize) -> Vec<usize> {
    let mut held = Vec::new();
    let mut names = Vec::new();
    let mut write = |name: &str, bytes: &[u8]| {
        let records: Vec<String> = serde_json::from_slice(bytes).expect("a JSON array of records");
        names.push(name.to_owned());
        held.push(records.len());
        Ok::<(), Infallible>(())
    };
    let mut segments = Segments::new("segment", limit);
    for size in sizes {
        // A JSON string of `size` bytes, its quotes included.
        let record = format!("\"{}\"", "x".repeat(size - 2));
        segments
            .push(record.as_bytes(), &mut write)
            .expect("the segment is taken");
    }
    let listed = segments
        .finish(&mut write)
        .expect("the last segment is taken");
    assert_eq!(listed, names, "every segment is named, in order");
    let expected: Vec<String> = (0..names.len())
        .map(|n| format!("segment-{n:04}.json"))
        .collect();
    assert_eq!(names, expected);
    held
}

#[test]
fn segments_group_greedily_under_the_limit() {
    // Three 40-byte records, limit 100 → [0,1] then [2].
    assert_eq!(segments(&[40, 40, 40], 100), [2, 1]);
}

#[test]
fn one_record_per_segment_when_each_exceeds_the_limit() {
    assert_eq!(segments(&[200, 200], 100), [1, 1]);
}

#[test]
fn a_single_oversized_record_is_its_own_segment() {
    // The 250-byte record cannot fit but still gets a segment of its own;
    // the two small ones share the next.
    assert_eq!(segments(&[250, 10, 10], 100), [1, 2]);
}

#[test]
fn everything_fits_in_one_segment() {
    assert_eq!(segments(&[10, 10, 10], 1000), [3]);
}

#[test]
fn no_records_no_segments() {
    assert_eq!(segments(&[], 100), Vec::<usize>::new());
}

/// The XML of a version of RM 1.1.0 whose COMPOSITION holds `content`.
fn released_document(content: &Value) -> String {
    let text = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    let code = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology } })
    };
    let coded = |value: &str, of: &str| json!({ "_type": "DV_CODED_TEXT", "value": value, "defining_code": code("openehr", of) });
    let author = json!({ "_type": "PARTY_IDENTIFIED", "name": "conformance tester" });
    let envelope = json!({
        "_type": "ORIGINAL_VERSION",
        "uid": { "_type": "OBJECT_VERSION_ID",
            "value": "8849182c-82ad-4088-a07f-48ead4180515::cdr.example::1" },
        "contribution": { "_type": "OBJECT_REF", "namespace": "local", "type": "CONTRIBUTION",
            "id": { "_type": "HIER_OBJECT_ID", "value": "0b1a6a3e-5d0c-4a53-9d53-2b1b0d6a8f11" } },
        "commit_audit": { "_type": "AUDIT_DETAILS", "system_id": "cdr.example",
            "committer": author, "change_type": coded("creation", "249"),
            "time_committed": { "_type": "DV_DATE_TIME", "value": "2026-12-01T09:00:00Z" } },
        "lifecycle_state": coded("complete", "532"),
        "data": { "_type": "COMPOSITION", "name": text("archived"),
            "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
            "language": code("ISO_639-1", "en"), "territory": code("ISO_3166-1", "NL"),
            "category": coded("event", "433"), "composer": author, "content": [content] }
    });
    version_document_of::<ReleasedVersion>(&envelope).expect("the document")
}

/// An archive may hold what RM 1.1.0 defines, and no `CITATION`, which only the
/// BMM file of that release names.
#[test]
fn an_archived_document_holds_what_the_text_of_its_release_defines() {
    let node = |class: &str, id: &str| {
        json!({ "_type": class, "name": { "_type": "DV_TEXT", "value": "node" },
            "archetype_node_id": id })
    };
    let mut leaf = node("ELEMENT", "at0002");
    leaf["value"] = json!({ "_type": "DV_TEXT", "value": "synthetic" });
    let mut entry = node("GENERIC_ENTRY", "openEHR-EHR-GENERIC_ENTRY.msg.v1");
    entry["data"] = node("ITEM_TREE", "at0001");
    entry["data"]["items"] = json!([leaf]);
    let reference = json!({ "_type": "LOCATABLE_REF", "namespace": "local", "type": "COMPOSITION",
        "id": { "_type": "HIER_OBJECT_ID", "value": "8849182c-82ad-4088-a07f-48ead4180515" } });
    let mut citation = node("CITATION", "at0003");
    citation["source_ref"] = reference.clone();
    citation["source_parent_ref"] = reference;
    citation["resolved"] = leaf;

    let read = version_payload("COMPOSITION", &released_document(&entry));
    let read = read.expect("the released form is loaded");
    assert_eq!(read["content"][0]["data"]["_type"], "ITEM_TREE");
    let document = released_document(&citation);
    assert!(document.contains("CITATION"), "{document}");
    assert!(version_payload("COMPOSITION", &document).is_err());
}
