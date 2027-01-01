// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient identifiers a refill by an earlier release candidate lost, written
//! back in the background after the start (#8881).
//!
//! The migration leaves the step open when a `PERSON` holds no row. Each replica
//! that finds it open derives the rows from the stored `PERSON`s; two at once
//! write the same rows. No openEHR spec governs the step: our own design.

use std::sync::Arc;
use std::time::Duration;

use sqlx::Connection as _;
use tokio::sync::watch;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::party_binding::store::lost;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;

/// How long a step that failed waits before it runs again.
const RETRY: Duration = Duration::from_secs(30);

impl FerroEhrService {
    /// Writes the patient identifiers the store lost back from the stored
    /// `PERSON`s, when its migration left the step open; returns how many
    /// `PERSON`s got theirs.
    ///
    /// Without a patient template in the mapping the step stays open. One that
    /// stops part way stays open too, and the next run goes on.
    ///
    /// # Errors
    /// [`StorageError`] when the party store does not answer or a stored body
    /// does not read.
    pub async fn restore_patient_identifiers(&self) -> Result<u64, StorageError> {
        let pool = &self.demographic_pool;
        if self.binding.patient_identifier_path().is_none()
            || !lost::open(&mut *acquire(pool).await?).await?
        {
            return Ok(0);
        }
        let mut restored = 0;
        let mut after = Uuid::nil();
        loop {
            let page = lost::page(&mut *acquire(pool).await?, &self.binding, after).await?;
            let Some(page) = page else {
                break;
            };
            self.copying_fences(async {
                for person in &page.lost {
                    let mut conn = acquire(pool).await?;
                    let mut tx = conn.begin().await?;
                    lost::restore(&mut tx, &self.binding, *person).await?;
                    // NOTE: our own design (#5762), an upgrade step that runs in the background.
                    tx.commit().await?;
                    restored += 1;
                }
                Ok::<_, StorageError>(())
            })
            .await?;
            after = page.last;
        }
        lost::close(&mut *acquire(pool).await?).await?;
        Ok(restored)
    }

    /// Runs [`Self::restore_patient_identifiers`] in the background until it
    /// succeeds; the receiver reads `true` from then on.
    #[must_use]
    pub fn spawn_patient_identifier_restore(self: &Arc<Self>) -> watch::Receiver<bool> {
        let (done, restored) = watch::channel(false);
        let service = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match service.restore_patient_identifiers().await {
                    Ok(persons) => {
                        if persons > 0 {
                            tracing::info!(
                                persons,
                                "wrote back the patient identifiers a refill of the party \
                                 binding had lost"
                            );
                        }
                        done.send_replace(true);
                        return;
                    }
                    Err(error) => tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "the patient identifiers a refill lost could not be written back; it is \
                         tried again"
                    ),
                }
                tokio::time::sleep(RETRY).await;
            }
        });
        restored
    }
}
