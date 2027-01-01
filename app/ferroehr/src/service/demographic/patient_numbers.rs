// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a patient is found by their number (#8881): the look at the start for
//! numbers a refill by a release candidate up to 6.0.0-rc22 lost, and the
//! `patient_numbers` health indicator.
//!
//! While numbers are missing, or closed until the Patient Identity Registry was asked,
//! a look-up by number is refused and never answers "nobody". An EHR id and a care
//! relationship find the record all the same, so the indicator reads `DEGRADED` and
//! never withdraws readiness. No specification governs it: our own design.

use std::sync::Arc;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// What the log and the indicator say of a store that lost them.
const LOST: &str = "patients are not found by their number: an earlier release lost the numbers \
     in a refill. Stop every replica and run `ferroehr party-binding refill` once";

impl FerroEhrService {
    /// Looks whether the store lost patient numbers, and says so in the log. Until this
    /// process ends, each look-up by number is refused then; whether it lost any.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer or a stored body does not
    /// read.
    pub async fn look_for_lost_numbers(&self) -> Result<bool, StorageError> {
        let lost = self.grants.look_for_lost_numbers(&self.binding).await?;
        if lost {
            tracing::error!("{LOST}");
        }
        Ok(lost)
    }
}

/// `patient_numbers`, registered while the party mapping names a patient template.
#[derive(Debug)]
pub struct PatientNumbersHealth(Arc<FerroEhrService>);

impl PatientNumbersHealth {
    /// Constructs over `service`; `None` when its party mapping names no patient template.
    #[must_use]
    pub fn of(service: &Arc<FerroEhrService>) -> Option<Self> {
        service.binding.patient_identifier_path()?;
        Some(Self(Arc::clone(service)))
    }
}

impl HealthIndicator for PatientNumbersHealth {
    fn name(&self) -> &'static str {
        "patient_numbers"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            if self.0.grants.numbers_lost() {
                return Outcome::degraded(LOST);
            }
            match self.0.pmir_closed_count().await {
                Ok((closed, stay)) => judge(closed, stay),
                Err(error) => {
                    tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "health: the closed patient numbers could not be counted"
                    );
                    Outcome::degraded("the closed patient numbers could not be counted")
                }
            }
        })
    }
}

/// The outcome of `closed` `PERSON`s with closed numbers, of which `stay` stayed closed
/// after the Registry was asked.
fn judge(closed: i64, stay: i64) -> Outcome {
    if closed == 0 {
        return Outcome::up();
    }
    Outcome::degraded(format!(
        "{closed} patients are not found by their number until the patient index says that it is \
         theirs; it was asked about {stay} of them, which `ferroehr pmir list` shows under \
         `closed_numbers`"
    ))
}

#[cfg(test)]
mod tests {
    use super::judge;
    use ferrohealth_health::document::State;

    #[test]
    fn a_closed_number_degrades() {
        assert_eq!(judge(0, 0).state(), State::Up);
        assert_eq!(judge(3, 1).state(), State::Degraded);
    }
}
