// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Request helpers the generated `*Params` decoding does not cover: the AQL
//! binds of a query execution and the query reads of the extension routes.
//!
//! An ITS-REST operation's parameters decode through its generated
//! `*Params::from_request` (`openehr_its::rest::generated`). A query string read
//! here decodes the same way, through
//! [`openehr_its::rest::decode::query_component_octets`]: percent-decoding
//! alone (RFC 3986 §2.1, §3.4), so a `+` and `%2B` are both a literal plus.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 9): the wire boundary — an AQL bind is \
              a JSON criteria value, which the query request carries as one"
)]

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use serde_json::Value;

use openehr_its::rest::decode::query_component_octets;
use openehr_its::rest::runtime::ApiError;

/// The query-string keys of the query-execution operations that are request
/// controls rather than AQL binds.
pub(crate) const QUERY_RESERVED_KEYS: &[&str] =
    &["ehr_id", "offset", "fetch", "q", "query_parameters"];

/// The pairs of `query`, each name and value percent-decoded (RFC 3986 §2.1,
/// §3.4): every percent-encoded octet decodes and a `+` stays a plus.
///
/// # Errors
/// [`ApiError::BadRequest`] for octets that are no UTF-8 ([`component_text`]).
pub(crate) fn query_pairs(query: &str) -> Result<Vec<(String, String)>, ApiError> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            Ok((component_text(name)?, component_text(value)?))
        })
        .collect()
}

/// The text one name or value of a query string decodes to.
///
/// # Errors
/// [`ApiError::BadRequest`] for octets that are no UTF-8 (RFC 3986 §2.5): with
/// one replaced, the request would ask for something else than was sent. The
/// value may name a patient, so the refusal does not repeat it.
fn component_text(raw: &str) -> Result<String, ApiError> {
    String::from_utf8(query_component_octets(raw)).map_err(|e| {
        ApiError::BadRequest(format!(
            "a query parameter is not percent-encoded UTF-8: {}",
            e.utf8_error()
        ))
    })
}

/// Looks up a single percent-decoded query-string parameter by key.
///
/// NOTE: ITS-REST declares each scalar parameter `style: form`, one `name=value`
/// pair, so a second pair has no meaning and neither value is chosen.
///
/// # Errors
/// [`ApiError::BadRequest`] naming the parameter when it is given more than
/// once, and for a value that is no UTF-8.
pub(crate) fn query_param(query: Option<&str>, key: &str) -> Result<Option<String>, ApiError> {
    let mut found = None;
    for pair in query.unwrap_or_default().split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let named =
            name == key || (name.contains('%') && query_component_octets(name) == key.as_bytes());
        if named && found.replace(value).is_some() {
            return Err(repeated(key));
        }
    }
    found.map(component_text).transpose()
}

/// The refusal of the query parameter `name` given more than once.
fn repeated(name: &str) -> ApiError {
    ApiError::BadRequest(format!(
        "the query parameter `{name}` is given more than once"
    ))
}

/// The members of the query string's named binds, outside `reserved`, each
/// read as the generated `query_parameters` decoding reads a member: JSON text
/// other than a JSON string is that value, anything else the text itself.
///
/// # Errors
/// [`ApiError::BadRequest`] naming the first member given more than once, and
/// for a name or value that is no UTF-8.
pub(crate) fn url_members(
    query: Option<&str>,
    reserved: &[&str],
) -> Result<BTreeMap<String, Value>, ApiError> {
    let mut members = BTreeMap::new();
    for (key, raw) in query_pairs(query.unwrap_or_default())? {
        if reserved.contains(&key.as_str()) {
            continue;
        }
        let value = if raw.starts_with('"') {
            Value::String(raw)
        } else {
            serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw))
        };
        insert_once(&mut members, key, value)?;
    }
    Ok(members)
}

/// Inserts `value` as `name`, which `entries` does not hold yet.
///
/// # Errors
/// [`ApiError::BadRequest`] naming the parameter when it does.
fn insert_once(
    entries: &mut BTreeMap<String, Value>,
    name: String,
    value: Value,
) -> Result<(), ApiError> {
    match entries.entry(name) {
        Entry::Vacant(slot) => {
            slot.insert(value);
            Ok(())
        }
        Entry::Occupied(held) => Err(repeated(held.key())),
    }
}

