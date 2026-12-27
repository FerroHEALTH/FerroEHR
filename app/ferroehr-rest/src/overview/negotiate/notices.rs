// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The headers that tell a client what it is to know beside an answer: what a
//! commit or an upload accepted without anyone checking it, and what holds of
//! the whole record an answer opens. No openEHR spec governs them: our own
//! design.

use axum::response::Response;
use ferroehr::service::definition::types::UnverifiedBinding;
use ferroehr::service::response::ResourceMeta;
use ferroehr::storage::ehr_repo::RecordNotices;
use ferroehr::versioning::notice::ImportNotices;
use http::{HeaderValue, header};

/// The response header of what a client is to know beside the answer.
///
/// A commit counts in it what it accepted without anyone checking it,
/// `not-checked=2`, and an answer that opens a record says since when a fact of
/// the whole record holds, `archived=2026-12-20T08:30:00Z`. It names no path,
/// code, value or person, since a header ends up in proxy logs. No openEHR spec
/// governs it: our own design (#8189, #8421).
pub(crate) const H_NOTICES: &str = "ferroehr-notices";

/// The relation type of the link to a version's notices (RFC 8288 §2.1.2).
const NOTICES_RELATION: &str = "https://ferroehr.eu/rel/notices";

/// Set the [`H_NOTICES`] header of the commit `meta` describes, and a `Link`
/// to the notices of each version that has any. A commit with none sets
/// neither.
pub(crate) fn set_notices(resp: &mut Response, extensions_path: &str, meta: &ResourceMeta) {
    let count: usize = meta.not_checked.iter().map(|(_, count)| count).sum();
    if count == 0 {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&format!("not-checked={count}")) {
        resp.headers_mut().insert(H_NOTICES, value);
    }
    for (uid, _) in &meta.not_checked {
        let link = format!(
            "<{extensions_path}/ehr/{}/composition/{uid}/notices>; rel=\"{NOTICES_RELATION}\"",
            meta.ehr_id
        );
        if let Ok(link) = HeaderValue::from_str(&link) {
            resp.headers_mut().append(header::LINK, link);
        }
    }
}

/// The response header that lists the term bindings of an uploaded ADL 2
/// artefact nobody could verify, the warning VETDF asks for (AM AOM2
/// `master03-archetype_package.adoc` §Validity Rules). A definition holds no
/// patient's data. No openEHR spec governs the header: our own design (#8189).
pub(crate) const H_UNVERIFIED: &str = "ferroehr-unverified-bindings";

/// The longest [`H_UNVERIFIED`] value, half of the 8 KiB a common proxy takes
/// for all headers. [`H_NOTICES`] counts the bindings that do not fit too.
const UNVERIFIED_BYTES: usize = 4096;

/// Set the [`H_NOTICES`] and [`H_UNVERIFIED`] headers of an ADL 2 upload; without
/// an unverified binding neither.
pub(crate) fn set_unverified(resp: &mut Response, unverified: &[UnverifiedBinding]) {
    if unverified.is_empty() {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&format!("not-checked={}", unverified.len())) {
        resp.headers_mut().insert(H_NOTICES, value);
    }
    let mut list = String::new();
    for binding in unverified {
        let item = format!(
            "{};key={};terminology={};system={};reason={}",
            sf_string(&binding.target),
            sf_string(&binding.key),
            sf_string(&binding.terminology),
            sf_string(&binding.system),
            binding.reason.as_str()
        );
        if list.len() + item.len() + 2 > UNVERIFIED_BYTES {
            break;
        }
        if !list.is_empty() {
            list.push_str(", ");
        }
        list.push_str(&item);
    }
    if let Ok(value) = HeaderValue::from_str(&list) {
        resp.headers_mut().insert(H_UNVERIFIED, value);
    }
}

/// `text` as a structured field string (RFC 9651 §4.1.6), which holds printable
/// ASCII: any other character is written percent-encoded.
fn sf_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            ' '..='~' => out.push(c),
            _ => out.push_str(&urlencoding::encode(c.encode_utf8(&mut [0; 4]))),
        }
    }
    out.push('"');
    out
}

/// Set the [`H_NOTICES`] header of an import to what no template checked, each
/// kind with something to count; none sets no header. The versions list their
/// own notices. Our own design (#8335).
pub(crate) fn set_import_notices(resp: &mut Response, notices: ImportNotices) {
    let counted: Vec<String> = [
        ("template-missing", notices.template_missing),
        ("template-refused", notices.template_refused),
        ("not-checked", notices.not_checked),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(kind, count)| format!("{kind}={count}"))
    .collect();
    if counted.is_empty() {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&counted.join(", ")) {
        resp.headers_mut().insert(H_NOTICES, value);
    }
}

/// Set the [`H_NOTICES`] header of an answer that opens a record to what holds
/// of the whole of it, each since when: `archived`, and `undone-merge` while
/// nobody has decided whose the documents written during a merge that is undone
/// are. Neither sets no header. Our own design (#8421).
pub(crate) fn set_record_notices(resp: &mut Response, notices: RecordNotices) {
    let told: Vec<String> = [
        ("archived", notices.archived_at),
        ("undone-merge", notices.undone_merge_since),
    ]
    .into_iter()
    .filter_map(|(kind, since)| Some(format!("{kind}={}", since?)))
    .collect();
    if !told.is_empty()
        && let Ok(value) = HeaderValue::from_str(&told.join(", "))
    {
        resp.headers_mut().insert(H_NOTICES, value);
    }
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse as _;
    use http::StatusCode;

    use super::*;

    /// The bindings an upload could not verify are listed as RFC 9651 strings with
    /// their parameters, and the count holds the ones that do not fit.
    #[test]
    fn unverified_bindings_are_listed_and_all_counted() {
        let binding = |target: &str| UnverifiedBinding {
            key: "id1".to_owned(),
            terminology: "SNOMED-CT".to_owned(),
            target: target.to_owned(),
            system: "http://snomed.info/sct".to_owned(),
            reason: ferroehr::versioning::notice::Unchecked::Unreachable,
        };
        let answer = |unverified: &[UnverifiedBinding]| {
            let mut resp = StatusCode::CREATED.into_response();
            set_unverified(&mut resp, unverified);
            [H_NOTICES, H_UNVERIFIED].map(|name| {
                let value = resp.headers().get(name)?;
                Some(value.to_str().expect("printable ASCII").to_owned())
            })
        };
        assert_eq!(answer(&[]), [None, None]);
        assert_eq!(
            answer(&[binding("a \"b\" é")]),
            [
                Some("not-checked=1".to_owned()),
                Some(
                    r#""a \"b\" %C3%A9";key="id1";terminology="SNOMED-CT";system="http://snomed.info/sct";reason=unreachable"#
                        .to_owned()
                )
            ]
        );
        let many = vec![binding("http://snomed.info/id/50121007"); 100];
        let [count, list] = answer(&many);
        assert_eq!(count.as_deref(), Some("not-checked=100"));
        let list = list.expect("a list");
        assert!(list.len() <= UNVERIFIED_BYTES && list.ends_with("reason=unreachable"));
    }
}
