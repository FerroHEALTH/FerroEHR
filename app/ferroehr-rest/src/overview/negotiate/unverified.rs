// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The headers that tell an ADL 2 upload which term bindings nobody could
//! verify.

use axum::response::Response;
use http::HeaderValue;

use ferroehr::service::definition::types::UnverifiedBinding;

use super::resource::H_NOTICES;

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