/// The AQL binds of a query execution's `query_parameters` members (ITS-REST
/// `docs/query/Request.md` §Query parameters).
///
/// A `$` prefix is stripped: members "SHOULD NOT be prefixed with `$` sign" and
/// the server adds it. A member named `query_parameters` holding a JSON object
/// contributes its entries. An array or object value binds as its JSON text,
/// because an AQL parameter substitutes a criteria value (QUERY master03
/// §Parameters).
///
/// # Errors
/// Returns [`ApiError::BadRequest`] when a `query_parameters` member is not a
/// JSON object, and naming a parameter given more than once: as `x` and `$x`,
/// or both beside and inside `query_parameters`.
pub(crate) fn aql_binds(
    members: Option<BTreeMap<String, Value>>,
) -> Result<BTreeMap<String, Value>, ApiError> {
    let mut members = members.unwrap_or_default();
    let mut binds = BTreeMap::new();
    // NOTE: no openEHR spec governs a literal `query_parameters=<JSON object>`
    // pair; our own extension accepts it beside the exploded form.
    if let Some(object) = members.remove("query_parameters") {
        let Value::Object(entries) = object else {
            return Err(ApiError::BadRequest(
                "the query parameter `query_parameters` is not a JSON object".to_owned(),
            ));
        };
        for (key, value) in entries {
            insert_bind(&mut binds, &key, value)?;
        }
    }
    for (key, value) in members {
        insert_bind(&mut binds, &key, value)?;
    }
    Ok(binds)
}

/// Binds `value` as `key`, the `$` stripped and a structured value as its text.
///
/// # Errors
/// [`ApiError::BadRequest`] when the parameter is bound already or has no name.
fn insert_bind(
    binds: &mut BTreeMap<String, Value>,
    key: &str,
    value: Value,
) -> Result<(), ApiError> {
    let value = match value {
        Value::Array(_) | Value::Object(_) => Value::String(value.to_string()),
        scalar => scalar,
    };
    insert_once(binds, bind_name(key)?, value)
}

