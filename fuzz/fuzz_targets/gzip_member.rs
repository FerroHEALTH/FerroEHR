// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

#![no_main]
//! The gzip member a clinical `version.body` is stored as (#7558).
//!
//! The writer is the server's own DEFLATE encoder, so every input is written,
//! then read back by the server's reader and by miniz_oxide's reference
//! inflater over the bare DEFLATE data, and both must return the bytes
//! written. The member may not outgrow the stored form plus the gzip header
//! and trailer. The reader is also handed the raw input, since a damaged row
//! reaches it too: it may refuse it, never panic.

use libfuzzer_sys::fuzz_target;

#[path = "../../app/ferroehr/src/storage/gzip.rs"]
mod gzip;

fuzz_target!(|data: &[u8]| {
    let member = gzip::deflate(data);
    assert_eq!(gzip::inflate(&member).as_deref(), Ok(data));
    let deflated = &member[10..member.len() - 8];
    let reference = miniz_oxide::inflate::decompress_to_vec(deflated);
    assert_eq!(reference.as_deref().ok(), Some(data));
    assert!(member.len() <= gzip::stored_size(data.len()) + 18);
    let _ = gzip::inflate(data);
});
