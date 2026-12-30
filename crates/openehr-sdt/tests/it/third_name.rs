// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A node under the id of siblings that all have a fixed name, whose own name
//! is none of theirs.
//!
//! Each object of a container constrains the instances that conform to it, as
//! many as its occurrences allow (ADL 1.4 `master05-cadl.adoc` §Occurrences),
//! and a constrained attribute does not take any value (AOM 1.4
//! `c_attribute.adoc`, `any_allowed`).

use openehr_sdt::rm_instance::ValidationKind;

use super::renamed_nodes::{bounds, elements, found};

/// Its content has to hold to one of the siblings.
#[test]
fn the_content_of_a_node_under_a_third_name_is_checked() {
    let wt = elements(&[(&["X"], bounds(0, Some(1))), (&["Y"], bounds(0, Some(2)))]);
    let out_of_range = found(&wt, &[("X", 99)]);
    assert_eq!(out_of_range.len(), 1, "{out_of_range:?}");
    assert_eq!(found(&wt, &[("Z", 99)]).len(), 1, "alone");
    assert_eq!(found(&wt, &[("X", 1), ("Z", 99)]).len(), 1, "beside X");
}

/// It is counted: the siblings allow three of the id together.
#[test]
fn a_node_under_a_third_name_is_counted() {
    let wt = elements(&[(&["X"], bounds(0, Some(1))), (&["Y"], bounds(0, Some(2)))]);
    let four = [("Z", 1), ("Z", 2), ("Z", 3), ("Z", 4)];
    assert_eq!(found(&wt, &four), [ValidationKind::Occurrences]);
}
