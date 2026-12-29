// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusal of the character `U+0000` in a request, at the door.
//!
//! PostgreSQL stores it in no text and in no `jsonb` (PostgreSQL 18, "Character
//! Types", "JSON Types"), and XML 1.0 §2.2 has no way to write it, so a text with
//! one could be committed by no client and read back by none in XML. RFC 8259 §7
//! lets JSON escape it. The openEHR specifications say nothing of it: refusing it
//! wherever a request holds one is our own design, with the `400` ITS-REST overview
//! `Requests_and_responses.md` §HTTP status codes gives to what "is invalid".

use axum::response::Response;
use http::{HeaderMap, StatusCode, Uri, header};

use crate::overview::error::status_error_response;

/// The one way JSON writes the character inside a string (RFC 8259 §7).
const JSON_ESCAPE: &str = "\\u0000";

/// Refuses an address that holds the character, in its path or in its query.
///
/// # Errors
/// The `400` that says so.
pub(crate) fn refuse_in_uri(uri: &Uri) -> Result<(), Box<Response>> {
    // NOTE: RFC 3986 §2.1, `%00` is its only spelling, and a literal `%` is `%25`.
    if uri
        .path_and_query()
        .is_some_and(|sent| sent.as_str().contains("%00"))
    {
        return Err(refusal("the request address"));
    }
    Ok(())
}

/// Refuses a body of text, as its `Content-Type` in `headers` names it, that
/// holds the character: itself, or as the escape of JSON or of a form.
///
/// # Errors
/// The `400` that says so.
pub(crate) fn refuse_in_body(headers: &HeaderMap, body: &[u8]) -> Result<(), Box<Response>> {
    let media = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let json = media.ends_with("json");
    let form = media == "application/x-www-form-urlencoded";
    let text = json || form || media.ends_with("xml") || media.starts_with("text/");
    if (text && body.contains(&0))
        || (json && escaped_in(body))
        || (form && body.windows(3).any(|three| three == b"%00"))
    {
        return Err(refusal("the request body"));
    }
    Ok(())
}

/// Whether the JSON text `body` escapes the character. A body that is no UTF-8 is
/// left to its reader, which refuses it.
pub(crate) fn escaped_in(body: &[u8]) -> bool {
    std::str::from_utf8(body).is_ok_and(|text| {
        // NOTE: RFC 8259 §7, after an odd number of `\` the one found is itself escaped.
        text.match_indices(JSON_ESCAPE).any(|(at, _)| {
            text.as_bytes()
                .iter()
                .take(at)
                .rev()
                .take_while(|byte| **byte == b'\\')
                .count()
                .is_multiple_of(2)
        })
    })
}

/// The `400` of `place`, which holds the character. It repeats nothing of what was
/// sent.
fn refusal(place: &str) -> Box<Response> {
    Box::new(status_error_response(
        StatusCode::BAD_REQUEST,
        &format!("{place} holds the character U+0000, which no text can hold"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(media: &'static str, body: &[u8]) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, http::HeaderValue::from_static(media));
        refuse_in_body(&headers, body).is_err()
    }

    #[test]
    fn the_escape_is_found_and_an_escaped_backslash_before_it_is_not_one() {
        for body in [
            r#"{"a":"\u0000"}"#,
            r#"{"a":"x\\\u0000"}"#,
            r#"["\\u0000\u0000"]"#,
        ] {
            assert!(refused("application/json", body.as_bytes()), "{body}");
        }
        for body in [
            r#"{"a":"\\u0000"}"#,
            r#"{"a":"\u0001"}"#,
            r#"{"a":"u0000"}"#,
        ] {
            assert!(!refused("application/json", body.as_bytes()), "{body}");
        }
    }

    #[test]
    fn the_character_itself_is_refused_in_text_and_not_in_other_media() {
        for media in [
            "application/json; charset=utf-8",
            "application/openehr.wt.flat+json",
            "application/xml",
            "text/plain",
        ] {
            assert!(refused(media, b"a\0b"), "{media}");
        }
        assert!(refused("application/x-www-form-urlencoded", b"q=a%00b"));
        assert!(!refused("application/octet-stream", b"a\0b"));
        // An escape of JSON is six plain characters in any other text.
        assert!(!refused("text/plain", br"\u0000"));
    }

    #[test]
    fn an_address_is_refused_by_its_one_spelling() {
        for (address, admitted) in [
            ("/ehr?subject_id=a%00b", false),
            ("/ehr/a%00b", false),
            ("/ehr?subject_id=a%2500b", true),
            ("/ehr?subject_id=ab", true),
        ] {
            let uri = Uri::from_static(address);
            assert_eq!(refuse_in_uri(&uri).is_ok(), admitted, "{address}");
        }
    }
}
