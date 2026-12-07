// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The base64 text an expanded read builds from a blob as it streams in from
//! the store. No openEHR spec governs storage movement: our own design.

use base64::Engine as _;

use super::offload::b64;

/// The most room [`Base64Text::for_size`] reserves up front: the base64 of a
/// 96 MiB blob, past the largest a 64 MiB request body carries. No spec governs
/// this: our own bound.
const RESERVE_MAX: usize = 128 * 1024 * 1024;

/// A base64 encoder fed in chunks of any length: it encodes every whole
/// 3-byte group as it arrives and carries the remainder to the next chunk.
#[derive(Debug, Default)]
pub(super) struct Base64Text {
    out: String,
    carry: Vec<u8>,
}

impl Base64Text {
    /// An encoder whose text has room for a blob of `size` unencoded bytes, so
    /// it never grows by reallocation, which holds the old and the new buffer
    /// at once (#7226). The room is capped at [`RESERVE_MAX`]: the size comes
    /// from a stored record, which the read proves only afterwards.
    pub(super) fn for_size(size: u64) -> Self {
        let encoded = usize::try_from(size.div_ceil(3).saturating_mul(4)).unwrap_or(RESERVE_MAX);
        Self {
            out: String::with_capacity(encoded.min(RESERVE_MAX)),
            carry: Vec::with_capacity(3),
        }
    }

    /// Appends the encoding of `chunk`.
    pub(super) fn push(&mut self, mut chunk: &[u8]) {
        if !self.carry.is_empty() {
            let wanted = 3 - self.carry.len();
            let (head, rest) = chunk.split_at(wanted.min(chunk.len()));
            self.carry.extend_from_slice(head);
            chunk = rest;
            if self.carry.len() < 3 {
                return;
            }
            b64().encode_string(&self.carry, &mut self.out);
            self.carry.clear();
        }
        let whole = chunk.len() - chunk.len() % 3;
        let (groups, tail) = chunk.split_at(whole);
        b64().encode_string(groups, &mut self.out);
        self.carry.extend_from_slice(tail);
    }

    /// The finished, padded text.
    pub(super) fn finish(mut self) -> String {
        b64().encode_string(&self.carry, &mut self.out);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::{Base64Text, RESERVE_MAX};
    use crate::multimedia::offload::b64;

    #[test]
    fn a_text_sized_for_its_blob_never_grows() {
        let raw = vec![0x42u8; 1000];
        let mut text = Base64Text::for_size(1000);
        let room = text.out.capacity();
        assert!(
            room >= 1336,
            "room for the 1336 characters of 1000 bytes, got {room}"
        );
        for chunk in raw.chunks(7) {
            text.push(chunk);
        }
        assert_eq!(text.out.capacity(), room, "the text grew by reallocation");
        assert_eq!(text.finish(), b64().encode(&raw));
        assert!(Base64Text::for_size(u64::MAX).out.capacity() <= RESERVE_MAX);
    }
}
