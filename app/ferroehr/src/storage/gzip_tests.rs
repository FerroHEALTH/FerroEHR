// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use std::io::{Read as _, Write as _};

use super::{GzipError, deflate, inflate};

/// A deterministic byte stream of `n` bytes from `seed` (xorshift), drawn
/// from `alphabet` so the matches range from none to many.
fn noise(n: usize, seed: u64, alphabet: &[u8]) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            alphabet[usize::try_from(x % u64::try_from(alphabet.len()).unwrap()).unwrap()]
        })
        .collect()
}

/// Every input the cases round-trip: the edges of the codes and of the
/// stored-block size, runs past the longest match and distances at the
/// farthest, noise of every density, and the JSON shapes the store holds.
fn inputs() -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"a".to_vec(),
        b"abc".to_vec(),
        b"abcd".to_vec(),
        b"abcdabcd".to_vec(),
        vec![b'x'; 258],
        vec![b'x'; 259],
        vec![b'x'; 100_000],
        (0..=255u8).collect(),
        (0..=255u8).cycle().take(70_000).collect(),
    ];
    for (n, alphabet) in [
        (1_000, &b"ab"[..]),
        (40_000, b"abcdefgh"),
        (70_000, b"{}[]\":,abcdefghijklmnopqrstuvwxyz0123456789"),
        (5_000, &*(0..=255u8).collect::<Vec<_>>()),
    ] {
        for seed in 1..4 {
            all.push(noise(n, seed, alphabet));
        }
    }
    // A block repeated at exactly the farthest distance, and one past it.
    for gap in [32_768 - 16, 32_768 - 15, 32_768] {
        let head = noise(16, 9, b"abcdefghijklmnop");
        let mut text = head.clone();
        text.extend(noise(gap - 16, 11, &(0..=255u8).collect::<Vec<_>>()));
        text.extend(&head);
        all.push(text);
    }
    let record = br#"{"_type":"ELEMENT","name":{"_type":"DV_TEXT","value":"Result"},"value":{"_type":"DV_QUANTITY","magnitude":7.2,"units":"mmol/l"}}"#;
    all.push(record.repeat(400));
    all.push("é€😀 clinical text, multi-byte".repeat(300).into_bytes());
    all
}

#[test]
fn every_member_inflates_to_its_text_by_this_reader_and_by_flate2() {
    for text in inputs() {
        let member = deflate(&text);
        assert_eq!(inflate(&member).unwrap(), text, "{} bytes", text.len());
        let mut other = Vec::new();
        flate2::read::GzDecoder::new(&*member)
            .read_to_end(&mut other)
            .unwrap();
        assert_eq!(other, text, "{} bytes through flate2", text.len());
    }
}

#[test]
fn a_member_is_the_same_bytes_for_the_same_text_and_compresses_json() {
    let text = br#"{"_type":"DV_TEXT","value":"x"}"#.repeat(200);
    assert_eq!(deflate(&text), deflate(&text));
    assert!(
        deflate(&text).len() * 10 < text.len(),
        "{}",
        deflate(&text).len()
    );
    assert_eq!(
        &deflate(b"")[..10],
        &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff]
    );
}

#[test]
fn the_reader_reads_what_flate2_writes_at_every_level_and_with_header_fields() {
    for text in inputs() {
        for level in [0, 1, 6, 9] {
            let mut encoder = flate2::GzBuilder::new()
                .filename("body.json")
                .comment("a comment")
                .extra(vec![1, 2, 3])
                .write(Vec::new(), flate2::Compression::new(level));
            encoder.write_all(&text).unwrap();
            let member = encoder.finish().unwrap();
            assert_eq!(inflate(&member).unwrap(), text, "level {level}");
        }
    }
}

#[test]
fn a_damaged_member_is_refused_never_read_short() {
    let text = noise(5_000, 3, b"abcdefgh");
    let member = deflate(&text);
    assert_eq!(inflate(&member[..5]), Err(GzipError::Truncated));
    assert_eq!(inflate(b"not gzip, long enough"), Err(GzipError::Header));
    let mut crc = member.clone();
    let at = crc.len() - 8;
    crc[at] ^= 1;
    assert_eq!(inflate(&crc), Err(GzipError::Checksum));
    let mut size = member.clone();
    let at = size.len() - 4;
    size[at] ^= 1;
    assert!(matches!(inflate(&size), Err(GzipError::Deflate(_))));
    let mut data = member.clone();
    data[20] ^= 0xff;
    assert!(inflate(&data).is_err());
    let mut longer = member.clone();
    longer.insert(member.len() - 8, 0);
    assert!(matches!(inflate(&longer), Err(GzipError::Deflate(_))));
}
