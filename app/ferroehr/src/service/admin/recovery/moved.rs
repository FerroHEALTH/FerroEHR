// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a replay does for the documents a line of the journal says were moved out of an EHR.
//!
//! A backup from before the move has them in it again. The replay notes them, so the record
//! is in doubt before it is served, and moves nothing (#8908). No specification governs a
//! move or a restore: our own design.

use uuid::Uuid;

use super::journal::REPLAY;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::operator::Act;
use crate::storage::moved_back;
use crate::system_log::event::{EventActionCode, ObjectClass};
use crate::versioning::committer::CommitterIdentity;
use crate::withdrawals::access::{MovedOut, State};
use crate::withdrawals::restore::Owed;

/// What a person does about a record a moved document stands in again.
pub(super) const BACK: &str = "documents that were moved out of this record stand in it again: \
     `ferroehr pmir list` names them once this plan is applied, with where each had gone. A person \
     decides on each: one of an undone merge with `ferroehr pmir decide`, any other with \
     `ferroehr pmir sort-record`, or deletes it";

impl FerroEhrService {
    /// The documents the line of `act` says were moved out of its EHR that stand in it and
    /// that nothing notes yet.
    pub(super) async fn came_back(&self, act: &Owed) -> Result<Vec<Uuid>, ServiceError> {
        let back = self.moved_and_back(act).await?;
        Ok(back.iter().map(|one| one.document).collect())
    }

    /// The documents of [`Self::came_back`], each with where it had gone.
    async fn moved_and_back<'a>(&self, act: &'a Owed) -> Result<Vec<&'a MovedOut>, ServiceError> {
        let State::Ehr(line) = &act.sealed.state else {
            return Ok(Vec::new());
        };
        if line.moved.is_empty() {
            return Ok(Vec::new());
        }
        let moved: Vec<Uuid> = line.moved.iter().map(|one| one.document).collect();
        let mut conn = acquire(&self.pool).await?;
        let of = (act.id, EhrId(act.sealed.object));
        let back = moved_back::unnoted(&mut conn, of, &moved).await?;
        Ok(line
            .moved
            .iter()
            .filter(|one| back.contains(&one.document))
            .collect())
    }

    /// Notes the documents of [`Self::came_back`], as `operator`, and returns whether there
    /// was one.
    pub(super) async fn note_what_came_back(
        &self,
        operator: &CommitterIdentity,
        act: &Owed,
    ) -> Result<bool, ServiceError> {
        let back = self.moved_and_back(act).await?;
        if back.is_empty() {
            return Ok(false);
        }
        let recorded = Act {
            operation: REPLAY,
            action: EventActionCode::Update,
            object: ObjectClass::ApplicationActivity,
            object_id: Some(format!("moved-back:{}", act.id)),
        };
        let noting = async {
            let mut conn = acquire(&self.pool).await?;
            // NOTE: our own design (#5762), the replay is recorded as the act of its operator.
            moved_back::note(&mut conn, (act.id, EhrId(act.sealed.object)), &back).await?;
            Ok::<_, ServiceError>(())
        };
        self.operate(operator.clone(), recorded, noting).await?;
        Ok(true)
    }
}
