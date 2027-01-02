// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether what the applier is about to join waits for an administrator.

use sqlx::PgConnection;
use uuid::Uuid;

use super::super::super::{Refusal, waiting};
use super::super::ApplyError;
use super::Work;
use crate::ids::VoId;
use crate::party_binding::derive::Facts;
use crate::party_binding::joined;
use crate::storage::version_repo::commit::advisory_lock;
use crate::versioning::Kind;

impl Work<'_> {
    /// Whether the merge of the first of `pair` into the second, each with their `PERSON`,
    /// waits for an administrator: one of the two has a sign-in or a representation, and
    /// nobody approved it. Both are bound to their own `PERSON` then, and nothing moves.
    /// One that waits already goes on waiting, approved or not, while either is a policy
    /// party: into the survivor the Registry states by now, with the numbers kept back for it.
    ///
    /// # Errors
    /// [`Refusal::ApprovalOutdated`] when it was approved as it no longer is.
    pub(super) async fn merge_waits(
        &mut self,
        tx: &mut PgConnection,
        pair: [(&str, Uuid); 2],
    ) -> Result<bool, ApplyError> {
        let [merged, survivor] = pair;
        let persons = [merged.1, survivor.1];
        if self.is_policy_party(tx, merged.1).await? || self.is_policy_party(tx, survivor.1).await?
        {
            // NOTE: our own design (#8970), a policy party in the way decides no merge.
            let waits = waiting::survivor_of(tx, merged.0).await?.is_some();
            if waits {
                let message_id = &self.message.message_id;
                waiting::keep_merge(tx, message_id, merged, survivor).await?;
            }
            return Ok(waits);
        }
        if self
            .approved
            .as_ref()
            .is_some_and(|wait| wait.is_merge(merged, survivor))
            || !self.opens_to_somebody(tx, &persons).await?
        {
            return Ok(false);
        }
        if self.outdated {
            return Err(ApplyError::Refused(Refusal::ApprovalOutdated));
        }
        for (pix, person) in pair {
            Self::bind(tx, pix, Some(person), None).await?;
        }
        waiting::keep_merge(tx, &self.message.message_id, merged, survivor).await?;
        tracing::warn!(
            "a merge of the patient identity feed waits for an administrator, since a PERSON of it \
             has a sign-in or a representation: see `ferroehr pmir list`"
        );
        Ok(true)
    }

    /// Whether somebody signs in as one of `persons` or represents one, by now or with a key
    /// that is stored and not in use yet. Each is held until the message is applied, so a
    /// sign-in or a representation given meanwhile is seen here or waits and sees the merge.
    pub(super) async fn opens_to_somebody(
        &mut self,
        tx: &mut PgConnection,
        persons: &[Uuid],
    ) -> Result<bool, ApplyError> {
        // The locks a commit takes, in its order: that of each object, and its head.
        let mut held = persons.to_vec();
        held.sort_unstable();
        for person in held {
            advisory_lock(tx, VoId(person)).await?;
        }
        sqlx::query("SELECT FROM vo_head WHERE vo_id = ANY ($1) ORDER BY vo_id FOR NO KEY UPDATE")
            .bind(persons)
            .execute(&mut *tx)
            .await?;
        if waiting::is_protected(tx, persons).await? {
            return Ok(true);
        }
        let mapping = &{ self.service }.binding;
        for person in persons {
            if let Some(held) = self.person(*person).await? {
                let facts = Facts::of(Kind::Person, &held.body, mapping);
                if !joined::keys(mapping, &facts).is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
