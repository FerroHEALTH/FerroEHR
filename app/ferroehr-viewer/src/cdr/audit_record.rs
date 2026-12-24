// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The read of one audit record and its stored document with the patient's
//! identifier masked.
//!
//! The read is the FHIR R4 `read` of an `AuditEvent` (`http.html#read`),
//! `GET {root}fhir/r4/AuditEvent/{id}`, beside the ITI-81 search. The
//! document names the subject by its identifier, which can be a national
//! one, so [`Record`] holds the document only with that value masked.

use std::fmt;
use std::str::FromStr;

use ferrohealth_secret::secret::Secret;
use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::Deserialize as _;
#[expect(
    clippy::disallowed_types,
    reason = "the stored AuditEvent is an external FHIR resource (#1694), masked and shown whole"
)]
use serde_json::Value;

use crate::cdr::audit::{AuditEvent, FHIR_JSON};
use crate::cdr::{Cdr, CdrError, Credential};

/// What a masked value reads as.
const MASK: &str = "****";

/// The shortest identifier masked inside a longer word; a shorter one is
/// masked where it stands as a word, since most words hold one or two of its
/// letters by chance.
const LEAST_INSIDE: usize = 4;

/// The logical id of a record: a FHIR R4 `id`, `[A-Za-z0-9\-\.]{1,64}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditId(String);

/// A text that is no FHIR R4 `id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the text is no FHIR id")]
pub struct NoFhirId;

impl FromStr for AuditId {
    type Err = NoFhirId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let written = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.');
        // NOTE: RFC 3986 §5.2.4 removes a dot segment from a path, so neither can name a record.
        if (1..=64).contains(&text.len())
            && text.bytes().all(written)
            && !matches!(text, "." | "..")
        {
            Ok(Self(text.to_owned()))
        } else {
            Err(NoFhirId)
        }
    }
}

impl fmt::Display for AuditId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One record as the CDR stores it.
pub struct Record {
    /// The patient's identifier, which the patient list is read by.
    pub subject: Option<Secret>,
    /// The record typed over what the page reads, from the masked document.
    pub event: AuditEvent,
    /// Its document as indented JSON, the patient's identifier and every
    /// query masked.
    pub document: String,
}

impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record").finish_non_exhaustive()
    }
}

impl Record {
    /// The record the CDR's `document` holds.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when the document is no `AuditEvent`.
    #[expect(
        clippy::disallowed_types,
        reason = "the stored AuditEvent is an external FHIR resource (#1694), masked and shown whole"
    )]
    fn of(mut document: Value) -> Result<Self, CdrError> {
        let stored = AuditEvent::deserialize(&document).map_err(|_unread| CdrError::Shape)?;
        let subject = stored.patient().cloned();
        mask(&mut document, subject.as_ref().map(Secret::expose));
        let mut event = AuditEvent::deserialize(&document).map_err(|_unread| CdrError::Shape)?;
        event.recorded = stored.recorded;
        let document =
            serde_json::to_string_pretty(&document).map_err(|_unwritten| CdrError::Shape)?;
        Ok(Self {
            subject,
            event,
            document,
        })
    }
}

