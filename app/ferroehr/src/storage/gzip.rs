// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One gzip member (RFC 1952) of a stored body, written and read in the
//! memory of the bytes themselves.
//!
//! The writer emits a single DEFLATE block of the fixed Huffman codes (RFC
//! 1951 §3.2.6) over greedy LZ77 matches found through a hash table on the
//! stack, with the input as its own window, so a commit allocates only the
//! member it stores. The reader takes the inflated size from the member's
//! `ISIZE` and inflates in one call into a buffer of that size, so a read
//! allocates only the text it serves; it reads any member a gzip writer
//! produces, the stored blocks the migration wrote among them. No openEHR
//! spec governs how the server stores the bytes: our own design (#7558).

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

/// The fixed member header: deflate, no flags, no time, the default
/// extra flags and an unknown system (RFC 1952 §2.3.1).
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];

/// The bits of the hash a position is filed under.
const HASH_BITS: u32 = 12;

/// The shortest match the writer looks for: four bytes, the hashed width.
const MIN_MATCH: usize = 4;

/// The longest match DEFLATE codes (RFC 1951 §3.2.5).
const MAX_MATCH: usize = 258;

/// The farthest distance DEFLATE codes (RFC 1951 §3.2.5).
const MAX_DISTANCE: usize = 32_768;

/// The most bytes one stored block holds (RFC 1951 §3.2.4).
const MAX_STORED: usize = 65_535;

/// The first length of each length code 257 to 285, then its extra bits
/// (RFC 1951 §3.2.5).
const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

/// The first distance of each distance code 0 to 29, then its extra bits
/// (RFC 1951 §3.2.5).
const DISTANCES: [(u16, u8); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (16385, 13),
    (24577, 13),
];

/// Why a stored member does not read back.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GzipError {
    /// The bytes do not open with a deflate gzip header (RFC 1952 §2.3.1).
    #[error("not a gzip member of deflate data")]
    Header,
    /// The member ends inside its header or trailer.
    #[error("the gzip member is truncated")]
    Truncated,
    /// The DEFLATE data does not decode, or decodes to another length than
    /// the member's `ISIZE` or past its end.
    #[error("the deflate data does not decode to the member's size: {0:?}")]
    Deflate(TINFLStatus),
    /// The member's `ISIZE` does not fit this platform's memory.
    #[error("the gzip member's size does not fit in memory")]
    Size(#[source] std::num::TryFromIntError),
    /// The decoded bytes do not carry the member's CRC-32.
    #[error("the gzip member fails its CRC-32")]
    Checksum,
}

/// Bits written least significant first into bytes (RFC 1951 §3.1.1).
struct Bits {
    out: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    /// The low `count` bits of `value`, the first bit the least significant.
    fn put(&mut self, value: u32, count: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.held.to_le_bytes()[0]);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// A Huffman code of `count` bits, which DEFLATE packs most significant
    /// bit first (RFC 1951 §3.1.1).
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (32 - count), count);
    }

    /// The literal or length symbol `symbol` in the fixed code (RFC 1951
    /// §3.2.6).
    fn symbol(&mut self, symbol: u16) {
        let s = u32::from(symbol);
        match symbol {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xc0 + s - 280, 8),
        }
    }

    /// The bytes written, the last one padded with zero bits.
    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.held.to_le_bytes()[0]);
        }
        self.out
    }
}

/// The code and extra bits of `value` in `table`, whose first entries are
/// ascending: the last entry not above `value`.
fn coded(table: &[(u16, u8)], value: usize) -> (u16, u32, u8) {
    let at = table
        .partition_point(|&(first, _)| usize::from(first) <= value)
        .saturating_sub(1);
    let (first, extra) = table.get(at).copied().unwrap_or((0, 0));
    let rest = u32::try_from(value - usize::from(first)).unwrap_or_default();
    (u16::try_from(at).unwrap_or_default(), rest, extra)
}

