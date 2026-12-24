// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient identity source answers, and the `patient_index`
//! health indicator that says so (#8336).
//!
//! Only a request that names a patient of another domain asks the source, so a
//! source that does not answer closes no record: the server starts, serves
//! every other request, and refuses that one ([`super::IndexError`]). What
//! cannot be right by waiting, such as a base URL that is no FHIR server or a
//! refused client, still refuses the start. No specification governs either:
//! our own design.

use std::sync::Arc;
use std::time::Duration;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};
use tokio::sync::watch::{self, Receiver, Sender};

use crate::error::ErrorChain;
use crate::service::ehr_index::ihe::{IdentitySourceError, IheIdentitySource};

/// How often the source is asked for its capabilities while the server runs.
const EVERY: Duration = Duration::from_secs(30);

/// What the last capabilities read said of the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// It answered as a FHIR server.
    Answers,
    /// No answer, or one a server gives while it cannot serve.
    Silent,
    /// It answered, and what it said does not pass by waiting.
    Refuses,
}

/// Asks the patient identity source for its capabilities and keeps what it
/// said for [`PatientIndexHealth`].
#[derive(Debug)]
pub struct SourceWatch {
    source: Arc<IheIdentitySource>,
    seen: Sender<Seen>,
}

impl SourceWatch {
    /// A watch over `source`, and the indicator that reports what it sees.
    #[must_use]
    pub fn new(source: Arc<IheIdentitySource>) -> (Self, PatientIndexHealth) {
        let (seen, read) = watch::channel(Seen::Silent);
        (Self { source, seen }, PatientIndexHealth { seen: read })
    }

    /// Asks once, and logs when the answer differs from the one before.
    ///
    /// # Errors
    /// [`IdentitySourceError`] when the source does not answer as a FHIR
    /// server; [`IdentitySourceError::may_pass`] tells an outage from a
    /// configuration that is wrong.
    pub async fn look(&self) -> Result<(), IdentitySourceError> {
        let answer = self.source.probe().await;
        let now = match &answer {
            Ok(()) => Seen::Answers,
            Err(error) if error.may_pass() => Seen::Silent,
            Err(_) => Seen::Refuses,
        };
        let changed = self.seen.send_if_modified(|seen| {
            let differs = *seen != now;
            *seen = now;
            differs
        });
        match &answer {
            Ok(()) if changed => tracing::info!("the patient identity source answers"),
            Err(error) if changed => tracing::warn!(
                error = %ErrorChain::new(error),
                "the patient identity source stopped answering: records stay open, and a \
                 request that names a patient of another domain is refused until it answers"
            ),
            _ => {}
        }
        answer
    }

    /// Asks every 30 seconds until the indicator is dropped.
    pub async fn run(self) {
        loop {
            tokio::select! {
                () = self.seen.closed() => return,
                () = tokio::time::sleep(EVERY) => {}
            }
            if let Err(error) = self.look().await {
                tracing::debug!(
                    error = %ErrorChain::new(&error),
                    "the patient identity source is asked again"
                );
            }
        }
    }
}

/// `patient_index`: whether the patient identity source answered its last
/// capabilities read.
///
/// `DEGRADED` while it did not. It never takes the instance out of rotation:
/// every instance asks the same source, and each still serves the records.
#[derive(Debug)]
pub struct PatientIndexHealth {
    seen: Receiver<Seen>,
}

impl HealthIndicator for PatientIndexHealth {
    fn name(&self) -> &'static str {
        "patient_index"
    }

    fn check(&self) -> Check<'_> {
        let seen = *self.seen.borrow();
        Box::pin(async move {
            match seen {
                Seen::Answers => Outcome::up(),
                Seen::Silent => Outcome::degraded(
                    "the patient identity source does not answer: a request that names a \
                     patient of another domain is refused, every other request is served",
                ),
                Seen::Refuses => Outcome::degraded(
                    "the patient identity source refuses this server or is no FHIR server: \
                     check [pixm.endpoint]; every request that needs no patient lookup is served",
                ),
            }
        })
    }
}
