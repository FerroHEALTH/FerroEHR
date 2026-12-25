// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a relay between a server and `PostgreSQL` reads of a protocol message
//! (PostgreSQL Frontend/Backend Protocol, §Message Formats).

/// The text up to the first zero byte of `bytes`, and what follows it.
pub(crate) fn cstr(bytes: &[u8]) -> (String, &[u8]) {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let rest = bytes.get(end + 1..).unwrap_or_default();
    (
        String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).into_owned(),
        rest,
    )
}

/// The length a message header at the start of `buf` declares, from its
/// four length bytes at `at`, when they have arrived.
pub(crate) fn declared(buf: &[u8], at: usize) -> Option<usize> {
    let bytes: [u8; 4] = buf.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(bytes)).ok()
}

/// Takes the first whole message off `buf`, its type byte first; `None` while
/// it has not all arrived.
pub(crate) fn next(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    let len = declared(buf, 1)?;
    (buf.len() > len).then(|| buf.drain(..=len).collect())
}
