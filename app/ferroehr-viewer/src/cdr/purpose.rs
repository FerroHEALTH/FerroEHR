// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the viewer declares with a user's requests: the purpose of use, and
//! the reason for one record they open outside their care relationships.
//!
//! An access policy may require a purpose for every access, and may admit an
//! access no care relationship covers when the user states why. The CDR
//! names the headers it reads both from and the codes it accepts at
//! `GET {extensions}access/purposes`, and it alone decides what a purpose
//! and a reason open. No openEHR specification governs either: our own
//! design.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::Deserialize;

use crate::cdr::query::EHR;
use crate::cdr::{Cdr, CdrError, Credential, Stated, decode};

/// How long the CDR's answer is used before it is asked again.
const HELD_FOR: Duration = Duration::from_secs(300);

/// What the CDR's purposes route answers.
#[derive(Debug, Clone, Deserialize)]
pub struct Offered {
    /// The request header a purpose is declared in.
    header: String,
    /// The request header a reason is stated in; `None` from a CDR that
    /// takes none.
    #[serde(default)]
    reason_header: Option<String>,
    /// The codes the CDR accepts; none accepts any code.
    pub codes: Vec<Code>,
}

/// One accepted purpose of use.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Code {
    /// The code.
    pub code: String,
    /// Its text, when the CDR's terminology server gives one.
    #[serde(default)]
    pub display: Option<String>,
}

impl Offered {
    /// Whether the CDR accepts `code`.
    #[must_use]
    pub fn accepts(&self, code: &str) -> bool {
        self.codes.is_empty() || self.codes.iter().any(|accepted| accepted.code == code)
    }

    /// Whether a user can state why they open a record.
    #[must_use]
    pub const fn takes_a_reason(&self) -> bool {
        self.reason_header.is_some()
    }
}

/// The configured purpose and what the CDR last offered.
#[derive(Debug, Clone)]
pub(super) struct Purposes {
    /// `[cdr] purpose_of_use`.
    configured: Option<String>,
    /// What the CDR last answered.
    held: Arc<Mutex<Option<Held>>>,
}

/// The CDR's answer at one read.
#[derive(Debug, Clone)]
struct Held {
    /// When it was read.
    read: Instant,
    /// The answer, `None` for a CDR that keeps no access log and so takes no
    /// purpose.
    offered: Option<Offered>,
}

impl Purposes {
    /// Declares `configured` for a user who chose no purpose.
    pub(super) fn new(configured: Option<String>) -> Self {
        Self {
            configured,
            held: Arc::default(),
        }
    }

    /// What the CDR answered within [`HELD_FOR`], `None` when it is to be
    /// asked. The reads of one page may each ask, so none waits for another's
    /// failure.
    fn known(&self) -> Option<Held> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.clone().filter(|held| held.read.elapsed() < HELD_FOR)
    }

    /// Keeps `offered` as what the CDR answered now.
    fn hold(&self, offered: Option<Offered>) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(Held {
            read: Instant::now(),
            offered,
        });
    }
}

/// Whether `request` is about the record of `stated`: its path holds the EHR
/// id, or it names the EHR its query reads.
fn names(request: &Request, stated: &Stated) -> bool {
    let ehr_id = stated.ehr_id.to_string();
    request.path().split('/').any(|part| part == ehr_id)
        || request
            .headers()
            .get(EHR)
            .is_some_and(|named| named.as_bytes() == ehr_id.as_bytes())
}

/// `reason` as its header carries it: percent-encoded UTF-8 (RFC 3986 §2.1),
/// so any language travels in an HTTP header.
fn encoded(reason: &str) -> String {
    reason.bytes().fold(String::new(), |mut text, byte| {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            text.push(char::from(byte));
        } else {
            text.push('%');
            text.extend(
                [byte >> 4, byte & 0x0F]
                    .into_iter()
                    .filter_map(|half| char::from_digit(u32::from(half), 16))
                    .map(|digit| digit.to_ascii_uppercase()),
            );
        }
        text
    })
}

impl Cdr {
    /// Adds to `request` what `credential` declares: for the record they
    /// stated a reason for, its purpose and that reason; for any other
    /// request the purpose they chose, else the configured one.
    ///
    /// A chosen purpose the CDR no longer accepts is not declared. Before a
    /// CDR that keeps no access log `request` stays as it is.
    ///
    /// # Errors
    /// The errors of the purposes read, a refused credential aside: the
    /// request itself is answered that refusal.
    pub(super) async fn declare(
        &self,
        request: &mut Request,
        credential: &Credential,
    ) -> Result<(), CdrError> {
        let stated = credential
            .stated
            .as_ref()
            .filter(|stated| names(request, stated));
        if stated.is_none() && credential.purpose.is_none() && self.purposes.configured.is_none() {
            return Ok(());
        }
        let offered = match self.offered(credential).await {
            Ok(Some(offered)) => offered,
            Ok(None) => return Ok(()),
            Err(error) if error.refused() == Some(StatusCode::UNAUTHORIZED) => return Ok(()),
            Err(error) => return Err(error),
        };
        let chosen = credential
            .purpose
            .as_ref()
            .filter(|code| offered.accepts(code));
        let Some(code) = stated
            .map(|stated| &stated.purpose)
            .or(chosen)
            .or(self.purposes.configured.as_ref())
        else {
            return Ok(());
        };
        let refused = |source: ClientError| CdrError::Call { source };
        request.header(&offered.header, code).map_err(refused)?;
        if let (Some(stated), Some(header)) = (stated, &offered.reason_header) {
            request
                .header(header, &encoded(stated.reason.expose()))
                .map_err(refused)?;
        }
        Ok(())
    }

    /// The purposes of use the CDR accepts
    /// (`GET {extensions}access/purposes`), `None` when it keeps no access
    /// log. A configured purpose it does not accept is logged, since the CDR
    /// reads it as no purpose.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `404`, and
    /// the errors of the call.
    pub async fn offered(&self, credential: &Credential) -> Result<Option<Offered>, CdrError> {
        if let Some(held) = self.purposes.known() {
            return Ok(held.offered);
        }
        let request = Request::new(Method::GET, String::from("/access/purposes"));
        let offered: Option<Offered> = match self
            .exchange(&self.extensions, request, credential, &[StatusCode::OK])
            .await
        {
            Ok(answer) => Some(decode(&answer)?),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => None,
            Err(error) => return Err(error),
        };
        if let (Some(offered), Some(code)) = (&offered, &self.purposes.configured)
            && !offered.accepts(code)
        {
            tracing::error!(
                code,
                "the CDR does not accept `cdr.purpose_of_use`, and reads each request as without a purpose"
            );
        }
        self.purposes.hold(offered.clone());
        Ok(offered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_in_any_language_travels_percent_encoded() {
        assert_eq!(
            encoded("Spoed: één arts, nu"),
            "Spoed%3A%20%C3%A9%C3%A9n%20arts%2C%20nu"
        );
        assert_eq!(encoded("a-b.c_d~1"), "a-b.c_d~1");
    }
}
