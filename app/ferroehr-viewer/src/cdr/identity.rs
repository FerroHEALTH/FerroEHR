// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient identity messages the CDR refused.
//!
//! The CDR's own extension serves the list (`GET {ext}admin/pmir/messages`), a retry
//! (`POST {ext}admin/pmir/messages/{id}/retry`) and a settlement
//! (`POST {ext}admin/pmir/messages/{id}/settle`).
//!
//! The CDR answers no identifier value, only counts of the splits a message
//! keeps.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// One person a refused message keeps split, as counts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Split {
    /// The identifiers kept split.
    pub identifiers: u64,
    /// The record subjects kept split.
    pub subjects: u64,
}

/// One refused message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Refused {
    /// The message's `MessageHeader.id`.
    #[serde(rename(deserialize = "message_id"))]
    pub message_id: Uuid,
    /// The refusal code.
    pub reason: String,
    /// When the CDR received it.
    #[serde(rename(deserialize = "received_at"))]
    pub received_at: String,
    /// When the CDR refused it.
    #[serde(rename(deserialize = "refused_at"))]
    pub at: String,
    /// How often it was applied.
    pub attempts: u64,
    /// How many registry identities it names.
    #[serde(deserialize_with = "counted")]
    pub identities: u64,
    /// The persons it keeps split.
    #[serde(default)]
    pub splits: Vec<Split>,
}

/// The number of entries of a list, read without keeping them.
fn counted<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let entries = Vec::<serde::de::IgnoredAny>::deserialize(deserializer)?;
    u64::try_from(entries.len()).map_err(serde::de::Error::custom)
}

/// The list answer.
#[derive(Deserialize)]
struct Listed {
    /// The refused messages, oldest first.
    messages: Vec<Refused>,
}

/// How a settlement closes a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, laravel::prelude::Enum)]
pub enum Decision {
    /// Closed unapplied, its splits kept.
    #[serde(rename = "discard")]
    Discard,
    /// Its splits lifted.
    #[serde(rename = "lift-splits")]
    LiftSplits,
}

/// A settlement's body.
#[derive(Serialize)]
struct Settlement<'a> {
    /// How it closes.
    decision: Decision,
    /// Why.
    reason: &'a str,
}

impl Cdr {
    /// Lists the refused identity messages (`GET {ext}admin/pmir/messages`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn refused_messages(
        &self,
        credential: &Credential,
    ) -> Result<Vec<Refused>, CdrError> {
        let request = Request::new(Method::GET, String::from("/admin/pmir/messages"));
        let listed: Listed = decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(listed.messages)
    }

    /// Applies the refused message `id` again.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `202`, and the errors
    /// of the call.
    pub async fn retry_message(&self, credential: &Credential, id: Uuid) -> Result<(), CdrError> {
        let request = Request::new(Method::POST, format!("/admin/pmir/messages/{id}/retry"));
        self.answer(&self.extensions, request, credential, StatusCode::ACCEPTED)
            .await
            .map(drop)
    }

    /// Settles the refused message `id` with `decision` and `reason`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn settle_message(
        &self,
        credential: &Credential,
        id: Uuid,
        decision: Decision,
        reason: &str,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, format!("/admin/pmir/messages/{id}/settle"));
        request
            .json_body(&Settlement { decision, reason }, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.extensions, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }
}
