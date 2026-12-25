// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Work the CDR does while its answer runs, read line by line.
//!
//! FerroEHR's extensions that take long answer `application/x-ndjson` when
//! asked: one JSON object a line, which says how far the work is, and a last
//! one that says how it ended. So such work has no limit but the silence of
//! the CDR, which is `cdr.timeout`. No ITS-REST operation governs the form.

use std::marker::PhantomData;

use http::{HeaderMap, Method, StatusCode, header};
use openehr_its::rest::client::{ClientError, ErrorBody, Request, TransportError};

use crate::cdr::{Cdr, CdrError, Credential, Failure, FailureKind};

/// The media type of an answer of one JSON object a line.
pub const NDJSON: &str = "application/x-ndjson";

/// What one line of the work says, as a page draws it.
pub trait Stepped: Sized {
    /// The step `line` says.
    ///
    /// # Errors
    /// The error of a line that is none of the work's.
    fn read(line: &[u8]) -> Result<Self, serde_json::Error>;

    /// Whether another step follows this one.
    fn goes_on(&self) -> bool;

    /// The one step of work the CDR did not begin.
    fn refused(failure: Failure) -> Self;

    /// The last step of work whose answer ended, broke or stopped reading
    /// before it said how the work ended.
    fn cut_off(failure: Failure) -> Self;
}

/// Work of the CDR, read step by step.
pub struct Work<S> {
    answer: reqwest::Response,
    /// What arrived after the last whole line.
    held: Vec<u8>,
    ended: bool,
    steps: PhantomData<fn() -> S>,
}

impl<S> std::fmt::Debug for Work<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Work")
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl<S: Stepped> Work<S> {
    /// The next step, and `None` after the one that ended the work. An
    /// answer that ends or breaks before its last line is
    /// [`Stepped::cut_off`], never a success.
    pub async fn next(&mut self) -> Option<S> {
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
        Some(self.cut_off(FailureKind::Unreachable))
    }

    /// The step `line` says, and whether it ends the work.
    fn step(&mut self, line: &[u8]) -> S {
        match S::read(line) {
            Ok(step) => {
                self.ended = !step.goes_on();
                step
            }
            Err(error) => {
                // NOTE: a line may name an EHR, so the log says where it does not read, not what it holds.
                tracing::warn!(
                    line = error.line(),
                    column = error.column(),
                    "a line of the CDR's answer does not read"
                );
                self.cut_off(FailureKind::Unreadable)
            }
        }
    }

    /// Ends the work as cut off.
    fn cut_off(&mut self, kind: FailureKind) -> S {
        self.ended = true;
        S::cut_off(Failure { kind, status: None })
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

impl Cdr {
    /// Sends `request`, a `POST` below the CDR's extensions, as the user and
    /// returns the work it began.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a `200` that is no stream, and the errors of the
    /// call.
    pub(super) async fn begin<S>(
        &self,
        credential: &Credential,
        mut request: Request,
    ) -> Result<Work<S>, CdrError> {
        let called = |source: ClientError| CdrError::Call { source };
        request.header("accept", NDJSON).map_err(called)?;
        self.declare(&mut request, credential).await?;
        let path = request.path();
        let authorization = credential.credentials().header_value().map_err(|source| {
            called(ClientError::InvalidCredentials {
                method: Method::POST,
                path: path.to_owned(),
                source,
            })
        })?;
        let mut url = self.extensions.clone();
        url.set_path(&format!("{}{path}", url.path().trim_end_matches('/')));
        let query = request.query_string();
        url.set_query((!query.is_empty()).then_some(query));
        self.tls.clear(&self.root).await;
        let answer = self
            .streaming
            .post(url)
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
            steps: PhantomData,
        })
    }
}
