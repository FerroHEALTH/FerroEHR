// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How an apply keeps two patients apart: the undoing of a merge, and the order a
//! message is worked in.
//!
//! A message states its patients together, so the order of its changes says
//! nothing: what it takes apart is taken apart first, and what it merges into a
//! patient is merged before that patient is announced. No specification governs
//! these rules: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use sqlx::PgConnection;

use super::super::super::body::{SubjectRef, declares, named};
use super::super::super::{ChangeKind, FeedEvent, Refusal, owner};
use super::super::super::{plan, question, waiting};
use super::super::ApplyError;
use super::Work;

impl Work<'_> {
    /// Works in every change of the message: what it undoes first, and whom it deletes
    /// last, so the `PERSON` of a deleted patient is nobody's to none of the others.
    ///
    /// `told` is the message as it was received: the Registry's present state, which takes
    /// the place of a change, may name no pseudonym.
    ///
    /// # Errors
    /// [`Refusal::ApprovalOutdated`] when what it approves waits no more, and those of
    /// [`Self::unmerge`], [`Self::event`] and [`Self::keep_claims`].
    pub(in super::super) async fn work_in(
        &mut self,
        tx: &mut PgConnection,
        told: &[FeedEvent],
    ) -> Result<(), ApplyError> {
        if let Some((id, digest)) = &self.message.approves {
            // NOTE: our own design (#8879), what was approved waits no more, as when a person took their
            // answer back: the approval is refused and nothing of it is written.
            let Some(wait) = waiting::by_id(tx, *id).await? else {
                return Err(ApplyError::Refused(Refusal::ApprovalOutdated));
            };
            self.outdated = self.service.pmir_shown(tx, &wait).await?.digest != *digest;
            self.approved = (!self.outdated).then_some(wait);
        }
        self.held = question::hold(tx, told).await?;
        self.give_up(tx).await?;
        self.undoings(tx).await?;
        // NOTE: our own design (#8865), the merge records where a pseudonym came from, and the word held
        // says whose it is, which may be newer; it can be judged once the two stand apart.
        if self.undid {
            self.give_up(tx).await?;
        }
        let events = &{ self.message }.events;
        let (deleted, others): (Vec<&FeedEvent>, Vec<&FeedEvent>) = events
            .iter()
            .partition(|event| event.kind == ChangeKind::Delete);
        for event in others.into_iter().chain(deleted) {
            self.event(tx, event).await?;
        }
        self.keep_claims(tx).await
    }

    /// Undoes every merge the message states undone, before any of its patients is
    /// announced.
    ///
    /// # Errors
    /// Those of [`Self::unmerge`].
    async fn undoings(&mut self, tx: &mut PgConnection) -> Result<(), ApplyError> {
        let events = &{ self.message }.events;
        for event in events {
            let undoes = event.stands_alone()
                && !events
                    .iter()
                    .any(|other| other.id == event.id && other.kind == ChangeKind::Merge);
            if undoes
                && plan::identity(tx, &event.id)
                    .await?
                    .is_some_and(|known| known.merged_into.is_some())
            {
                self.unmerge(tx, &event.id).await?;
            }
            // NOTE: our own design (#8867), a merge that waits moved nothing, so its undoing takes it
            // off the list and no more. One into another survivor takes its place (Self::merge).
            if undoes || event.kind == ChangeKind::Delete {
                waiting::end_merge(tx, &event.id).await?;
            }
        }
        Ok(())
    }

    /// Merges into the patient `event` announces whom the message merges into them,
    /// so the `PERSON` of the merged one counts as theirs. One merged already stays.
    ///
    /// # Errors
    /// Those of [`Self::merge`].
    pub(super) async fn merges_into(
        &mut self,
        tx: &mut PgConnection,
        event: &FeedEvent,
    ) -> Result<(), ApplyError> {
        if event.kind == ChangeKind::Delete {
            return Ok(());
        }
        let events = &{ self.message }.events;
        for merge in events {
            if merge.kind == ChangeKind::Merge
                && merge.replaced_by.as_ref() == Some(&event.id)
                && self.announcement(&merge.id).is_none()
            {
                self.merge(tx, merge).await?;
            }
        }
        Ok(())
    }

    /// The unmerge of `pix`: the record subjects its standing merge moved go
    /// back to its `PERSON` from wherever later merges took them, and it stands
    /// unmerged. A subject that merges into `pix` brought stays with it. A
    /// survivor that had no `PERSON` but that of `pix` has none again. Where the
    /// `PERSON` of `pix` was erased, the subjects go from there for nobody (#8686).
    ///
    /// # Errors
    /// [`Refusal::MergedStateMissing`] when no merge of it stands, and
    /// [`Refusal::NoHolder`] as [`Self::rehome`] gives it, but for a subject a
    /// reverted merge brought and no `PERSON` on the way holds any more, and when
    /// `pix` has no `PERSON` for the record of a patient still merged into it; those
    /// of [`Self::hand_back`].
    pub(super) async fn unmerge(
        &mut self,
        tx: &mut PgConnection,
        pix: &str,
    ) -> Result<(), ApplyError> {
        let Some(merge) = plan::standing_merge(tx, pix).await? else {
            return Err(ApplyError::Refused(Refusal::MergedStateMissing));
        };
        if merge.merged_person.is_none() {
            if !plan::passed_on(tx, pix).await?.is_empty() {
                return Err(ApplyError::Refused(Refusal::NoHolder));
            }
            let line = Self::line(tx, &merge.survivor_pix).await?;
            self.freed.insert(pix.to_owned(), line);
            if plan::identity(tx, pix)
                .await?
                .is_some_and(|known| known.erased)
            {
                self.let_go(tx, &merge).await?;
            }
        }
        if let Some(to) = merge.merged_person {
            let trail = plan::trail(tx, &merge).await?;
            let brought = plan::moved_into(tx, pix).await?;
            let returned: Vec<SubjectRef> = trail.homes.values().flatten().cloned().collect();
            for (from, subjects) in trail.homes {
                let needed: Vec<SubjectRef> = subjects
                    .iter()
                    .filter(|s| named(&brought.standing, s) || !named(&brought.reverted, s))
                    .cloned()
                    .collect();
                self.may_move([from, to], &subjects);
                self.rehome(from, to, &subjects, &needed).await?;
                let theirs: Vec<SubjectRef> = subjects
                    .into_iter()
                    .filter(|subject| named(&brought.standing, subject))
                    .collect();
                self.withhold(tx, (from, to), &theirs).await?;
            }
            for onward in trail.onward {
                let left: Vec<SubjectRef> = onward
                    .subjects
                    .into_iter()
                    .filter(|subject| !named(&returned, subject))
                    .collect();
                sqlx::query("UPDATE pmir_merge SET subjects = $2 WHERE id = $1")
                    .bind(onward.id)
                    .bind(sqlx::types::Json(left))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        if let Some(lent) = owner::lent(tx, &merge).await?
            && !lent.to.is_empty()
        {
            self.hand_back(tx, pix, &lent).await?;
        }
        sqlx::query("UPDATE pmir_merge SET reverted_by = $2 WHERE id = $1")
            .bind(merge.id)
            .bind(&self.message.message_id)
            .execute(&mut *tx)
            .await?;
        self.undid = true;
        sqlx::query(
            "UPDATE pmir_identity SET merged_into = NULL, updated_at = now() WHERE pix_id = $1",
        )
        .bind(pix)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }

    /// Takes the record subjects `merge` moved, whose `PERSON` was erased since, off
    /// whoever holds them, and out of every merge that names them.
    async fn let_go(
        &mut self,
        tx: &mut PgConnection,
        merge: &plan::StandingMerge,
    ) -> Result<(), ApplyError> {
        let trail = plan::trail(tx, merge).await?;
        for (from, subjects) in &trail.homes {
            self.may_move([*from, *from], subjects);
            self.take_off(*from, subjects).await?;
        }
        for moved in std::iter::once(merge).chain(&trail.onward) {
            let left: Vec<&SubjectRef> = moved
                .subjects
                .iter()
                .filter(|subject| !named(&merge.subjects, subject))
                .collect();
            sqlx::query("UPDATE pmir_merge SET subjects = $2 WHERE id = $1")
                .bind(moved.id)
                .bind(sqlx::types::Json(left))
                .execute(&mut *tx)
                .await?;
        }
        Ok(())
    }

    /// Leaves the `PERSON` `lent` to the identity `pix` alone: each survivor that
    /// was bound to it by the merge is bound to none, and the undoing of a later merge
    /// of one gives nothing back to it.
    ///
    /// # Errors
    /// [`Refusal::NoHolder`] when it declares a record subject another merge
    /// brought to a survivor, who then has no `PERSON` to hold it, and
    /// [`Refusal::PseudonymHeld`] when it declares a pseudonym the message does not
    /// state for `pix`.
    async fn hand_back(
        &mut self,
        tx: &mut PgConnection,
        pix: &str,
        lent: &owner::Lent,
    ) -> Result<(), ApplyError> {
        let kept = self.person(lent.person).await?.is_some_and(|person| {
            lent.brought
                .iter()
                .any(|subject| declares(&person.body, std::slice::from_ref(subject)))
        });
        if kept {
            return Err(ApplyError::Refused(Refusal::NoHolder));
        }
        if let Some(event) = self
            .announcement(pix)
            .filter(|event| !event.pseudonyms.is_empty())
            .cloned()
        {
            self.unclaimed(lent.person, &event, &[]).await?;
        }
        sqlx::query(
            "UPDATE pmir_identity SET person_id = NULL, updated_at = now() \
             WHERE pix_id = ANY($1) AND person_id = $2",
        )
        .bind(&lent.to)
        .bind(lent.person)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE pmir_merge SET merged_person = NULL \
             WHERE merged_pix = ANY($1) AND merged_person = $2 AND reverted_by IS NULL",
        )
        .bind(&lent.to)
        .bind(lent.person)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }
}
