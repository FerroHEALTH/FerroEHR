// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The characters XML 1.0 can carry (W3C XML 1.0 §2.2): the writer's check of
//! a value against the `Char` production, fused with its escape.

use std::borrow::Cow;

use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesStart, BytesText};
use quick_xml::name::QName;

use super::XmlError;

/// The first character of `bytes` (UTF-8) outside the XML 1.0 `Char`
/// production (W3C XML 1.0 §2.2): a C0 control other than tab, line feed and
/// carriage return, or U+FFFE or U+FFFF; surrogates cannot occur in UTF-8.
fn first_non_char(bytes: &[u8]) -> Option<char> {
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r') {
            return Some(char::from(byte));
        }
        if byte == 0xEF && bytes.get(at + 1) == Some(&0xBF) {
            match bytes.get(at + 2) {
                Some(0xBE) => return Some('\u{FFFE}'),
                Some(0xBF) => return Some('\u{FFFF}'),
                _ => {}
            }
        }
        at += 1;
    }
    None
}

/// The bytes the escape pass stops at: every C0 control (to refuse it, or to
/// pass or escape tab, line feed and carriage return), the five escaped
/// characters, and 0xEF, the lead byte of U+FFFE and U+FFFF. Text and
/// attribute values stop at the same bytes and differ only in what they write
/// for tab and line feed, so one table load a byte is the whole scan of both.
#[expect(
    clippy::indexing_slicing,
    reason = "a const table of 256 entries, indexed by bytes below 0x20 and five byte literals"
)]
static STOPS: [bool; 256] = {
    let mut stops = [false; 256];
    let mut byte = 0;
    while byte < 0x20 {
        stops[byte] = true;
        byte += 1;
    }
    // `<`, `>`, `&`, `'`, `"` and 0xEF.
    stops[0x3C] = true;
    stops[0x3E] = true;
    stops[0x26] = true;
    stops[0x27] = true;
    stops[0x22] = true;
    stops[0xEF] = true;
    stops
};

/// `value` escaped byte for byte as quick-xml escapes it (`< > & ' "` and a
/// carriage return as a reference, and in an `ATTRIBUTE` tab and line feed
/// too, which attribute-value normalization would otherwise turn into spaces,
/// W3C XML 1.0 §3.3.3), in the same single pass that refuses a character
/// outside XML 1.0's `Char`.
fn checked_escape<const ATTRIBUTE: bool>(value: &str) -> Result<Cow<'_, str>, XmlError> {
    let bytes = value.as_bytes();
    let mut escaped: Option<String> = None;
    let (mut from, mut pos) = (0, 0);
    while let Some(offset) = bytes.get(pos..).and_then(|tail| {
        tail.iter()
            .position(|&b| STOPS.get(usize::from(b)) == Some(&true))
    }) {
        let at = pos + offset;
        pos = at + 1;
        let replacement = match bytes.get(at).copied().unwrap_or_default() {
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'&' => "&amp;",
            b'\'' => "&apos;",
            b'"' => "&quot;",
            b'\r' => "&#13;",
            b'\t' if ATTRIBUTE => "&#9;",
            b'\n' if ATTRIBUTE => "&#10;",
            b'\t' | b'\n' => continue,
            0xEF => match first_non_char(bytes.get(at..at + 3).unwrap_or_default()) {
                Some(character) => return Err(XmlError::Unrepresentable { character }),
                None => continue,
            },
            other => {
                return Err(XmlError::Unrepresentable {
                    character: char::from(other),
                });
            }
        };
        let out = escaped.get_or_insert_with(|| String::with_capacity(value.len() + 16));
        out.push_str(value.get(from..at).unwrap_or_default());
        out.push_str(replacement);
        from = pos;
    }
    Ok(match escaped {
        None => Cow::Borrowed(value),
        Some(mut out) => {
            out.push_str(value.get(from..).unwrap_or_default());
            Cow::Owned(out)
        }
    })
}

/// The character data of `text`, escaped and checked by [`checked_escape`].
pub(super) fn checked_text(text: &str) -> Result<BytesText<'_>, XmlError> {
    Ok(BytesText::from_escaped(checked_escape::<false>(text)?))
}

/// Pushes the attribute `key="value"` onto `start`, its value escaped as
/// quick-xml's `push_attribute` escapes it, and refused when it holds a
/// character outside XML 1.0's `Char` (W3C XML 1.0 §2.2). The generated
/// writers call it for every free-text attribute; a fixed `xsi:type` name
/// needs no check.
///
/// # Errors
/// [`XmlError::Unrepresentable`] naming the first such character.
pub(crate) fn push_checked_attribute(
    start: &mut BytesStart<'_>,
    key: &str,
    value: &str,
) -> Result<(), XmlError> {
    start.push_attribute(Attribute {
        key: QName(key),
        value: checked_escape::<true>(value)?,
    });
    Ok(())
}

/// Refuses `bytes` when they hold a character outside XML 1.0's `Char`.
pub(super) fn xml_chars(bytes: &[u8]) -> Result<(), XmlError> {
    first_non_char(bytes).map_or(Ok(()), |character| {
        Err(XmlError::Unrepresentable { character })
    })
}
