// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The canonical envelope of a CONTRIBUTION whose data was built from a Simplified Format.
//!
//! The data of its versions moves into the encoded envelope: a copy of it would take as much
//! again. No openEHR spec governs how the server holds a request: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 9): the wire boundary, the envelope \
              that the commit decodes"
)]

use openehr_its::rest::generated::ehr::NewContribution;
use serde_json::Value;

/// Why an envelope does not encode with the data of its versions.
#[derive(Debug, thiserror::Error)]
pub(crate) enum EnvelopeError {
    /// The envelope does not serialize.
    #[error("the canonical CONTRIBUTION envelope does not encode")]
    Encode(#[from] serde_json::Error),
    /// The encoded envelope has no object for each version that was read.
    #[error("the encoded CONTRIBUTION envelope does not hold an object for each version")]
    Versions,
}

/// `envelope` as canonical JSON, the data of each version moved into it.
///
/// # Errors
/// [`EnvelopeError`] when the envelope does not encode, or when a version would lose its data.
pub(crate) fn encoded(mut envelope: NewContribution<Value>) -> Result<Value, EnvelopeError> {
    let versions = envelope.versions.iter_mut();
    let built: Vec<_> = versions.map(|version| version.data.take()).collect();
    let mut encoded = serde_json::to_value(&envelope)?;
    put_back(&mut encoded, built)?;
    Ok(encoded)
}

/// Puts the data of each version, in their order, into the versions of `encoded`.
///
/// # Errors
/// [`EnvelopeError::Versions`] unless `encoded` holds one object for each entry of `built`.
fn put_back(encoded: &mut Value, built: Vec<Option<Value>>) -> Result<(), EnvelopeError> {
    let versions = encoded.get_mut("versions").and_then(Value::as_array_mut);
    let versions = versions
        .filter(|versions| versions.len() == built.len())
        .ok_or(EnvelopeError::Versions)?;
    for (version, data) in versions.iter_mut().zip(built) {
        let version = version.as_object_mut().ok_or(EnvelopeError::Versions)?;
        if let Some(data) = data {
            version.insert("data".to_owned(), data);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn coded(value: &str, code: &str) -> Value {
        json!({
            "_type": "DV_CODED_TEXT",
            "value": value,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
                "code_string": code
            }
        })
    }

    /// An envelope with one version for each of `data`; one without data is a deletion.
    fn envelope(data: &[Option<Value>]) -> NewContribution<Value> {
        let audit = |change: Value| {
            json!({
                "change_type": change,
                "committer": {"_type": "PARTY_IDENTIFIED", "name": "synthetic"}
            })
        };
        let versions = data.iter().map(|data| match data {
            Some(data) => json!({
                "lifecycle_state": coded("complete", "532"),
                "commit_audit": audit(coded("creation", "249")),
                "data": data
            }),
            None => json!({
                "lifecycle_state": coded("deleted", "523"),
                "commit_audit": audit(coded("deleted", "523"))
            }),
        });
        let versions: Vec<_> = versions.collect();
        serde_json::from_value(json!({
            "versions": versions,
            "audit": audit(coded("creation", "249"))
        }))
        .unwrap()
    }

    /// The data stands where the envelope itself writes it, and a version without data, as a
    /// deletion is (RM common master06 §Logical Deletion), stays without.
    #[test]
    fn each_version_keeps_its_own_data() {
        let first = || Some(json!({"_type": "COMPOSITION", "name": {"value": "first"}}));
        let second = || Some(json!({"_type": "COMPOSITION", "name": {"value": "second"}}));
        for data in [
            vec![],
            vec![first(), second()],
            vec![None],
            vec![None, first(), None, second()],
        ] {
            let whole = serde_json::to_value(envelope(&data)).unwrap();
            let encoded = encoded(envelope(&data)).unwrap();
            assert_eq!(encoded, whole);
            let versions = encoded["versions"].as_array().unwrap();
            let kept: Vec<_> = versions.iter().map(|v| v.get("data").cloned()).collect();
            assert_eq!(kept, data);
        }
    }

    /// Data that has no version to stand in is an error, never left out.
    #[test]
    fn data_without_its_version_is_an_error() {
        for mut encoded in [
            json!({}),
            json!({"versions": {}}),
            json!({"versions": []}),
            json!({"versions": [{}, {}]}),
            json!({"versions": ["text"]}),
        ] {
            let refused = put_back(&mut encoded, vec![Some(json!({}))]);
            assert!(matches!(refused, Err(EnvelopeError::Versions)), "{encoded}");
        }
    }
}