/// The hash of the four bytes at the front of `bytes`, `None` when fewer
/// remain.
fn hash(bytes: &[u8]) -> Option<usize> {
    let four: [u8; 4] = bytes.get(..MIN_MATCH)?.try_into().ok()?;
    let mixed = u32::from_le_bytes(four).wrapping_mul(0x9e37_79b1);
    usize::try_from(mixed >> (32 - HASH_BITS)).ok()
}

/// The length of the common prefix of `a` and `b`, at most [`MAX_MATCH`].
fn common(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .zip(b)
        .take(MAX_MATCH)
        .take_while(|(x, y)| x == y)
        .count()
}

/// One gzip member of `text`.
#[must_use]
pub fn deflate(text: &[u8]) -> Vec<u8> {
    let mut bits = Bits {
        out: Vec::with_capacity(HEADER.len() + (text.len() >> 2) + 64),
        held: 0,
        count: 0,
    };
    bits.out.extend_from_slice(&HEADER);
    // NOTE: RFC 1951 §3.2.3, one final block (BFINAL 1) of the fixed codes (BTYPE 01).
    bits.put(1, 1);
    bits.put(1, 2);
    // NOTE: our own design (#7558), a slot holds a position plus one, zero for none.
    let mut slots = [0u32; 1 << HASH_BITS];
    let mut at = 0;
    while let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
        let found = hash(rest).and_then(|h| {
            let slot = slots.get_mut(h)?;
            let before = usize::try_from(*slot).ok()?.checked_sub(1);
            *slot = u32::try_from(at + 1).ok()?;
            let from = before.filter(|&b| at - b <= MAX_DISTANCE)?;
            let length = common(text.get(from..)?, rest);
            (length >= MIN_MATCH).then_some((length, at - from))
        });
        let Some((length, distance)) = found else {
            bits.symbol(u16::from(rest.first().copied().unwrap_or_default()));
            at += 1;
            continue;
        };
        let (code, extra, width) = coded(&LENGTHS, length);
        bits.symbol(257 + code);
        bits.put(extra, u32::from(width));
        let (code, extra, width) = coded(&DISTANCES, distance);
        bits.code(u32::from(code), 5);
        bits.put(extra, u32::from(width));
        for next in at + 1..at + length {
            if let Some(slot) = text
                .get(next..)
                .and_then(hash)
                .and_then(|h| slots.get_mut(h))
            {
                *slot = u32::try_from(next + 1).unwrap_or_default();
            }
        }
        at += length;
    }
    bits.symbol(256);
    let mut out = bits.finish();
    if out.len() > HEADER.len() + stored_size(text.len()) {
        out.truncate(HEADER.len());
        store(&mut out, text);
    }
    out.extend_from_slice(&crc32fast::hash(text).to_le_bytes());
    // NOTE: RFC 1952 §2.3.1, ISIZE is the input size modulo 2^32.
    let low = u64::try_from(text.len()).unwrap_or(u64::MAX) & u64::from(u32::MAX);
    out.extend_from_slice(&u32::try_from(low).unwrap_or(u32::MAX).to_le_bytes());
    out
}

/// The bytes `text` takes as stored blocks: itself and five a block, one
/// block for an empty text (RFC 1951 §3.2.4).
#[must_use]
pub fn stored_size(len: usize) -> usize {
    len + 5 * len.div_ceil(MAX_STORED).max(1)
}

/// Writes `text` to `out` as stored blocks, the last one final.
fn store(out: &mut Vec<u8>, text: &[u8]) {
    // NOTE: RFC 1951 §3.2.4, a text the codes would grow is stored instead.
    let mut blocks = text.chunks(MAX_STORED).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        let length = u16::try_from(block.len()).unwrap_or(u16::MAX);
        out.push(u8::from(blocks.peek().is_none()));
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(block);
    }
}

