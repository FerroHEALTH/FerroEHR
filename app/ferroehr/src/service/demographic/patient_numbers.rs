// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a patient is found by their number (#8881): the look at the start for
//! numbers without a row, and the `patient_numbers` health indicator.
//!
//! While numbers are missing, or closed until the Patient Identity Registry was asked,
//! a look-up by number is refused and never answers "nobody". An EHR id and a care
//! relationship find the record all the same, so the indicator reads `DEGRADED` and
//! never withdraws readiness. No specification governs it: our own design.

use std::sync::Arc;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

use crate::party_binding::store::lost::MissingNumbers;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// What to do about numbers without a row.
const REFILL: &str = "Stop every replica and run `ferroehr party-binding refill` once";

/// What the log and the indicator say of `missing` numbers.
fn told(missing: MissingNumbers) -> String {
    let why = match missing {
        MissingNumbers::Lost => {
            "the store misses numbers. A refill by a release up to v6.0.0-rc22 lost them, or \
             [authz.party_binding.patient] was changed before this release first started"
        }
        MissingNumbers::MappingChanged => {
            "[authz.party_binding.patient] was changed and the numbers are not written by it \
             yet. Nothing is lost"
        }
    };
    format!("patients are not found by their number: {why}. {REFILL}")
}

impl FerroEhrService {
    /// Looks whether the store misses patient numbers, and says so in the log. Until this
    /// process ends, each look-up by number is refused then; why it misses any.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer or a stored body does not
    /// read.
    pub async fn look_for_missing_numbers(&self) -> Result<Option<MissingNumbers>, StorageError> {
        let missing = self.grants.look_for_missing_numbers(&self.binding).await?;
        if let Some(missing) = missing {
            tracing::error!("{}", told(missing));
        }
        Ok(missing)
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
            if let Some(missing) = self.0.grants.missing_numbers() {
                return Outcome::degraded(told(missing));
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
         theirs; the server asks it and opens them by itself. It was asked about {stay} of them \
         that stay closed, which `ferroehr pmir list` shows under `closed_numbers`"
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
