// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use super::*;

/// The threshold the tests spool past.
const THRESHOLD: usize = 1000;

/// `n` bytes that are not one repeated value.
fn raw(n: usize) -> Vec<u8> {
    (0..n)
        .map(|i| u8::try_from((i * 7 + i.div_euclid(251)) % 256).expect("a byte"))
        .collect()
}

/// A canonical JSON body with one `DV_MULTIMEDIA` whose `data` is `data`.
fn body(data: &str) -> String {
    format!(
        "{{\"_type\":\"COMPOSITION\",\"content\":[{{\"value\":{{\"_type\":\"DV_MULTIMEDIA\",\
         \"media_type\":{{\"code_string\":\"image/png\"}},\"data\" : \"{data}\",\"size\":1}}}}],\
         \"name\":{{\"value\":\"data\"}}}}"
    )
}

/// `text` read in frames of `frame` bytes.
fn spooled(text: &str, frame: usize) -> (Spools, Bytes, SpoolGuard) {
    let spools = Spools::default();
    let mut spool = BodySpool::new(spools.clone(), THRESHOLD, 16);
    for piece in text.as_bytes().chunks(frame) {
        spool.feed(piece);
    }
    let (out, guard) = spool.finish();
    (spools, out, guard)
}

/// The placeholder a rewritten body holds in place of its `data`.
fn placeholder(out: &[u8]) -> String {
    let text = std::str::from_utf8(out).expect("UTF-8");
    let (_, from) = text.split_at(text.find(PLACEHOLDER).expect("a placeholder"));
    let (name, _) = from.split_once('"').expect("its closing quote");
    name.to_owned()
}

#[test]
fn a_large_data_is_spooled_as_its_bytes_in_any_framing() {
    let bytes = raw(3 * 1024 * 1024 + 2);
    let text = b64().encode(&bytes);
    let original = body(&text);
    for frame in [1, 3, 7, 4096, 65_537, original.len()] {
        let (spools, out, guard) = spooled(&original, frame);
        assert_eq!(guard.original(&out).as_ref(), original.as_bytes());
        let name = placeholder(&out);
        assert_eq!(
            String::from_utf8(out.to_vec()).expect("UTF-8"),
            body(&name),
            "frame {frame}"
        );
        let blob = spools.spooled(&name).expect("the spooled blob");
        assert_eq!(blob.size, u64::try_from(bytes.len()).expect("a length"));
        assert_eq!(blob.digest, <[u8; 32]>::from(Sha256::digest(&bytes)));
        assert_eq!(blob.chunks.concat(), bytes, "frame {frame}");
    }
}

#[test]
fn a_spooled_blob_gives_back_the_text_it_came_as() {
    for n in [1000, 1001, 1002, CHUNK + 1, 2 * CHUNK + 2] {
        let text = b64().encode(raw(n + 400));
        let (spools, out, _guard) = spooled(&body(&text), 977);
        assert_eq!(spools.text_of(&placeholder(&out)), Some(text));
    }
}

#[test]
fn a_string_the_spool_cannot_reproduce_is_given_back_byte_for_byte() {
    let good = b64().encode(raw(200_000));
    let cut = |at: usize| good.split_at(at);
    let cases = [
        // An escape.
        {
            let (a, b) = cut(80_000);
            format!("{a}\\n{b}")
        },
        // A character outside standard base64.
        {
            let (a, b) = cut(100_000);
            format!("{a}-{}", b.split_at(1).1)
        },
        // A length that is no whole group.
        format!("{good}A"),
        // Padding before the end.
        {
            let (a, b) = cut(70_000);
            format!("{a}AA=={b}")
        },
        // Padding inside the last window.
        format!("{}AA==AAAA", cut(65_532).0),
        // Non-canonical trailing bits.
        format!("{}AB==", cut(65_536).0),
        // URL-safe base64.
        good.replace('+', "-").replace('/', "_"),
    ];
    for (i, data) in cases.iter().enumerate() {
        let original = body(data);
        for frame in [5, 4096, original.len()] {
            let (spools, out, guard) = spooled(&original, frame);
            assert_eq!(out.as_ref(), original.as_bytes(), "case {i}, frame {frame}");
            drop(guard);
            assert!(spools.lock().is_empty(), "case {i}");
        }
    }
}

#[test]
fn a_body_that_ends_inside_its_data_is_given_back() {
    let text = b64().encode(raw(300_000));
    let original = body(&text);
    let at = original.find(&text).expect("the data") + 200_000;
    let (truncated, _) = original.split_at(at);
    let (_spools, out, _guard) = spooled(truncated, 4096);
    assert_eq!(out.as_ref(), truncated.as_bytes());
}

#[test]
fn only_a_long_string_of_a_data_member_is_spooled() {
    let long = b64().encode(raw(10_000));
    let original = format!(
        "{{\"value\":\"{long}\",\"items\":[\"{long}\"],\"da\\u0074a\":\"{long}\",\
         \"data\":{{\"data\":\"QUJD\"}},\"x\":{{\"y\":[1,{{\"data\":2}}],\"data\":\"{long}\"}}}}"
    );
    let (spools, out, guard) = spooled(&original, 333);
    let name = placeholder(&out);
    assert_eq!(
        String::from_utf8(out.to_vec()).expect("UTF-8"),
        original.replacen(
            &format!("\"data\":\"{long}\""),
            &format!("\"data\":\"{name}\""),
            1
        )
    );
    assert_eq!(spools.size_of(&name), Some(10_000));
    drop(guard);
    assert_eq!(spools.size_of(&name), None);
}

#[test]
fn a_short_data_stays_text() {
    let text = b64().encode(raw(THRESHOLD - 2));
    let original = body(&text);
    let (spools, out, _guard) = spooled(&original, 64);
    assert_eq!(out.as_ref(), original.as_bytes());
    assert!(spools.lock().is_empty());
}

#[test]
fn a_placeholder_the_body_sent_names_no_blob() {
    let spools = Spools::default();
    let forged = format!("{PLACEHOLDER}{}", uuid::Uuid::nil());
    assert_eq!(spools.size_of(&forged), None);
    assert!(spools.spooled(&forged).is_none());
}
