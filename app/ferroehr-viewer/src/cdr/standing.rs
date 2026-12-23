// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the frame of every page states of the CDR, held for [`HELD`].
//!
//! The release and the deployment profile change when the CDR restarts, so
//! a page takes the last answer for that long and sends no call of its own.
//! A failure is never held, and a call that finds the CDR failing drops what
//! is held ([`Standing::doubt`]), so the page that shows the failure states
//! the CDR as it is now. No specification governs this: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use sha2::{Digest as _, Sha256};

use crate::cdr::{Cdr, CdrError, Credential, PublicStatus, SignedAs};

/// How long an answer stands.
pub const HELD: SignedDuration = SignedDuration::from_secs(30);

/// Whose reading of the full status document a count is: the CDR decides by
/// the credential who may read it, so no user is shown another's.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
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
struct Until<T> {
    ends: Timestamp,
    answer: T,
}

/// The held answers, one set for every clone of a [`Cdr`].
#[derive(Clone, Default)]
pub(super) struct Standing {
    status: Arc<Mutex<Option<Until<PublicStatus>>>>,
    open: Arc<Mutex<BTreeMap<Reader, Until<Option<usize>>>>>,
}

impl std::fmt::Debug for Standing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Standing").finish_non_exhaustive()
    }
}

impl Standing {
    /// Drops the held status when `error` says the CDR did not answer or
    /// failed, so the next reader asks for it again. A refusal is an answer of
    /// a CDR that works, and leaves it.
    pub(super) fn doubt(&self, error: &CdrError) {
        let failure = error.failure();
        if failure.status.is_none_or(|status| status >= 500) {
            self.status
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
        }
    }
}

/// The current instant and the one an answer read now stops standing at.
fn span() -> (Timestamp, Timestamp) {
    let now = laravel::now().timestamp();
    (now, now.saturating_add(HELD).unwrap_or(now))
}

impl Cdr {
    /// The CDR's public status document, at most [`HELD`] old.
    ///
    /// # Errors
    /// As [`Cdr::status`].
    pub async fn standing(&self) -> Result<PublicStatus, CdrError> {
        let (now, ends) = span();
        let held = self
            .standing
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(held) = held.filter(|held| held.ends > now) {
            return Ok(held.answer);
        }
        let answer = self.status().await?;
        *self
            .standing
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Until {
            ends,
            answer: answer.clone(),
        });
        Ok(answer)
    }

    /// The count of open production safeguards the full status document
    /// names to the user holding `credential`, at most [`HELD`] old; `None`
    /// when the CDR does not serve it to them.
    pub async fn open_safeguards(&self, credential: &Credential) -> Option<usize> {
        let (now, ends) = span();
        let reader = Reader::of(credential);
        let held = self
            .standing
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&reader)
            .filter(|held| held.ends > now)
            .cloned();
        if let Some(held) = held {
            return held.answer;
        }
        // NOTE: no specification governs this: our own design; a management surface that is
        // off or refuses the user leaves the count legitimately unknown, and the band says so.
        let answer = match self.full_status(credential).await {
            Ok(full) => Some(full.deployment.gaps.len()),
            Err(error) => {
                let failure = error.failure();
                tracing::debug!(kind = ?failure.kind, status = ?failure.status, "the CDR's full status did not read");
                // A refusal stands as long as an answer; a CDR out of reach is asked again.
                failure.status?;
                None
            }
        };
        let mut open = self
            .standing
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, held| held.ends > now);
        open.insert(reader, Until { ends, answer });
        answer
    }
}
