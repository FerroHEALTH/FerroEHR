// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a message still states what holds at the Registry (#8392).
//!
//! PMIR 1.6.0 §2:3.93 orders the messages of one subscription and nothing beyond
//! it, and a message need not say when its change was decided. A copy from a second
//! subscription, one sent again or one an operator retries can so arrive after a
//! later change: a merge after its own undoing. Its arrival proves nothing, so a
//! message that would merge two identities, undo a merge or move an identifier is
//! worked in only as the Registry states those patients now (ITI-78, PDQm 3.2.0
//! §2:3.78.4.3). What it states otherwise is overtaken, and the present state takes
//! its place. A message may name the patient who gets an identifier and not the one
//! who had it, so that one is asked for too.
//!
//! What it says of the other identifiers of a `PERSON` nobody is tied to
//! ([`super::holders`]) comes with the answer.
//!
//! The Registry is asked after every earlier message is settled and before the
//! apply takes its lock, so no message waits to be received meanwhile. An answer
//! older than another apply about the same identities is not used. While the
//! Registry does not answer, the message waits with its splits in force. No
//! specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::PgConnection;

use super::holders::Holders;
use super::plan::Identity;
use super::read_back::ReadBackError;
use super::receive::Answer;
use super::subscribe::Subscription;
use super::{ChangeKind, FeedEvent, plan};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;

/// Whether the Registry's state `now` of a patient is another one than `told`
/// states.
///
/// The pseudonyms are left out: a Registry may send them in the feed alone.
fn overtakes(now: &FeedEvent, told: &FeedEvent) -> bool {
    if told.kind == ChangeKind::Delete
        || (now.active, &now.replaced_by) != (told.active, &told.replaced_by)
    {
        return true;
    }
    now.kind != ChangeKind::Merge
        && (now
            .identifiers
            .iter()
            .any(|i| !told.identifiers.contains(i))
            || told
                .identifiers
                .iter()
                .any(|i| !now.identifiers.contains(i)))
}

/// What the Registry states now in place of the changes it overtook.
#[derive(Debug, Default)]
struct Present {
    states: Vec<FeedEvent>,
    /// The survivors of merges that no longer stand as the message has them, whose
    /// announcement in it still names the pseudonyms of the merged.
    survivors: BTreeSet<String>,
}

impl Present {
    fn names(&self, pix: &str) -> bool {
        self.states.iter().any(|state| state.id == pix)
    }

    fn take(&mut self, states: Vec<FeedEvent>) {
        for state in states {
            if !self.names(&state.id) {
                self.states.push(state);
            }
        }
    }

    /// `told` with each overtaken change replaced where it stood, and what else
    /// those concern after them.
    fn in_place_of(self, told: &[FeedEvent]) -> Vec<FeedEvent> {
        let mut now: BTreeMap<String, FeedEvent> = self
            .states
            .iter()
            .map(|state| (state.id.clone(), state.clone()))
            .collect();
        let mut events = Vec::with_capacity(told.len());
        for event in told {
            if !self.names(&event.id) {
                let mut event = event.clone();
                if self.survivors.contains(&event.id) {
                    event.pseudonyms.clear();
                }
                events.push(event);
            } else if let Some(state) = now.remove(&event.id) {
                events.push(state);
            }
        }
        events.extend(
            self.states
                .into_iter()
                .filter(|state| now.contains_key(&state.id)),
        );
        events
    }
}

