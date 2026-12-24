// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The segments of the dump.

use std::convert::Infallible;

use super::export::Segments;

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
