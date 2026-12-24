// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the frame of every page states of the CDR, held for [`HELD`].
//!
//! The release and the deployment profile change when the CDR restarts, so
//! a page takes the last answer for that long and sends no call of its own.
//! A failure is never held, and a call that finds the CDR failing drops what
//! is held (`Standing::doubt`), so the page that shows the failure states
//! the CDR as it is now. No specification governs this: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use sha2::{Digest as _, Sha256};

use crate::cdr::dashboard::COMMITTED;
use crate::cdr::query::Scope;
use crate::cdr::reach::Reach;
use crate::cdr::{Cdr, CdrError, Credential, PublicStatus, SignedAs};

/// How long an answer stands.
pub const HELD: SignedDuration = SignedDuration::from_secs(30);

/// How long the count of a day that has ended stands. The count is by commit
/// time, which the CDR sets, so only an erasure or a change of the user's access
/// alters it.
pub const HELD_DAY: SignedDuration = SignedDuration::from_hours(1);

/// Whose reading an answer is: the CDR decides by the credential and the declared
/// purpose what a user may read, so an answer stands for the user, the session
/// and the purpose that read it, and for nobody else.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Reader {
    user: User,
    since: Option<i64>,
    purpose: Option<String>,
}

/// The user of a [`Reader`].
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum User {
    /// The holder of the access token with this SHA-256.
    Bearer([u8; 32]),
    /// The CDR account of this name.
    Account(String),
}

impl Reader {
    fn of(credential: &Credential) -> Self {
        Self {
            user: match &credential.signed_as {
                SignedAs::Bearer(token) => {
                    User::Bearer(Sha256::digest(token.expose().as_bytes()).into())
                }
                SignedAs::Basic { username, .. } => User::Account(username.clone()),
            },
            since: credential.since,
            purpose: credential.purpose.clone(),
        }
    }
}

/// An answer and the instant it stops standing.
#[derive(Clone)]
struct Until<T> {
    ends: Timestamp,
    answer: T,
}

/// A period whose commits a [`Reader`] counted.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Counted {
    reader: Reader,
    /// The instant after which a commit counts.
    from: Timestamp,
    /// The last instant at which one does.
    to: Timestamp,
}

/// The held answers, one set for every clone of a [`Cdr`].
#[derive(Clone, Default)]
pub(super) struct Standing {
    status: Arc<Mutex<Option<Until<PublicStatus>>>>,
    open: Arc<Mutex<BTreeMap<Reader, Until<Option<usize>>>>>,
    /// Until when the full status counts as switched off, which it is for everybody.
    off: Arc<Mutex<Option<Timestamp>>>,
    committed: Arc<Mutex<BTreeMap<Counted, Until<u64>>>>,
    reach: Arc<Mutex<BTreeMap<Reader, Until<Reach>>>>,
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
        if error
            .refused()
            .is_none_or(|status| status.is_server_error())
        {
            self.status
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
        }
    }
}

/// The current instant and the one an answer read now stops standing at,
/// `held` later.
fn span(held: SignedDuration) -> (Timestamp, Timestamp) {
    let now = laravel::now().timestamp();
    (now, now.saturating_add(held).unwrap_or(now))
}

impl Cdr {
    /// The CDR's public status document, at most [`HELD`] old.
    ///
    /// # Errors
    /// As [`Cdr::status`].
    pub async fn standing(&self) -> Result<PublicStatus, CdrError> {
        let (now, ends) = span(HELD);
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
        let (now, ends) = span(HELD);
        let off = *self
            .standing
            .off
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if off.is_some_and(|until| until > now) {
            return None;
        }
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
                if error.switched_off() {
                    *self
                        .standing
                        .off
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(ends);
                }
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

    /// What the user reaches, at most [`HELD`] old, `None` when it could not
    /// be read; the viewer then offers everything and the CDR's refusals are
    /// drawn. A failure is logged by its kind and status and never held.
    pub async fn known_reach(&self, credential: &Credential) -> Option<Reach> {
        let (now, ends) = span(HELD);
        let reader = Reader::of(credential);
        let held = self
            .standing
            .reach
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&reader)
            .filter(|held| held.ends > now)
            .cloned();
        if let Some(held) = held {
            return Some(held.answer);
        }
        let answer = match self.reach(credential).await {
            Ok(reach) => reach,
            Err(error) => {
                let failure = error.failure();
                tracing::debug!(kind = ?failure.kind, status = ?failure.status, "what the user reaches did not read");
                return None;
            }
        };
        let mut reaches = self
            .standing
            .reach
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        reaches.retain(|_, held| held.ends > now);
        reaches.insert(
            reader,
            Until {
                ends,
                answer: answer.clone(),
            },
        );
        Some(answer)
    }

    /// The composition versions committed after `from` and up to `to` that the
    /// user holding `credential` may read. Once `to` has passed, the count is at
    /// most [`HELD_DAY`] old; a failure is never held.
    ///
    /// # Errors
    /// As [`Cdr::count`].
    pub async fn committed(
        &self,
        credential: &Credential,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<u64, CdrError> {
        let (now, ends) = span(HELD_DAY);
        let period = Counted {
            reader: Reader::of(credential),
            from,
            to,
        };
        let held = self
            .standing
            .committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&period)
            .filter(|held| held.ends > now)
            .cloned();
        if let Some(held) = held {
            return Ok(held.answer);
        }
        let bounds = BTreeMap::from([("from", from.to_string()), ("to", to.to_string())]);
        let answer = self
            .count(credential, Scope::Population, COMMITTED, &bounds)
            .await?;
        if to <= now {
            let mut committed = self
                .standing
                .committed
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            committed.retain(|_, held| held.ends > now);
            committed.insert(period, Until { ends, answer });
        }
        Ok(answer)
    }
}
