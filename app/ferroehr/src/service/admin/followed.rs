// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The restriction a record gets because a patient it can be of has one (#8840).
//!
//! What either patient had restricted (GDPR Art. 18, `docs/law/eu/gdpr/text.html`) may
//! stand in a record that opens for neither of them. It gets a row of its own in the
//! register, which names the one it follows and ends with it, or once the record turns
//! out to be somebody else's. A record its patient still has stays open for their care.
//! No openEHR spec governs it: our own design.

use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::admin::marks::RESTRICTION;
use crate::storage::{marks, record_doubt};
use crate::system_log::event::EventActionCode;

impl FerroEhrService {
    /// Gives each record the restrictions of the patients it can be of, or was found to be
    /// of, and each document those of the patient it was moved to, and ends the ones that follow nothing any more. Doing it twice changes nothing.
    ///
    /// # Errors
    /// `exception` for a failure of the store, and the refusal of an access record that
    /// cannot be written; what was done before stays done.
    pub(in crate::service) async fn follow_restrictions(&self) -> Result<(), ServiceError> {
        let (missing, ended) = {
            let mut conn = acquire(&self.pool).await?;
            (
                record_doubt::restrictions_to_follow(&mut conn).await?,
                record_doubt::restrictions_that_end(&mut conn).await?,
            )
        };
        for one in missing {
            let mut conn = self.recorded_conn(&self.pool).await?;
            let mut tx = conn.begin().await.map_err(ServiceError::Database)?;
            record_doubt::follow(&mut tx, &one).await?;
            let created = EventActionCode::Create;
            let record = self.mark_record(created, one.ehr_id, one.vo_id, RESTRICTION);
            self.commit_act_recorded(tx, vec![record]).await?;
        }
        for (ehr_id, ids, at) in ended {
            // NOTE: our own design (#8847), a record whose restriction cannot end keeps it,
            // which is the safe side, and holds up neither the feed nor another record.
            if let Err(error) = self.end_followed(ehr_id, &ids, at.to_jiff()).await {
                tracing::warn!(
                    %ehr_id,
                    error = %crate::error::ErrorChain::new(&error),
                    "a restriction that follows nothing any more could not be ended; it is tried \
                     again with the next look"
                );
            }
        }
        Ok(())
    }

    /// Ends the restrictions `ids` of `ehr_id` at `at`.
    async fn end_followed(
        &self,
        ehr_id: EhrId,
        ids: &[Uuid],
        at: jiff::Timestamp,
    ) -> Result<(), ServiceError> {
        let held = marks::restrictions(&self.pool, ehr_id).await?;
        for mut row in held.into_iter().filter(|row| ids.contains(&row.id)) {
            row.lifted_at = Some(at);
            self.put_restriction(row).await?;
        }
        Ok(())
    }
}
