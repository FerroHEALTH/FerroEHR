// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `openehr-item-tag` and `openehr-version-item-tag` header grammar.
//!
//! The headers wrap the dedicated `ITEM_TAG` operations (ITS-REST overview
//! §"openehr-item-tag and openehr-version-item-tag"): a `;`-separated list of
//! entries, each a comma-separated `key`/`value`/`target_path` set. This module
//! reads, judges and writes that value; [`crate::api::item_tags`] stores what it
//! says.

use http::{HeaderMap, HeaderValue};

use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::ItemTag;

use super::pair_list::{first, key_value_pairs, unknown};

/// The canonical HTTP header names for the two `ITEM_TAG` wrapper headers.
pub(crate) const H_ITEM_TAG: &str = "openehr-item-tag";
pub(crate) const H_VERSION_ITEM_TAG: &str = "openehr-version-item-tag";

/// The attributes of an entry.
const ATTRIBUTES: [&str; 3] = ["key", "value", "target_path"];

/// A single `openehr-item-tag` / `openehr-version-item-tag` entry: a `key`, its
/// optional `value`, and an optional `target_path`. Multiple `ITEM_TAGs` may
/// target one resource, uniquely identified by their `key`+`target_path` pair
/// (overview §"openehr-item-tag and openehr-version-item-tag").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemTagHeaderEntry {
    /// The tag key.
    pub(crate) key: String,
    /// The tag value, absent for a bare marker tag.
    pub(crate) value: Option<String>,
    /// Optional RM path the tag is anchored to within the target.
    pub(crate) target_path: Option<String>,
}

