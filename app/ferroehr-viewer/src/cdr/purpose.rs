// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The purpose of use the viewer declares on every request it makes as a
//! user: `[cdr] purpose_of_use`, in the header the CDR names.
//!
//! An access policy may require a purpose for every access, and then refuses
//! a request that declares none. The CDR names the header it reads and the
//! codes it accepts at `GET {extensions}access/purposes`. No openEHR
//! specification governs the purpose of use: our own design.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// How long the header the CDR named is used before it is asked again.
const HELD_FOR: Duration = Duration::from_secs(300);

/// What the CDR's purposes route answers, typed over what the viewer reads.
#[derive(Debug, Deserialize)]
struct Offered {
    /// The request header a purpose is declared in.
    header: String,
    /// The codes the CDR accepts; none accepts any code.
    codes: Vec<Code>,
}

/// One accepted purpose of use.
#[derive(Debug, Deserialize)]
struct Code {
    /// The code.
    code: String,
}

/// The configured purpose and the header the CDR last named for it.
#[derive(Debug, Clone)]
pub(super) struct Purpose {
    /// `[cdr] purpose_of_use`.
    code: String,
    /// What the CDR last named.
    held: Arc<Mutex<Option<Held>>>,
}

/// The header the CDR named at one read.
#[derive(Debug, Clone)]
struct Held {
    /// When it was read.
    read: Instant,
    /// The header, `None` for a CDR that keeps no access log and so takes no
    /// purpose.
    header: Option<String>,
}

impl Purpose {
    /// Declares `code` on every request.
    pub(super) fn new(code: String) -> Self {
        Self {
            code,
            held: Arc::default(),
        }
    }

    /// What the CDR named within [`HELD_FOR`], `None` when it is to be asked.
    /// The reads of one page may each ask, so none waits for another's failure.
    fn known(&self) -> Option<Held> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.clone().filter(|held| held.read.elapsed() < HELD_FOR)
    }

    /// Keeps `header` as what the CDR named now.
    fn hold(&self, header: Option<String>) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(Held {
            read: Instant::now(),
            header,
        });
    }
}

impl Cdr {
    /// Adds the configured purpose of use to `request`, in the header the CDR
    /// names; without one configured, or before a CDR that keeps no access
    /// log, `request` stays as it is.
    ///
    /// # Errors
    /// The errors of the purposes read, a refused credential aside: the
    /// request itself is answered that refusal.
    pub(super) async fn declare(
        &self,
        request: &mut Request,
        credential: &Credential,
    ) -> Result<(), CdrError> {
        let Some(purpose) = &self.purpose else {
            return Ok(());
        };
        let header = match purpose.known() {
            Some(held) => held.header,
            None => match self.purpose_header(&purpose.code, credential).await {
                Ok(header) => {
                    purpose.hold(header.clone());
                    header
                }
                Err(error) if error.refused() == Some(StatusCode::UNAUTHORIZED) => None,
                Err(error) => return Err(error),
            },
        };
        let Some(header) = header else {
            return Ok(());
        };
        request
            .header(&header, &purpose.code)
            .map(drop)
            .map_err(|source: ClientError| CdrError::Call { source })
    }

    /// The header the CDR reads a purpose from
    /// (`GET {extensions}access/purposes`), `None` when it keeps no access
    /// log. A `code` the CDR does not accept is logged, since the CDR reads
    /// it as no purpose.
    async fn purpose_header(
        &self,
        code: &str,
        credential: &Credential,
    ) -> Result<Option<String>, CdrError> {
        let request = Request::new(Method::GET, String::from("/access/purposes"));
        let offered: Offered = match self
            .exchange(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer)?,
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => return Ok(None),
            Err(error) => return Err(error),
        };
        if !offered.codes.is_empty() && !offered.codes.iter().any(|accepted| accepted.code == code)
        {
            tracing::error!(
                code,
                "the CDR does not accept `cdr.purpose_of_use`, and reads each request as without a purpose"
            );
        }
        Ok(Some(offered.header))
    }
}
