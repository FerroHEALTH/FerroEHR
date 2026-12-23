// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The repository's dump to, and its load from, an archive on the CDR's own
//! file system, and the change of a person's binding key.
//!
//! The calls are FerroEHR's extensions `POST admin/dump`, `POST admin/load`
//! and `POST admin/party/binding-key`. No ITS-REST operation governs them:
//! the CDR's served OpenAPI document describes each.

use ferrohealth_secret::secret::Secret;
use http::{Method, StatusCode};
use laravel::prelude::Enum;
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// How a dump writes the content of each version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// Canonical JSON, inline.
    OpenehrCanonicalJson,
    /// One canonical XML document for each version.
    OpenehrCanonicalXml,
}

/// The container a dump writes; without one the files stay loose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
pub enum Compression {
    /// A ZIP file.
    #[serde(rename = "zip")]
    Zip,
    /// A 7z file.
    #[serde(rename = "7z")]
    SevenZip,
}

/// What a dump writes and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dump {
    /// The archive's location on the CDR's file system.
    #[serde(rename = "file_sys_loc")]
    pub location: String,
    /// How the content is written.
    #[serde(rename = "logical_format")]
    pub format: Format,
    /// The container, when the dump is compressed.
    #[serde(rename = "compression_format", skip_serializing_if = "Option::is_none")]
    pub compression: Option<Compression>,
}

/// Which way the repository moves, with the body its call takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Transfer {
    /// Every EHR to an archive (`POST admin/dump`).
    Dump(Dump),
    /// An archive into the repository (`POST admin/load`).
    Load {
        /// The archive's location on the CDR's file system.
        #[serde(rename = "file_sys_loc")]
        location: String,
    },
}

/// One EHR or party a dump or a load did not take.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failed {
    /// The entity's type, such as `EHR`.
    #[serde(rename(deserialize = "entity_type"))]
    pub kind: String,
    /// The entity's id.
    #[serde(rename(deserialize = "entity_id"))]
    pub id: String,
    /// Whether the CDR took it all the same.
    #[serde(rename(deserialize = "dump_status"))]
    pub taken: bool,
    /// Why it was left out, when the CDR says so.
    #[serde(default)]
    pub error: Option<String>,
}

/// The body of a change of a binding key.
#[derive(Serialize)]
struct BindingKey<'a> {
    party_id: Uuid,
    issuer: &'a str,
    id: &'a str,
}

impl Cdr {
    /// Dumps the repository to an archive or loads one into it, and answers
    /// what was left out: among it, at a load, an EHR whose id the repository
    /// already holds. The CDR answers when it is done, so the call has the
    /// limit `cdr.archive_timeout`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `405` of a CDR whose admin API is off, the `400` of an archive that
    /// does not read, the `409` of a dump to a location that holds one, the
    /// `500` of a location the CDR cannot use and the `503` of work past the
    /// CDR's own `server.request_timeout`, and the errors of the call.
    pub async fn transfer(
        &self,
        credential: &Credential,
        transfer: &Transfer,
    ) -> Result<Vec<Failed>, CdrError> {
        let path = match transfer {
            Transfer::Dump(_) => "/admin/dump",
            Transfer::Load { .. } => "/admin/load",
        };
        let mut request = Request::new(Method::POST, String::from(path));
        request
            .json_body(transfer, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let unhurried = Self {
            transport: self.archive_transport.clone(),
            ..self.clone()
        };
        decode(
            &unhurried
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Gives the person `party` the binding key `id` of `issuer`, by which a
    /// login is taken for that person; the old key of the issuer binds no
    /// more.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `409` of a key that is bound to another person, and the errors of the
    /// call.
    pub async fn rekey(
        &self,
        credential: &Credential,
        party: Uuid,
        issuer: &str,
        id: &Secret,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, String::from("/admin/party/binding-key"));
        let body = BindingKey {
            party_id: party,
            issuer,
            id: id.expose(),
        };
        request
            .json_body(&body, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
        .await
        .map(drop)
    }
}