/// Where the DEFLATE data of `member` starts, past the header and the
/// optional fields its flags name (RFC 1952 §2.3.1).
fn data_start(member: &[u8]) -> Result<usize, GzipError> {
    let fixed = member.get(..10).ok_or(GzipError::Truncated)?;
    if fixed.get(..3) != Some(&[0x1f, 0x8b, 8][..]) {
        return Err(GzipError::Header);
    }
    let flags = fixed.get(3).copied().unwrap_or_default();
    let mut at = 10;
    if flags & 4 != 0 {
        let length = member.get(at..at + 2).ok_or(GzipError::Truncated)?;
        at += 2 + usize::from(u16::from_le_bytes([
            length.first().copied().unwrap_or_default(),
            length.get(1).copied().unwrap_or_default(),
        ]));
    }
    for field in [8, 16] {
        if flags & field != 0 {
            let end = member
                .get(at..)
                .and_then(|rest| rest.iter().position(|&b| b == 0))
                .ok_or(GzipError::Truncated)?;
            at += end + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    Ok(at)
}

/// The bytes of the one gzip member `member`, checked against its `ISIZE`
/// and CRC-32.
///
/// # Errors
/// A [`GzipError`] when `member` is not one well-formed gzip member.
pub fn inflate(member: &[u8]) -> Result<Vec<u8>, GzipError> {
    let start = data_start(member)?;
    let end = member
        .len()
        .checked_sub(8)
        .filter(|&end| end >= start)
        .ok_or(GzipError::Truncated)?;
    let trailer = member.get(end..).ok_or(GzipError::Truncated)?;
    let word = |at: usize| {
        trailer
            .get(at..at + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(u32::from_le_bytes)
            .ok_or(GzipError::Truncated)
    };
    let (crc, size) = (word(0)?, word(4)?);
    let size = usize::try_from(size).map_err(GzipError::Size)?;
    let data = member.get(start..end).ok_or(GzipError::Truncated)?;
    // NOTE: RFC 1951 §3.2.5, two bits code at most 258 bytes, so a larger ISIZE is corrupt.
    if size > data.len().saturating_mul(1032).saturating_add(MAX_MATCH) {
        return Err(GzipError::Deflate(TINFLStatus::Failed));
    }
    let mut out = vec![0u8; size];
    let mut state = DecompressorOxide::new();
    let (status, read, written) = decompress(
        &mut state,
        data,
        &mut out,
        0,
        inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if status != TINFLStatus::Done || read != data.len() || written != size {
        return Err(GzipError::Deflate(status));
    }
    if crc32fast::hash(&out) != crc {
        return Err(GzipError::Checksum);
    }
    Ok(out)
}

/// The length of the text a gzip member holds, read from its `ISIZE` (RFC
/// 1952 §2.3.1) with nothing inflated.
///
/// # Errors
/// [`GzipError::Truncated`] when the member has no trailer.
pub fn inflated_len(member: &[u8]) -> Result<usize, GzipError> {
    let size = member
        .len()
        .checked_sub(4)
        .and_then(|at| member.get(at..))
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(u32::from_le_bytes)
        .ok_or(GzipError::Truncated)?;
    usize::try_from(size).map_err(GzipError::Size)
}

/// The first `len` bytes of the text a gzip member holds, or all of a
/// shorter text, inflating only as much of the member as they take. The CRC
/// covers the whole text, so it is not checked here.
///
/// # Errors
/// [`GzipError`] when the header is no gzip member's or the start of its
/// DEFLATE data is corrupt.
pub fn inflate_head(member: &[u8], len: usize) -> Result<Vec<u8>, GzipError> {
    let start = data_start(member)?;
    let data = member.get(start..).ok_or(GzipError::Truncated)?;
    let mut out = vec![0u8; len];
    let mut state = DecompressorOxide::new();
    let (status, _, written) = decompress(
        &mut state,
        data,
        &mut out,
        0,
        inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if !matches!(status, TINFLStatus::Done | TINFLStatus::HasMoreOutput) {
        return Err(GzipError::Deflate(status));
    }
    out.truncate(written);
    Ok(out)
}

#[cfg(test)]
#[path = "gzip_tests.rs"]
mod tests;
