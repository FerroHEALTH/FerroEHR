// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The external code sets carry what TERM 3.1.0 adds to them: the DICOM media
//! types (SPECTERM-26) and the languages SPECTERM-36 restores and adds.
//!
//! `docs/specs/openehr/TERM/docs/SupportTerminology/master00-amendment_record.adoc`
//! records both; `xx` is no language of the set and `application/dcm` no media
//! type of it.

use openehr_term::bundle::openehr;

#[test]
fn the_additions_of_term_3_1_0_are_in_the_external_code_sets() {
    let bundle = openehr();
    for (set, code) in [
        ("media_types", "application/dicom"),
        ("media_types", "application/dicom+json"),
        ("media_types", "application/dicom+xml"),
        ("languages", "pt-pt"),
        ("languages", "ro-md"),
        ("languages", "ru-md"),
    ] {
        assert!(bundle.is_valid_external_code(set, code), "{set} {code}");
    }
    for (set, code) in [("media_types", "application/dcm"), ("languages", "xx")] {
        assert!(!bundle.is_valid_external_code(set, code), "{set} {code}");
    }
}
