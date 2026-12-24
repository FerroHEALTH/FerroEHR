// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `name="value"` list the openEHR custom request headers carry.
//!
//! `openehr-version`, `openehr-audit-details` and the two item tag headers share
//! it (ITS-REST overview `Requests_and_responses.md` §"openehr-version and
//! openehr-audit-details", §"openehr-item-tag and openehr-version-item-tag").
//!
//! NOTE: the release gives the list by worked examples and no ABNF. A quoted
//! value is opaque, and a part this reader cannot read is refused, since a
//! part left out would commit something else than was sent: our own design.

use openehr_its::rest::runtime::ApiError;

/// The pairs of a parsed list, in their order.
pub(crate) type Pairs = Vec<(String, String)>;

/// Reads `input`, one line of the header `header`, as a comma-separated list of
/// `name="value"` or bare `name=value` pairs, each name once.
///
/// A double-quoted value is read opaquely, a bare one runs to the next comma,
/// and whitespace around separators and names is trimmed. An empty part between
/// two commas carries nothing and is passed over.
///
/// # Errors
/// [`ApiError::BadRequest`] for a part that is no pair, a quote that is not
/// closed, text after a closing quote, and a name given twice.
pub(crate) fn key_value_pairs(input: &str, header: &str) -> Result<Pairs, ApiError> {
    let mut out = Pairs::new();
    let mut rest = input;
    loop {
        rest = rest.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
        if rest.is_empty() {
            return Ok(out);
        }
        let named = rest
            .find(['=', ','])
            .and_then(|end| rest.split_at_checked(end));
        let Some((name, value)) =
            named.and_then(|(name, tail)| Some((name.trim(), tail.strip_prefix('=')?)))
        else {
            return Err(malformed(header, "a part that is no name=\"value\" pair"));
        };
        if name.is_empty() {
            return Err(malformed(header, "a value without a name"));
        }
        let (value, tail) = match value.strip_prefix('"') {
            Some(quoted) => quoted
                .split_once('"')
                .ok_or_else(|| malformed(header, "a quoted value that is not closed"))?,
            None => value
                .find(',')
                .and_then(|end| value.split_at_checked(end))
                .map_or((value.trim(), ""), |(value, tail)| (value.trim(), tail)),
        };
        let tail = tail.trim_start();
        if !tail.is_empty() && !tail.starts_with(',') {
            return Err(malformed(header, "text after a closing quote"));
        }
        if first(&out, name).is_some() {
            return Err(repeated(header, name));
        }
        out.push((name.to_owned(), value.to_owned()));
        rest = tail;
    }
}

/// The value of the pair `name` of `pairs`.
pub(crate) fn first<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(held, _)| held == name)
        .map(|(_, value)| value.as_str())
}

/// The refusal of the attribute `name` given twice in the header `header`: two
/// values of one attribute name neither.
pub(crate) fn repeated(header: &str, name: &str) -> ApiError {
    ApiError::BadRequest(format!("the header {header} gives {name:?} more than once"))
}

/// The refusal of the attribute `name`, which the header `header` does not have;
/// `takes` names the ones it has.
pub(crate) fn unknown(header: &str, name: &str, takes: &str) -> ApiError {
    ApiError::BadRequest(format!(
        "the header {header} has no attribute {name:?}; it takes {takes}"
    ))
}

/// The refusal of a value of `header` that holds `what`.
fn malformed(header: &str, what: &str) -> ApiError {
    ApiError::BadRequest(format!("the header {header} holds {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &str) -> Pairs {
        key_value_pairs(input, "x-list").expect("a well-formed list")
    }

    fn pairs(expected: &[(&str, &str)]) -> Pairs {
        expected
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn quoted_and_bare_values_are_read() {
        assert_eq!(
            read("code_string=\"532\""),
            pairs(&[("code_string", "532")])
        );
        assert_eq!(read("code_string=532"), pairs(&[("code_string", "532")]));
        assert_eq!(
            read(" a = 1 ,, b=\"2\" , "),
            pairs(&[("a", "1"), ("b", "2")])
        );
        assert_eq!(read(""), Pairs::new());
    }

    #[test]
    fn a_quoted_value_may_hold_commas_and_equals_signs() {
        assert_eq!(
            read("value=\"an updated, comma-bearing a=b\""),
            pairs(&[("value", "an updated, comma-bearing a=b")])
        );
    }

    /// What cannot be read is refused, never left out: the pair that stays
    /// behind would commit something else than was sent.
    #[test]
    fn a_part_that_is_no_pair_is_refused() {
        for input in [
            "a=\"1\",stray",
            "stray,a=\"1\"",
            "=\"1\"",
            "a=\"1",
            "a=\"say \\\"hi\\\"\"",
            "a=\"1\" b=\"2\"",
            "a=\"1\",a=\"2\"",
            "a=\"1\",a=\"1\"",
        ] {
            let refused = key_value_pairs(input, "x-list");
            assert!(
                matches!(&refused, Err(ApiError::BadRequest(text)) if text.contains("x-list")),
                "{input:?}: {refused:?}"
            );
        }
    }
}