/// Masks `identifier` wherever `value` holds it, and the text of every query,
/// which can search by it in an encoding of its own.
#[expect(
    clippy::disallowed_types,
    reason = "the stored AuditEvent is an external FHIR resource (#1694), masked and shown whole"
)]
fn mask(value: &mut Value, identifier: Option<&str>) {
    match value {
        Value::String(text) => {
            let Some(identifier) = identifier.filter(|identifier| !identifier.is_empty()) else {
                return;
            };
            if text.contains(identifier) {
                *text = masked(text, identifier);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| mask(item, identifier)),
        Value::Object(members) => {
            for (name, member) in members.iter_mut() {
                // NOTE: FHIR R4 AuditEvent.entity.query and entity.detail.valueBase64Binary are
                // base64, so a text search would miss an identifier inside them.
                if matches!(name.as_str(), "query" | "valueBase64Binary") && member.is_string() {
                    *member = Value::from(MASK);
                } else {
                    mask(member, identifier);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// `text` with each place `identifier` stands in it masked: anywhere for one of
/// [`LEAST_INSIDE`] octets or more, else as a word.
fn masked(text: &str, identifier: &str) -> String {
    let mut written = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(identifier) {
        let inside = (written.chars().chain(before.chars()).next_back())
            .is_some_and(char::is_alphanumeric)
            || after.chars().next().is_some_and(char::is_alphanumeric);
        written.push_str(before);
        written.push_str(if inside && identifier.len() < LEAST_INSIDE {
            identifier
        } else {
            MASK
        });
        rest = after;
    }
    written.push_str(rest);
    written
}

impl Cdr {
    /// Reads the audit record `id` (`GET {root}fhir/r4/AuditEvent/{id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `403` of a
    /// user without the CDR's admin role and the `404` of an id no record
    /// carries among them, [`CdrError::Shape`] for a document that is no
    /// `AuditEvent`, and the errors of the call.
    pub async fn audit_event(
        &self,
        credential: &Credential,
        id: &AuditId,
    ) -> Result<Record, CdrError> {
        let mut request = Request::new(Method::GET, format!("/AuditEvent/{id}"));
        request
            .header("Accept", FHIR_JSON)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.fhir, request, credential, StatusCode::OK)
            .await?;
        Record::of(answer.json().map_err(|source| CdrError::Call { source })?)
    }
}

#[cfg(test)]
mod tests {
    use ferrohealth_secret::secret::Secret;
    #[expect(
        clippy::disallowed_types,
        reason = "the stored AuditEvent is an external FHIR resource (#1694), masked and shown whole"
    )]
    use serde_json::Value;

    use super::{AuditId, NoFhirId, Record};

    const DOCUMENT: &str = r#"{
        "resourceType": "AuditEvent",
        "recorded": "2026-12-18T10:04:12.204Z",
        "type": { "code": "rest" },
        "outcomeDesc": "read of SYN-000-4821",
        "entity": [
            { "type": { "code": "1" }, "role": { "code": "1" }, "what": { "identifier": { "value": "SYN-000-4821" } } },
            { "type": { "code": "2" }, "what": { "identifier": { "value": "8fa1::example.cdr::1" } }, "query": "U1lOLTAwMC00ODIx" }
        ]
    }"#;

    #[expect(
        clippy::disallowed_types,
        reason = "the stored AuditEvent is an external FHIR resource (#1694), masked and shown whole"
    )]
    fn record(document: &str) -> Record {
        let value: Value = serde_json::from_str(document).expect("a document");
        Record::of(value).expect("an AuditEvent")
    }

    #[test]
    fn the_document_masks_the_patients_identifier_wherever_it_stands() {
        let read = record(DOCUMENT);
        assert!(!read.document.contains("SYN-000-4821"), "the identifier");
        assert!(read.document.contains("read of ****"), "inside a text");
        assert!(read.document.contains("8fa1::example.cdr::1"), "the object");
        assert_eq!(
            read.subject.as_ref().map(Secret::expose),
            Some("SYN-000-4821"),
            "the patient list is read by it"
        );
    }

    #[test]
    fn the_document_masks_a_query_which_is_base64() {
        assert!(!record(DOCUMENT).document.contains("U1lOLTAwMC00ODIx"));
    }

    #[test]
    fn a_short_identifier_is_masked_as_a_word_and_not_inside_one() {
        let read = record(&DOCUMENT.replace("SYN-000-4821", "e"));
        assert!(read.document.contains("read of ****"));
        assert!(read.document.contains(r#""value": "****""#));
        assert!(
            read.document.contains("AuditEvent"),
            "a word keeps its letters"
        );
    }

    #[test]
    fn a_text_outside_the_fhir_id_form_names_no_record() {
        for text in ["", ".", "..", "a/b", "a b", "a?b", &"a".repeat(65)] {
            assert_eq!(text.parse::<AuditId>(), Err(NoFhirId), "{text}");
        }
        assert_eq!(
            "access-log-12"
                .parse::<AuditId>()
                .map(|id| id.to_string())
                .as_deref(),
            Ok("access-log-12")
        );
    }
}