/// Splits a wrapper-header value into its `;`-separated entries, quote-aware.
///
/// A `target_path` is a quoted token that may legitimately contain a `;` (an AQL
/// path predicate such as `[at0001, 'a;b']`), so this scanner breaks only on a
/// `;` outside a double-quoted run, exactly as [`key_value_pairs`] treats a
/// quoted value as opaque at the `,` level.
///
/// The release gives the header no ABNF — the grammar is one worked example
/// (`Requests_and_responses.md` §openehr-item-tag and openehr-version-item-tag)
/// showing quoted values and both separators but no escaping rules. Treating a
/// quoted run as opaque is our own reading, and the only one under which the
/// section's own `target_path="/composition/start_time/value"` token stays
/// meaningful when a path contains a separator.
fn split_item_tag_entries(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                if let Some(segment) = input.get(start..idx) {
                    out.push(segment);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some(tail) = input.get(start..) {
        out.push(tail);
    }
    out
}

/// Parses an `ITEM_TAG` wrapper header ([`H_ITEM_TAG`] or
/// [`H_VERSION_ITEM_TAG`]) into its entries, merging repeated occurrences.
///
/// Returns `None` when the header is absent and `Some(empty)` when it is present
/// but empty — the spec's "remove all `ITEM_TAGs`" signal.
///
/// # Errors
/// [`ApiError::BadRequest`] for a value [`key_value_pairs`] cannot read, an
/// attribute an `UPDATE_ITEM_TAG` does not have, and a non-blank entry that
/// carries no `key`: the
/// released schema makes `key` the one required member of an `UPDATE_ITEM_TAG`
/// (`schemas/common/UpdateItemTag.yaml`), so the wrapper cannot admit what the
/// operation refuses. A blank segment carries no entry at all and is not an
/// error.
pub(crate) fn parse_item_tag_header(
    headers: &HeaderMap,
    name: &str,
) -> Result<Option<Vec<ItemTagHeaderEntry>>, ApiError> {
    // An undecodable value is refused, never skipped: dropping it would remove
    // a tag the client believes it set.
    let raws: Vec<String> = headers
        .get_all(name)
        .iter()
        .map(|v| {
            v.to_str().map(str::to_owned).map_err(|e| {
                tracing::debug!(header = name, error = %e, "undecodable header value → 400");
                ApiError::BadRequest(format!(
                    "header {name} carries a value that is not decodable as text"
                ))
            })
        })
        .collect::<Result<_, _>>()?;
    if raws.is_empty() {
        return Ok(None);
    }
    let joined = raws.join(";");
    // An empty value "will effectively remove all ITEM_TAGs" for the target.
    if joined.trim().is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut out = Vec::new();
    for segment in split_item_tag_entries(&joined) {
        if segment.trim().is_empty() {
            continue;
        }
        let pairs = key_value_pairs(segment, name)?;
        // `UpdateItemTag.yaml` closes its object: `additionalProperties: false`.
        if let Some((other, _)) = pairs
            .iter()
            .find(|(attribute, _)| !ATTRIBUTES.contains(&attribute.as_str()))
        {
            return Err(unknown(name, other, "key, value and target_path"));
        }
        let held = |attribute: &str| first(&pairs, attribute).map(str::to_owned);
        let Some(key) = held("key") else {
            return Err(ApiError::BadRequest(format!(
                "the {name} header entry {segment:?} carries no `key`; every ITEM_TAG \
                 entry must name one"
            )));
        };
        out.push(ItemTagHeaderEntry {
            key,
            // `value=""` is the absent value, never a stored empty string (RM
            // `ITEM_TAG.Inv_value_valid`: a set value may not be empty).
            value: held("value").filter(|v| !v.is_empty()),
            target_path: held("target_path"),
        });
    }
    Ok(Some(out))
}

/// Judges parsed wrapper-header entries against the RM `ITEM_TAG` invariants,
/// before the request's content is committed.
///
/// # Errors
/// [`ApiError::Unprocessable`] naming the offending entry and the invariant it
/// breaks (`Inv_key_valid` / `Inv_value_valid`,
/// `docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.common.item_tag.adoc`).
pub(crate) fn validate_item_tag_entries(
    entries: &[ItemTagHeaderEntry],
    name: &str,
) -> Result<(), ApiError> {
    for entry in entries {
        if !ItemTag::key_valid(&entry.key) {
            return Err(ApiError::Unprocessable(format!(
                "the {name} header entry key {:?} breaks ITEM_TAG.Inv_key_valid \
                 (a key may not be empty or carry leading or trailing whitespace)",
                entry.key
            )));
        }
        if !ItemTag::value_valid(entry.value.as_deref()) {
            return Err(ApiError::Unprocessable(format!(
                "the {name} header entry {:?} breaks ITEM_TAG.Inv_value_valid \
                 (a value, if set, may not be empty)",
                entry.key
            )));
        }
    }
    Ok(())
}

/// Renders `ITEM_TAG` entries as a wrapper-header value (`;`-separated
/// `key="…"[,value="…"][,target_path="…"]` pairs), for echoing stored tags on a
/// response (overview §"Usage in Responses", a MAY).
///
/// Returns `None` when the list cannot be rendered as a header value — a key or
/// value carrying a byte HTTP forbids in a field value (RFC 9110 §5.5), which
/// nothing in the RM bars from an `ITEM_TAG.key`. The caller must then omit the
/// header entirely and never fall back to an empty one: an empty value is the
/// release's instruction that "providing an empty value for this header will
/// effectively remove all `ITEM_TAGs` associated with the given target"
/// (§Usage in Requests), so an echo of it would hand the client a destructive
/// form as state. A valueless tag renders without a `value` token for the same
/// reason: a `value=""` echo describes a tag violating `Inv_value_valid`.
pub(crate) fn emit_item_tag_header(entries: &[ItemTagHeaderEntry]) -> Option<HeaderValue> {
    if entries.is_empty() {
        return None;
    }
    let rendered = entries
        .iter()
        .map(|e| {
            let mut parts = vec![format!("key=\"{}\"", e.key)];
            if let Some(value) = &e.value {
                parts.push(format!("value=\"{value}\""));
            }
            if let Some(tp) = &e.target_path {
                parts.push(format!("target_path=\"{tp}\""));
            }
            parts.join(",")
        })
        .collect::<Vec<_>>()
        .join("; ");
    // NOTE: RFC 9110 §5.5 admits obs-text in a field value; only the byte
    // constructor of `HeaderValue` accepts it.
    HeaderValue::from_bytes(rendered.as_bytes()).ok()
}

/// Projects one RM [`ItemTag`] onto the [`ItemTagHeaderEntry`]
/// [`emit_item_tag_header`] renders: the three members the header grammar
/// carries, read off the typed instance.
pub(crate) fn item_tag_to_header_entry(tag: &ItemTag) -> ItemTagHeaderEntry {
    ItemTagHeaderEntry {
        key: tag.key().to_owned(),
        value: tag.value().map(str::to_owned),
        target_path: tag.target_path().map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(h: &HeaderMap, name: &str) -> Option<Vec<ItemTagHeaderEntry>> {
        parse_item_tag_header(h, name).expect("a well-formed item-tag header")
    }

    fn entry(key: &str, value: Option<&str>, target_path: Option<&str>) -> ItemTagHeaderEntry {
        ItemTagHeaderEntry {
            key: key.to_owned(),
            value: value.map(str::to_owned),
            target_path: target_path.map(str::to_owned),
        }
    }

    #[test]
    fn item_tag_header_absent_is_none() {
        assert_eq!(parsed(&HeaderMap::new(), H_ITEM_TAG), None);
    }

    #[test]
    fn item_tag_header_empty_value_clears() {
        let mut h = HeaderMap::new();
        h.insert(H_ITEM_TAG, HeaderValue::from_static(""));
        // Present-but-empty ⇒ "remove all ITEM_TAGs".
        assert_eq!(parsed(&h, H_ITEM_TAG), Some(Vec::new()));
    }

    #[test]
    fn item_tag_single_pair() {
        let mut h = HeaderMap::new();
        h.insert(
            H_ITEM_TAG,
            HeaderValue::from_static("key=\"category\",value=\"final\""),
        );
        assert_eq!(
            parsed(&h, H_ITEM_TAG),
            Some(vec![entry("category", Some("final"), None)])
        );
    }

    #[test]
    fn version_item_tag_semicolon_list_with_target_path() {
        // The spec example (line 108).
        let mut h = HeaderMap::new();
        h.insert(
            H_VERSION_ITEM_TAG,
            HeaderValue::from_static(
                "key=\"reviewed\",value=\"true\"; key=\"flag\",value=\"follow-up\",target_path=\"/composition/start_time/value\"",
            ),
        );
        let entries = parsed(&h, H_VERSION_ITEM_TAG).expect("entries");
        assert_eq!(
            entries,
            vec![
                entry("reviewed", Some("true"), None),
                entry(
                    "flag",
                    Some("follow-up"),
                    Some("/composition/start_time/value")
                ),
            ]
        );
    }

    #[test]
    fn item_tag_repeated_headers_merge() {
        let mut h = HeaderMap::new();
        h.append(
            H_ITEM_TAG,
            HeaderValue::from_static("key=\"a\",value=\"1\""),
        );
        h.append(
            H_ITEM_TAG,
            HeaderValue::from_static("key=\"b\",value=\"2\""),
        );
        let entries = parsed(&h, H_ITEM_TAG).expect("entries");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].key, "a");
        assert_eq!(entries[1].key, "b");
    }

    #[test]
    fn item_tag_emit_round_trips() {
        let entries = vec![
            entry("reviewed", Some("true"), None),
            entry(
                "flag",
                Some("follow-up"),
                Some("/composition/start_time/value"),
            ),
        ];
        let hv = emit_item_tag_header(&entries).expect("an encodable list");
        let mut h = HeaderMap::new();
        h.insert(H_VERSION_ITEM_TAG, hv);
        assert_eq!(parsed(&h, H_VERSION_ITEM_TAG), Some(entries));
    }

    #[test]
    fn a_valueless_tag_echoes_without_a_value_token() {
        // RM `ITEM_TAG.value` is 0..1 and `Inv_value_valid` forbids a
        // set-but-empty one, so `value=""` would describe a tag this server
        // never stored — and a client mirroring it back would post an invalid
        // tag. The token is omitted instead.
        let hv = emit_item_tag_header(&[entry("marker", None, None)]).expect("an encodable list");
        assert_eq!(hv.to_str().expect("ascii"), r#"key="marker""#);
        // …and it round-trips to the same valueless entry.
        let mut h = HeaderMap::new();
        h.insert(H_ITEM_TAG, hv);
        assert_eq!(
            parsed(&h, H_ITEM_TAG),
            Some(vec![entry("marker", None, None)])
        );
    }

    #[test]
    fn an_unencodable_list_yields_no_header_rather_than_an_empty_one() {
        // An EMPTY `openehr-item-tag` is the release's "remove all ITEM_TAGs"
        // instruction (overview §Usage in Requests), so it must never be the
        // fallback for a list that cannot be rendered: the caller omits the
        // header entirely. A control character in the key is the reachable
        // case: nothing in the RM forbids one (`Inv_key_valid` bars only an
        // empty or whitespace-padded key), while RFC 9110 §5.5 bars it from a
        // field value.
        assert_eq!(emit_item_tag_header(&[entry("a\nb", None, None)]), None);
        // Non-ASCII text is NOT the unencodable case — obs-text is legal in a
        // field value — so such a list still echoes.
        assert!(emit_item_tag_header(&[entry("café", Some("naïve"), None)]).is_some());
    }

    #[test]
    fn a_request_value_of_empty_string_is_the_absent_value() {
        let mut h = HeaderMap::new();
        h.insert(H_ITEM_TAG, HeaderValue::from_static("key=\"k\",value=\"\""));
        assert_eq!(parsed(&h, H_ITEM_TAG), Some(vec![entry("k", None, None)]));
    }

    #[test]
    fn a_quoted_semicolon_does_not_split_the_entry() {
        // A `target_path` is an AQL or RM path, and an AQL predicate may carry
        // a `;` inside a quoted string.
        let mut h = HeaderMap::new();
        h.insert(
            H_ITEM_TAG,
            HeaderValue::from_static(
                "key=\"flag\",target_path=\"/items[at0001, 'a;b']/value\"; key=\"other\"",
            ),
        );
        assert_eq!(
            parsed(&h, H_ITEM_TAG),
            Some(vec![
                entry("flag", None, Some("/items[at0001, 'a;b']/value")),
                entry("other", None, None),
            ])
        );
    }

    #[test]
    fn a_keyless_entry_is_refused_not_skipped() {
        // `key` is the one REQUIRED member of an UPDATE_ITEM_TAG
        // (`schemas/common/UpdateItemTag.yaml`), and the header is a wrapper
        // around that operation — so the wrapper cannot admit what the
        // operation refuses. Skipping the entry would silently drop a tag the
        // client believes it set.
        let mut h = HeaderMap::new();
        h.insert(
            H_ITEM_TAG,
            HeaderValue::from_static("key=\"a\"; value=\"orphan\""),
        );
        let refused = parse_item_tag_header(&h, H_ITEM_TAG);
        assert!(
            matches!(refused, Err(ApiError::BadRequest(_))),
            "a keyless entry must be a 400, got {refused:?}"
        );
    }

    /// `UpdateItemTag.yaml` closes its object, so a misspelt attribute is refused
    /// and the tag is not stored without it.
    #[test]
    fn an_unknown_or_repeated_attribute_is_refused() {
        for value in [
            "key=\"a\",vale=\"1\"",
            "key=\"a\",value=\"1\",value=\"2\"",
            "key=\"a\",value=\"1",
            "key=\"a\"; marker",
        ] {
            let mut h = HeaderMap::new();
            h.insert(H_ITEM_TAG, HeaderValue::from_static(value));
            let refused = parse_item_tag_header(&h, H_ITEM_TAG);
            assert!(
                matches!(refused, Err(ApiError::BadRequest(_))),
                "{value}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_blank_segment_carries_no_entry_and_is_not_an_error() {
        // A trailing `;`, or an empty repeat of the header, carries no entry at
        // all — the release's own empty-value form is meaningful, so a blank
        // segment is not a defect.
        let mut h = HeaderMap::new();
        h.append(H_ITEM_TAG, HeaderValue::from_static("key=\"a\";"));
        h.append(H_ITEM_TAG, HeaderValue::from_static(""));
        assert_eq!(parsed(&h, H_ITEM_TAG), Some(vec![entry("a", None, None)]));
    }

    #[test]
    fn the_entry_validator_enforces_the_rm_invariants() {
        // Both refusals, and the accepting twin.
        assert!(validate_item_tag_entries(&[entry("ok", Some("v"), None)], H_ITEM_TAG).is_ok());
        assert!(validate_item_tag_entries(&[entry("ok", None, None)], H_ITEM_TAG).is_ok());
        for bad in [entry(" padded ", None, None), entry("", None, None)] {
            let refused = validate_item_tag_entries(std::slice::from_ref(&bad), H_ITEM_TAG);
            assert!(
                matches!(refused, Err(ApiError::Unprocessable(_))),
                "{bad:?} breaks Inv_key_valid and must be refused, got {refused:?}"
            );
        }
        let refused = validate_item_tag_entries(&[entry("k", Some(""), None)], H_ITEM_TAG);
        assert!(
            matches!(refused, Err(ApiError::Unprocessable(_))),
            "a set-but-empty value breaks Inv_value_valid, got {refused:?}"
        );
    }
}
