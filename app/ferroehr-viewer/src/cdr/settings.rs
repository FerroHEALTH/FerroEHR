// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The configuration the CDR runs with.
//!
//! `GET {management}env` answers the redacted effective configuration as one
//! tree of sections, and `404` until the deployment opts it in. Every value
//! comes from the CDR's file and its environment, so the viewer only reads it.

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// One node of the configuration tree.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Setting {
    /// A section or a table of settings, by key.
    Table(BTreeMap<String, Setting>),
    /// A list of values.
    List(Vec<Setting>),
    /// A text.
    Text(String),
    /// A number, as the CDR wrote it.
    Number(serde_json::Number),
    /// A switch.
    Flag(bool),
    /// An unset value.
    Unset,
}

impl Cdr {
    /// Reads the redacted effective configuration, section by section.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn configuration(
        &self,
        credential: &Credential,
    ) -> Result<BTreeMap<String, Setting>, CdrError> {
        let request = Request::new(Method::GET, String::from("/env"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }
}
