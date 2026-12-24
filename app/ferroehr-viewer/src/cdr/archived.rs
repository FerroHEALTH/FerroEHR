// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Since when a record is archived, as the read of its EHR says.
//!
//! The CDR writes each read to the record's access log, and the mark hardly
//! ever changes, so an answer is held for [`HELD`] for the user, the session
//! and the record that asked. A move of the record through this viewer drops
//! it, and a failure is never held. No specification governs this: our own
//! design (#8224).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use http::{Method, StatusCode};
use jiff::{SignedDuration, Timestamp};
use openehr_its::rest::client::Request;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::cdr::{Cdr, Credential, SignedAs};

/// How long an answer stands, so a move made elsewhere shows this much later.
pub const HELD: SignedDuration = SignedDuration::from_mins(5);

/// The response header of `GET /ehr/{ehr_id}` that says since when the EHR is
/// archived, FerroEHR's own.
const ARCHIVED_SINCE: &str = "ferroehr-archived-since";

/// Who asked: an access token belongs to one session of one user.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Reader {
    /// The holder of the access token with this SHA-256.
    Bearer([u8; 32]),
    /// The CDR account of this name.
    Account(String),
}

impl Reader {
    fn of(credential: &Credential) -> Self {
        match &credential.signed_as {
            SignedAs::Bearer(token) => {
                Self::Bearer(Sha256::digest(token.expose().as_bytes()).into())
            }
            SignedAs::Basic { username, .. } => Self::Account(username.clone()),
        }
    }
}

/// An answer and the instant it stops standing.
#[derive(Clone)]
struct Until {
    ends: Timestamp,
    since: Option<String>,
}

/// The held answers, one set for every clone of a [`Cdr`].
#[derive(Clone, Default)]
pub(super) struct Archived(Arc<Mutex<BTreeMap<(Uuid, Reader), Until>>>);

impl std::fmt::Debug for Archived {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Archived").finish_non_exhaustive()
    }
}

impl Archived {
    /// Drops what is held of the record `ehr_id`, for every reader.
    pub(super) fn forget(&self, ehr_id: Uuid) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(held, _), _| *held != ehr_id);
    }
}

impl Cdr {
    /// Since when the EHR `ehr_id` is archived, at most [`HELD`] old; `None`
    /// when it is not, or when the CDR does not answer the read.
    pub(super) async fn archived_since(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Option<String> {
        let now = laravel::now().timestamp();
        let key = (ehr_id, Reader::of(credential));
        let held = self
            .archived
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .filter(|held| held.ends > now)
            .cloned();
        if let Some(held) = held {
            return held.since;
        }
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}"));
        let since = match self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => answer.header(ARCHIVED_SINCE),
            // NOTE: our own design (#8224), the page draws the refusal of the row already, and
            // this read adds nothing to it when it fails too.
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "EHR", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                return None;
            }
        };
        let mut all = self
            .archived
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, held| held.ends > now);
        all.insert(
            key,
            Until {
                ends: now.saturating_add(HELD).unwrap_or(now),
                since: since.clone(),
            },
        );
        since
    }
}