/// The members of a request body's `query_parameters`, each under its name
/// without the `$` a client may write (ITS-REST `docs/query/Request.md` §Query
/// parameters), its JSON value as it is.
///
/// # Errors
/// [`ApiError::BadRequest`] when a parameter is given twice, as `x` and `$x`,
/// or has no name.
pub(crate) fn body_binds(
    members: BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, ApiError> {
    let mut binds = BTreeMap::new();
    for (key, value) in members {
        insert_once(&mut binds, bind_name(&key)?, value)?;
    }
    Ok(binds)
}

/// The name of the parameter written as `key`, without its `$`.
///
/// # Errors
/// [`ApiError::BadRequest`] when nothing is left.
fn bind_name(key: &str) -> Result<String, ApiError> {
    let name = key.strip_prefix('$').unwrap_or(key);
    if name.is_empty() {
        return Err(ApiError::BadRequest(
            "a query parameter has a value and no name".to_owned(),
        ));
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // ── AQL binds (Request.md §Query parameters) ─────────────────────────────

    /// The documented GET form: named members become AQL binds (worked example
    /// `?temperature_from=36&temperature_unit=Cel`), JSON-typed, `$` stripped,
    /// a `query_parameters` object merged.
    #[test]
    fn aql_binds_follow_the_docs_text() {
        let members = url_members(
            Some(
                "temperature_from=36&temperature_unit=Cel&$flagged=true\
                 &uid=90910cf0-66a0-4382-b1f8-c0f27e81b42d::openEHRSys.example.com::1\
                 &offset=10&fetch=5&ehr_id=abc&q=SELECT\
                 &name=a+b&plus=a%2Bb&space=a%20b",
            ),
            &["ehr_id", "offset", "fetch", "q"],
        )
        .expect("members");
        let mut members = members;
        members.insert("query_parameters".to_owned(), json!({"from_object": "x"}));
        let got = aql_binds(Some(members)).expect("binds");
        assert_eq!(got["temperature_from"], json!(36));
        assert_eq!(got["temperature_unit"], json!("Cel"));
        assert_eq!(got["flagged"], json!(true), "$ prefix stripped, JSON-typed");
        assert_eq!(
            got["uid"],
            json!("90910cf0-66a0-4382-b1f8-c0f27e81b42d::openEHRSys.example.com::1"),
            "a version uid stays text"
        );
        assert_eq!(got["from_object"], json!("x"), "object-form binds survive");
        // RFC 3986 §2.1, §3.4: `+` and `%2B` are both a plus, `%20` a space.
        assert_eq!(got["name"], json!("a+b"), "a plus is a plus");
        assert_eq!(got["plus"], json!("a+b"), "an encoded plus is a plus");
        assert_eq!(got["space"], json!("a b"), "an encoded space is a space");
        for reserved in QUERY_RESERVED_KEYS {
            assert!(
                !got.contains_key(*reserved),
                "reserved control {reserved:?} must not bind"
            );
        }
    }

    /// Structured JSON stays text (an array or object is not an AQL criteria
    /// value), a non-object `query_parameters` is refused, and no members bind
    /// nothing.
    #[test]
    fn aql_binds_edges() {
        let members = url_members(Some("list=%5B1%2C2%5D"), &[]).expect("members");
        let got = aql_binds(Some(members)).expect("binds");
        assert_eq!(got["list"], json!("[1,2]"), "structured literals stay text");
        let refused = aql_binds(Some(
            [("query_parameters".to_owned(), json!(7))]
                .into_iter()
                .collect(),
        ));
        assert!(
            matches!(refused, Err(ApiError::BadRequest(_))),
            "{refused:?}"
        );
        assert!(aql_binds(None).expect("binds").is_empty());
    }

    /// Asserts that `outcome` is the `400` that names `name` as repeated.
    fn assert_repeated<T: std::fmt::Debug>(outcome: Result<T, ApiError>, name: &str) {
        match outcome {
            Err(ApiError::BadRequest(message)) => assert_eq!(
                message,
                format!("the query parameter `{name}` is given more than once")
            ),
            other => panic!("`{name}` must be refused as repeated, got {other:?}"),
        }
    }

    /// A scalar parameter is one `name=value` pair (`style: form`): absent, read
    /// once whatever its spelling, and refused when given twice, even when both
    /// values agree.
    #[test]
    fn a_scalar_parameter_is_read_once() {
        assert_eq!(query_param(None, "at").expect("absent"), None);
        assert_eq!(query_param(Some("other=1&&"), "at").expect("absent"), None);
        assert_eq!(
            query_param(Some("other=1&%61t=a%20b&other=2"), "at").expect("once"),
            Some("a b".to_owned())
        );
        assert_eq!(
            query_param(Some("at"), "at").expect("no value"),
            Some(String::new())
        );
        for query in ["at=1&at=2", "at=1&at=1", "at=1&%61t=2", "at&at"] {
            assert_repeated(query_param(Some(query), "at"), "at");
        }
    }

    /// A bind given twice in the URL is refused, and a repeated reserved name is
    /// left to the reader of that name.
    #[test]
    fn a_repeated_url_member_is_refused() {
        assert_repeated(url_members(Some("uid=a&uid=b"), &[]), "uid");
        assert!(url_members(Some("q=a&q=b&uid=a"), &["q"]).is_ok());
    }

    /// `x` and `$x` name one AQL parameter (`Request.md` §Query parameters: the
    /// server adds the `$`), and so do a named member and the same name inside a
    /// `query_parameters` object.
    #[test]
    fn a_parameter_bound_twice_is_refused() {
        let bound = |query: &str| aql_binds(Some(url_members(Some(query), &[])?));
        assert_repeated(bound("uid=a&$uid=b"), "uid");
        assert_repeated(bound("query_parameters=%7B%22uid%22%3A1%7D&uid=2"), "uid");
        assert_eq!(bound("$uid=a").expect("one bind")["uid"], json!("a"));
    }

    /// Octets that are no UTF-8 are refused, never replaced, and a value without
    /// a name binds nothing, so it is refused too.
    #[test]
    fn what_cannot_be_read_is_refused() {
        let bound = |query: &str| aql_binds(Some(url_members(Some(query), &[])?));
        for query in ["name=J%F6rg", "%FF=1", "=1", "$=1"] {
            let refused = bound(query);
            assert!(
                matches!(refused, Err(ApiError::BadRequest(_))),
                "{query}: {refused:?}"
            );
        }
        assert!(matches!(
            query_param(Some("at=%FF"), "at"),
            Err(ApiError::BadRequest(_))
        ));
        assert_eq!(bound("name=J%C3%B6rg").expect("UTF-8")["name"], "J\u{f6}rg");
    }

    /// RFC 3986 §2.1, §3.4: `%20` is a space, and a `+` stays a literal plus
    /// whether it arrives as `+` or `%2B`, in a name and in a value.
    #[test]
    fn percent_and_plus_decoding() {
        let pairs = query_pairs(
            "q=SELECT%20e%2Fehr_id%2Fvalue%20FROM%20EHR%20e&p=SELECT%20c\
             &tz=2024-01-01T00:00:00%2B01:00&since=2026-10-28T10:00:00+01:00&a+b=x&raw=1+2",
        )
        .expect("UTF-8");
        assert_eq!(
            pairs,
            vec![
                (
                    "q".to_owned(),
                    "SELECT e/ehr_id/value FROM EHR e".to_owned()
                ),
                ("p".to_owned(), "SELECT c".to_owned()),
                ("tz".to_owned(), "2024-01-01T00:00:00+01:00".to_owned()),
                ("since".to_owned(), "2026-10-28T10:00:00+01:00".to_owned()),
                ("a+b".to_owned(), "x".to_owned()),
                ("raw".to_owned(), "1+2".to_owned()),
            ]
        );
    }
}