impl FerroEhrService {
    /// The changes to work in for a message that states `told` (`pmir_present`), with
    /// whose the other identifiers are of a `PERSON` they would tie somebody to; `None`
    /// when the Registry has no answer that settles one. With `each` it is asked about
    /// every patient `told` names.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    pub(super) async fn pmir_confirmed(
        &self,
        registry: &Subscription,
        told: &[FeedEvent],
        each: bool,
    ) -> Result<Option<(Vec<FeedEvent>, Holders)>, ReadBackError> {
        let mut conn = acquire(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let Some(events) = self.pmir_present(&mut conn, registry, told, each).await? else {
            return Ok(None);
        };
        let holders = self.pmir_holders(&mut conn, registry, &events).await?;
        Ok(holders.map(|holders| (events, holders)))
    }

    /// The changes of `told` that move nothing or still hold at `registry`, and the
    /// present state in place of every other; `None` when the Registry has no answer
    /// that settles one. With `each` a change that moves nothing is asked about too.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    async fn pmir_present(
        &self,
        conn: &mut PgConnection,
        registry: &Subscription,
        told: &[FeedEvent],
        each: bool,
    ) -> Result<Option<Vec<FeedEvent>>, ReadBackError> {
        let mut present = Present::default();
        for event in told {
            if event.kind == ChangeKind::Unanswered
                || event.id.is_empty()
                || present.names(&event.id)
            {
                continue;
            }
            let known = plan::identity(conn, &event.id).await?.unwrap_or_default();
            let moves = plan::moves(conn, &known, event).await?;
            if !moves && !each {
                continue;
            }
            let concerns = (&known, event, told);
            match self.now_of(conn, registry, concerns, &mut present).await {
                Ok(true) => {}
                Ok(false) => return Ok(None),
                // NOTE: our own design (#8872), what moves nothing was never waited for, so a Registry
                // that fails on it leaves this part to an operator and holds up no other.
                Err(ReadBackError::Registry(error)) if !moves => {
                    tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "the Registry did not answer about a patient of a message worked in again"
                    );
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        if present.states.is_empty() {
            return Ok(Some(told.to_vec()));
        }
        tracing::info!(
            changes = present.states.len(),
            "an ITI-93 message is worked in with what the Registry states now of patients it \
             tells otherwise or leaves out"
        );
        Ok(Some(present.in_place_of(told)))
    }

    /// Adds to `present` what the Registry states now in place of `event`, a change of `told`
    /// about a patient the store holds as `known`; `false` when it has no answer that
    /// settles it.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    async fn now_of(
        &self,
        conn: &mut PgConnection,
        registry: &Subscription,
        (known, event, told): (&Identity, &FeedEvent, &[FeedEvent]),
        present: &mut Present,
    ) -> Result<bool, ReadBackError> {
        let now = match self.read_patient(registry, &event.id).await? {
            Answer::Stands(now) => now,
            Answer::NotInUse => return self.out_of_use(registry, event).await,
            Answer::Unreadable => return Ok(false),
        };
        if !overtakes(&now, event) {
            if event.kind != ChangeKind::Merge {
                let stated = self.unnamed(conn, registry, known, event, told).await?;
                present.take(stated);
            }
            return Ok(true);
        }
        if event.kind == ChangeKind::Merge {
            present.survivors.extend(event.replaced_by.clone());
        }
        if plan::moves(conn, known, &now).await? {
            let Some(states) = self.concerned(conn, registry, known, now).await? else {
                return Ok(false);
            };
            present.take(states);
        } else {
            present.take(vec![now]);
        }
        Ok(true)
    }

    /// What the Registry states of each patient the message `told` leaves out whose
    /// `PERSON` carries an identifier `event` announces, for the store as `known`: who
    /// had it gives it up there or still has it. One without an answer is left out.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    async fn unnamed(
        &self,
        conn: &mut PgConnection,
        registry: &Subscription,
        known: &Identity,
        event: &FeedEvent,
        told: &[FeedEvent],
    ) -> Result<Vec<FeedEvent>, ReadBackError> {
        let names = |pix: &str| told.iter().any(|event| event.id == pix);
        let mut stated = Vec::new();
        for pix in plan::carriers(conn, known, &event.identifiers).await? {
            let mut line = Vec::new();
            if !names(&pix) && self.follow(registry, pix, &mut line).await? {
                stated.extend(line.into_iter().filter(|state| !names(&state.id)));
            }
        }
        Ok(stated)
    }

    /// Whether `told` agrees with an answer of the Registry that its patient is not
    /// in use.
    ///
    /// A Supplier may leave a merged patient out (PDQm 3.2.0 §2:3.78.4.3.3, Case 3),
    /// and answers one whose merge was undone, so a merge agrees while the survivor
    /// is answered.
    async fn out_of_use(
        &self,
        registry: &Subscription,
        told: &FeedEvent,
    ) -> Result<bool, ReadBackError> {
        match (told.kind, &told.replaced_by) {
            (ChangeKind::Delete, _) => Ok(true),
            (_, Some(survivor)) if told.active == Some(false) => Ok(matches!(
                self.read_patient(registry, survivor).await?,
                Answer::Stands(_)
            )),
            (_, None) => Ok(told.active == Some(false)),
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Present, overtakes};
    use crate::service::demographic::identity_feed::{ChangeKind, FeedEvent, Identifier};

    fn identifier(value: &str) -> Identifier {
        Identifier {
            system: "urn:oid:2.999.4.1".to_owned(),
            value: value.to_owned(),
        }
    }

    fn alone(id: &str, values: &[&str]) -> FeedEvent {
        FeedEvent {
            kind: ChangeKind::Update,
            identifiers: values.iter().map(|value| identifier(value)).collect(),
            active: Some(true),
            ..FeedEvent::unanswered(id.to_owned())
        }
    }

    fn merged(id: &str, survivor: &str) -> FeedEvent {
        FeedEvent {
            kind: ChangeKind::Merge,
            active: Some(false),
            replaced_by: Some(survivor.to_owned()),
            ..FeedEvent::unanswered(id.to_owned())
        }
    }

    #[test]
    fn a_state_overtakes_what_it_contradicts() {
        for (now, told, overtaken) in [
            (alone("a", &["1"]), merged("a", "b"), true),
            (merged("a", "b"), alone("a", &["1"]), true),
            (merged("a", "c"), merged("a", "b"), true),
            (merged("a", "b"), merged("a", "b"), false),
            (alone("a", &["1", "2"]), alone("a", &["2", "1"]), false),
            (alone("a", &["1"]), alone("a", &["1", "2"]), true),
            (alone("a", &["1", "2"]), alone("a", &["1"]), true),
        ] {
            assert_eq!(overtakes(&now, &told), overtaken, "{now:?} {told:?}");
        }
        let deleted = FeedEvent {
            kind: ChangeKind::Delete,
            ..alone("a", &[])
        };
        assert!(overtakes(&alone("a", &[]), &deleted), "it is in use again");
    }

    #[test]
    fn a_survivor_of_an_overtaken_merge_brings_no_pseudonym_of_the_merged() {
        let survivor = FeedEvent {
            pseudonyms: vec![identifier("of-a"), identifier("of-b")],
            ..alone("b", &[])
        };
        let mut present = Present::default();
        present.survivors.insert("b".to_owned());
        present.take(vec![alone("a", &["1"]), alone("c", &["3"])]);
        assert_eq!(
            present.in_place_of(&[merged("a", "b"), survivor]),
            [alone("a", &["1"]), alone("b", &[]), alone("c", &["3"])]
        );
    }
}
