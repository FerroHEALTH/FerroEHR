// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The repository's dump to, and its load from, an archive on the CDR's own
//! file system, and the change of a person's binding key.
//!
//! The calls are FerroEHR's extensions `POST admin/dump`, `POST admin/load`
//! and `POST admin/party/binding-key`. No ITS-REST operation governs them:
//! the CDR's served OpenAPI document describes each.
//!
//! A dump and a load are asked for as `application/x-ndjson`: the CDR answers
//! at once, says every two seconds how far it is, and ends with a line that
//! says how the work ended. So neither has a limit but the silence of the
//! CDR, which is `cdr.timeout`.

use ferrohealth_secret::secret::Secret;
use http::{HeaderMap, Method, StatusCode, header};
use laravel::prelude::Enum;
use openehr_its::rest::client::{ClientError, ErrorBody, Request, TransportError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, Failure, FailureKind};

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

/// The media type of an answer of one JSON object a line.
pub const NDJSON: &str = "application/x-ndjson";

/// One line of a dump or a load the CDR streams, as its served `OpenAPI`
/// document describes it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    /// How far the work is.
    Progress {
        ehrs: u64,
        ehrs_total: Option<u64>,
        parties: u64,
    },
    /// The work is done.
    Summary { reports: Vec<Failed> },
    /// The work stopped before its end.
    Error { status: u16 },
}

/// One step of a dump or a load, as the page draws it. The last two end it,
/// and read as a [`Part`](crate::views::part::Part) does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum Step {
    /// The CDR is at work.
    Running {
        /// The EHRs done.
        ehrs: u64,
        /// The EHRs there are, when the CDR knows.
        ehrs_total: Option<u64>,
        /// The parties done.
        parties: u64,
    },
    /// The work is done.
    Read {
        /// What the CDR reports of single EHRs and parties.
        value: Vec<Failed>,
    },
    /// The work did not begin, stopped, or its answer was cut off.
    Failed {
        /// How it failed.
        failure: Failure,
    },
}

impl Step {
    /// The step of an answer that ended without saying how the work did.
    const fn failed(kind: FailureKind) -> Self {
        Self::Failed {
            failure: Failure { kind, status: None },
        }
    }
}

/// A dump or a load at work, read line by line.
pub struct Work {
    answer: reqwest::Response,
    /// What arrived after the last whole line.
    held: Vec<u8>,
    ended: bool,
}

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Work")
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl Work {
    /// The next step, and `None` after the one that ended the work. An
    /// answer that ends or breaks before the CDR said how the work ended is
    /// [`FailureKind::Unreachable`], never a success.
    pub async fn next(&mut self) -> Option<Step> {
        if self.ended {
            return None;
        }
        loop {
            if let Some(end) = self.held.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.held.drain(..=end).collect();
                return Some(self.step(&line));
            }
            match self.answer.chunk().await {
                Ok(Some(chunk)) => self.held.extend_from_slice(&chunk),
                Ok(None) => {
                    tracing::warn!("the CDR's answer ended before its last line");
                    break;
                }
                Err(error) => {
                    tracing::warn!(error = %error.without_url(), "the CDR's answer broke off");
                    break;
                }
            }
        }
        self.ended = true;
        Some(Step::failed(FailureKind::Unreachable))
    }

    /// The step `line` says; any but a progress line ends the work.
    fn step(&mut self, line: &[u8]) -> Step {
        let said = serde_json::from_slice::<Line>(line);
        self.ended = !matches!(said, Ok(Line::Progress { .. }));
        match said {
            Ok(Line::Progress {
                ehrs,
                ehrs_total,
                parties,
            }) => Step::Running {
                ehrs,
                ehrs_total,
                parties,
            },
            Ok(Line::Summary { reports }) => Step::Read { value: reports },
            Ok(Line::Error { status }) => {
                tracing::warn!(status, "the CDR stopped a dump or a load before its end");
                Step::Failed {
                    failure: Failure {
                        kind: FailureKind::Refused,
                        status: Some(status),
                    },
                }
            }
            Err(error) => {
                // NOTE: a line may name an EHR, so the log says where it does not read, not what it holds.
                tracing::warn!(
                    line = error.line(),
                    column = error.column(),
                    "a line of the CDR's answer does not read"
                );
                Step::failed(FailureKind::Unreadable)
            }
        }
    }
}

/// The error of a call `path` that did not complete.
fn unsent(path: &str, source: reqwest::Error) -> CdrError {
    let source = Box::new(source.without_url());
    CdrError::Call {
        source: ClientError::Transport {
            method: Method::POST,
            path: path.to_owned(),
            source: if source.is_timeout() {
                TransportError::Timeout { source }
            } else {
                TransportError::Send { source }
            },
        },
    }
}

/// The body of a change of a binding key.
#[derive(Serialize)]
struct BindingKey<'a> {
    party_id: Uuid,
    issuer: &'a str,
    id: &'a str,
}

impl Cdr {
    /// Starts a dump of the repository to an archive, or a load of one into
    /// it, and returns the work to read step by step.
    ///
    /// What the CDR left out
    /// is in its last step: among it, at a load, an EHR whose id the
    /// repository already holds. The CDR goes on when the answer is dropped.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `405` of a CDR whose admin API is off, the `400` of a body it does not
    /// take, the `409` of a dump to a location that holds an archive and the
    /// `500` of a location the CDR cannot use, [`CdrError::Shape`] for a
    /// `200` that is no stream, and the errors of the call.
    pub async fn transfer(
        &self,
        credential: &Credential,
        transfer: &Transfer,
    ) -> Result<Work, CdrError> {
        let path = match transfer {
            Transfer::Dump(_) => "/admin/dump",
            Transfer::Load { .. } => "/admin/load",
        };
        let called = |source: ClientError| CdrError::Call { source };
        let mut request = Request::new(Method::POST, path.to_owned());
        request.json_body(transfer, None).map_err(called)?;
        request.header("accept", NDJSON).map_err(called)?;
        self.declare(&mut request, credential).await?;
        let authorization = credential.credentials().header_value().map_err(|source| {
            called(ClientError::InvalidCredentials {
                method: Method::POST,
                path: path.to_owned(),
                source,
            })
        })?;
        let base = self.extensions.as_str().trim_end_matches('/');
        self.tls.clear(&self.root).await;
        let answer = self
            .streaming
            .post(format!("{base}{path}"))
            .headers(HeaderMap::clone(request.headers()))
            .header(header::AUTHORIZATION, authorization)
            .body(request.body().unwrap_or_default().to_vec())
            .send()
            .await
            .map_err(|source| unsent(path, source))?;
        let status = answer.status();
        if status != StatusCode::OK {
            let body = answer
                .bytes()
                .await
                .map_err(|source| unsent(path, source))?;
            return Err(CdrError::Status {
                status,
                body: ErrorBody::from_bytes(body),
            });
        }
        if answer
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|media| !media.as_bytes().starts_with(NDJSON.as_bytes()))
        {
            return Err(CdrError::Shape);
        }
        Ok(Work {
            answer,
            held: Vec::new(),
            ended: false,
        })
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
