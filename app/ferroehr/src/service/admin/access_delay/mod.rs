// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHDS Art. 3(3) delay of the person's own access: the professional's
//! hold and release, the register, and the expiry records under the policy
//! of [`crate::policy_register::access_delay`].
//!
//! Regulation (EU) 2025/327 Art. 3(1) gives a person access to their data
//! "immediately after" it is registered, and Art. 3(3) lets a Member State
//! delay that access "for a limited period of time until a health
//! professional is able to properly communicate and explain to the natural
//! persons concerned information that can have a significant impact on their
//! health" (`docs/law/eu/ehds/text.html`; recital 10 gives the diagnosis of an
//! incurable disease as the example). The software part is a hold on one
//! composition that a patient-context read treats as absent until a
//! professional releases it or its limit passes; which data a Member State
//! delays, and for how long, is the deployer's configuration. Setting,
//! releasing and expiring a hold are each an access record. No openEHR spec
//! governs any of it: our own design/extension.

use std::sync::Arc;
use std::time::Duration;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::policy_register::access_delay::AccessDelayPolicy;
use crate::service::FerroEhrService;
use crate::service::admin::marks::{self, no_such_object};
use crate::service::demographic::identity_feed::undone;
use crate::storage::access_delay;
use crate::storage::marked_after_move::{Copied, DocumentMark, lock_records, marked};
use crate::system_log::event::{AuditEvent, EventActionCode};
#[cfg(feature = "fhir")]
use crate::system_log::store::TrailReader;
use crate::versioning::Kind;

/// The register name a hold and its release carry in the access record.
const REGISTER: &str = "access-delay";
/// The register name the expiry of a hold carries in the access record.
const EXPIRY: &str = "access-delay-expiry";
/// The registers whose record of an act on one document names the document as
/// `<register>:<vo>`, which would tell the person that it exists.
const NAMING: [&str; 5] = [
    REGISTER,
    EXPIRY,
    marks::RESTRICTION,
    marks::RETENTION_HOLD,
    undone::REGISTER,
];

impl FerroEhrService {
    /// Whether the access-delay register in force enables the EHDS Art. 3(3)
    /// delay.
    #[must_use]
    pub fn access_delay_enabled(&self) -> bool {
        self.registers.access_delay().policy.is_some()
    }

    /// The access-delay register's policy in force, when the delay is on.
    fn access_delay_policy(&self) -> Option<Arc<AccessDelayPolicy>> {
        self.registers.access_delay().policy.clone()
    }

    /// How many hours the register lets a hold last; `None` while the delay is off.
    pub(in crate::service) fn access_delay_hours(&self) -> Option<i32> {
        self.access_delay_policy().map(|policy| policy.hours())
    }

    /// Hold one composition from the person's own access until `until`, or for
    /// the configured limit, on a health professional's act, whose reason is
    /// `note`.
    ///
    /// The limit counts from the first hold of the composition's latest version,
    /// so a repeated hold does not outlast it. The copy of a document that
    /// was moved is held until the same time, and it answers where that is (#8907). Only who
    /// may read the copy is told where.
    ///
    /// # Errors
    /// - `precondition_violation` (`400`) — the delay is not enabled, an id or
    ///   `until` is malformed, no reason is stated, the limit has passed, `until`
    ///   is not after now or past the limit, or the object is not a COMPOSITION.
    /// - `ehr_id_does_not_exist` / `versioned_object_does_not_exist` (`404`) —
    ///   the EHR is unknown, or the object is not in it.
    /// - `exception` — a database fault (rolled back); `service_overloaded`
    ///   when the access record cannot be written.
    pub async fn delay_person_access(
        &self,
        ehr_id: EhrId,
        vo_id: VoId,
        until: Option<&str>,
        note: Option<&str>,
    ) -> Result<Option<Copied>, ServiceError> {
        // NOTE: EHDS Art. 3(3) is a Member State option; with the access-delay register
        // off, Art. 3(1) immediate access holds and no hold may be placed.
        let Some(policy) = self.access_delay_policy() else {
            return Err(ServiceError::precondition(
                "the access-delay register is off on this server: EHDS Art. 3(3) delays the \
                 person's access only where a Member State rule provides for it",
            ));
        };
        let until = until
            .map(|raw| {
                raw.parse::<jiff::Timestamp>().map_err(|e| {
                    ServiceError::precondition(format!(
                        "`until` {raw:?} is not an RFC 3339 instant: {e}"
                    ))
                })
            })
            .transpose()?;
        self.check_mark_target(ehr_id, Some(vo_id)).await?;
        // NOTE: EHDS Art. 3(3) and GDPR Art. 23, a delay restricts a right and rests on a ground
        // for each document. That the ground is stated in `note` is our own design.
        if note.is_none_or(|note| note.trim().is_empty()) {
            return Err(ServiceError::precondition(
                "a hold states its reason in `note`: EHDS Art. 3(3) delays the person's access \
                 only until a health professional is able to explain the data",
            ));
        }
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(ServiceError::Database)?;
        lock_records(&mut tx, vo_id).await?;
        let held = access_delay::hold(&mut tx, (ehr_id, vo_id), until, policy.hours(), note)
            .await
            .map_err(ServiceError::Storage)?;
        if held.is_none() {
            return Err(ServiceError::precondition(format!(
                "nothing was held: {vo_id} is not a COMPOSITION, or `until` is not after now \
                 and within the access-delay register's max_delay ({}h) of the first hold of its \
                 latest version, which a repeated hold does not extend (EHDS Art. 3(3): a limited \
                 period)",
                policy.hours()
            )));
        }
        let copied = marked(
            &mut tx,
            vo_id,
            DocumentMark::AccessDelay(Some(policy.hours())),
        )
        .await?;
        let records = self.hold_entries(EventActionCode::Create, (ehr_id, vo_id), copied.as_ref());
        self.commit_act_recorded(tx, records).await?;
        Ok(copied)
    }

    /// Release every hold of one composition still in force, so the person
    /// reads it: the health professional's act once the data has been
    /// explained (EHDS Art. 3(3)). Releasing nothing succeeds.
    ///
    /// # Errors
    /// The [`Self::delay_person_access`] rejections for the ids, an object
    /// that is no COMPOSITION answered as one that does not exist, and the
    /// same database and access-record faults.
    pub async fn release_person_access(
        &self,
        ehr_id: EhrId,
        vo_id: VoId,
    ) -> Result<(), ServiceError> {
        let kind = self.check_mark_target(ehr_id, Some(vo_id)).await?;
        if kind.as_deref() != Some(Kind::Composition.as_str()) {
            return Err(no_such_object(ehr_id, vo_id));
        }
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(ServiceError::Database)?;
        access_delay::release(&mut tx, vo_id)
            .await
            .map_err(ServiceError::Storage)?;
        let mut record = self.mark_record(EventActionCode::Delete, ehr_id, Some(vo_id), REGISTER);
        crate::system_log::stamp_origin(&mut record);
        self.commit_act_recorded(tx, vec![record]).await?;
        Ok(())
    }

    /// Puts back `row`, a hold a restored store lost, or the release of one it has in
    /// force, also where the register is off by now.
    ///
    /// # Errors
    /// As [`Self::release_person_access`] for the ids and the faults.
    pub(in crate::service) async fn put_person_hold(
        &self,
        row: &access_delay::AccessDelayRow,
    ) -> Result<(), ServiceError> {
        self.check_mark_target(row.ehr_id, Some(row.vo_id)).await?;
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(ServiceError::Database)?;
        lock_records(&mut tx, row.vo_id).await?;
        access_delay::put(&mut tx, row)
            .await
            .map_err(ServiceError::Storage)?;
        let copied = match row.released_at {
            None => {
                let hours = self.access_delay_hours();
                marked(&mut tx, row.vo_id, DocumentMark::AccessDelay(hours)).await?
            }
            Some(_) => None,
        };
        let action = if row.released_at.is_some() {
            EventActionCode::Delete
        } else {
            EventActionCode::Create
        };
        let records = self.hold_entries(action, (row.ehr_id, row.vo_id), copied.as_ref());
        self.commit_act_recorded(tx, records).await?;
        Ok(())
    }

    /// The access records of an act on the hold of `held`: one in its record, and one in the
    /// record of its copy when the hold was placed there as well (#8907).
    fn hold_entries(
        &self,
        action: EventActionCode,
        held: (EhrId, VoId),
        copied: Option<&Copied>,
    ) -> Vec<AuditEvent> {
        let copy = copied.filter(|copied| copied.held);
        std::iter::once(held)
            .chain(copy.map(|copied| (copied.ehr_id, copied.vo_id)))
            .map(|held| self.hold_record(action, held))
            .collect()
    }

    /// The access record of an act on the hold of one document.
    pub(in crate::service) fn hold_record(
        &self,
        action: EventActionCode,
        (ehr_id, vo_id): (EhrId, VoId),
    ) -> AuditEvent {
        let mut record = self.mark_record(action, ehr_id, Some(vo_id), REGISTER);
        crate::system_log::stamp_origin(&mut record);
        record
    }

    /// The access-delay register of one EHR, newest hold first.
    ///
    /// # Errors
    /// - `ehr_id_does_not_exist` (`404`) — the EHR is unknown.
    /// - `exception` — a database fault.
    pub async fn access_delay_register(
        &self,
        ehr_id: EhrId,
    ) -> Result<Vec<access_delay::AccessDelayRow>, ServiceError> {
        self.check_mark_target(ehr_id, None).await?;
        self.emit_mark_access(EventActionCode::Read, ehr_id, None, REGISTER)
            .await?;
        access_delay::register(&self.pool, ehr_id)
            .await
            .map_err(ServiceError::Storage)
    }

    /// Whether the versioned object `vo_id` is withheld from the person now;
    /// `false` for an unknown object.
    ///
    /// # Errors
    /// `exception` — a database fault.
    pub async fn is_object_withheld(&self, vo_id: VoId) -> Result<bool, ServiceError> {
        let mut conn = acquire(&self.pool).await?;
        access_delay::is_withheld(&mut conn, vo_id)
            .await
            .map_err(ServiceError::Storage)
    }

    /// Write the access record of every hold whose limit passed unreleased,
    /// once each; returns how many were recorded.
    ///
    /// The hold stops withholding at its limit whether or not this runs: the
    /// reads compare the limit with the clock. This is only the record.
    ///
    /// # Errors
    /// `exception` — a database fault; `service_overloaded` when an access
    /// record cannot be written, and then no
    /// expiry is marked recorded.
    pub async fn record_access_delay_expiries(&self) -> Result<usize, ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(ServiceError::Database)?;
        let expired = access_delay::take_expired(&mut tx)
            .await
            .map_err(ServiceError::Storage)?;
        let records = expired
            .iter()
            .map(|hold| {
                self.mark_record(
                    EventActionCode::Delete,
                    hold.ehr_id,
                    Some(hold.vo_id),
                    EXPIRY,
                )
            })
            .collect();
        self.commit_act_recorded(tx, records).await?;
        Ok(expired.len())
    }

    /// The ITI-81 retrieval of one person's own access trail (EHDS Art. 9):
    /// a record about a composition held from them (Art. 3(3)) is left out
    /// until the hold is released or expires, and then served with its
    /// original time. Where the deployment may hold data so, no record shows what
    /// sums up the objects of an access or names its query.
    ///
    /// # Errors
    /// `precondition_violation` when no local store is wired, or `exception`
    /// when a store query fails.
    #[cfg(feature = "fhir")]
    pub async fn person_audit_event_search(
        &self,
        filter: &crate::system_log::store::AuditSearchFilter,
    ) -> Result<crate::system_log::store::AuditPage, ServiceError> {
        let Some(audit_store) = &self.audit_store else {
            return self.audit_event_search(filter).await;
        };
        let fault = |error| ServiceError::internal(crate::system_log::SEARCH_FAULT, error);
        let ehrs = audit_store.ehrs_of(filter).await.map_err(fault)?;
        let now = jiff::Timestamp::now();
        // NOTE: EHDS Art. 3(3), decided by the register and never by a hold, whose begin and end a
        // change of what the person is shown would tell.
        let served = if self.access_delay_enabled() {
            crate::system_log::withheld::of_delayed_person(filter)
        } else {
            Some(crate::system_log::store::AuditSearchFilter {
                reader: TrailReader::Person,
                ..filter.clone()
            })
        };
        let Some(filter) = &served else {
            return Ok(crate::system_log::store::AuditPage::empty(filter));
        };
        match self.person_holds(&ehrs, now).await? {
            Some(holds) => audit_store.search_for_person(filter, &holds, now).await,
            None => audit_store.search(filter).await,
        }
        .map_err(fault)
    }

    /// The register of the holds on the EHRs `ehrs`, replayed oldest first,
    /// or `None` when none of them is in force at `now` or the access-delay
    /// register is off, so nothing is withheld from the person's trail.
    pub(crate) async fn person_holds(
        &self,
        ehrs: &[String],
        now: jiff::Timestamp,
    ) -> Result<Option<ehds_logging::withheld::Holds>, ServiceError> {
        // NOTE: EHDS Art. 3(1), with the register off the person reads every document, so its
        // records are theirs to read too.
        if !self.access_delay_enabled() {
            return Ok(None);
        }
        // NOTE: an audit record names its EHR as text, and one that is no UUID names no EHR
        // of this store, so it is absent from the register, never an error.
        let ids: Vec<uuid::Uuid> = ehrs
            .iter()
            .filter_map(|ehr| uuid::Uuid::parse_str(ehr).ok())
            .collect();
        let rows = access_delay::holds_of(&self.pool, &ids, now)
            .await
            .map_err(ServiceError::Storage)?;
        if !rows
            .iter()
            .any(|(row, _)| row.released_at.is_none() && row.withheld_until > now)
        {
            return Ok(None);
        }
        let mut holds = ehds_logging::withheld::Holds::default();
        for (row, _) in &rows {
            // NOTE: EHDS Art. 3(3), the record of an act on the document tells the person that it
            // exists, as the hold's own does, so each is held with the document.
            let acts = NAMING.map(|register| format!("{register}:{}", row.vo_id));
            for key in [row.vo_id.to_string()].into_iter().chain(acts) {
                holds.hold(key.as_str(), row.withheld_until);
                if let Some(released) = row.released_at {
                    holds
                        .release(&key, released)
                        .map_err(|e| ServiceError::internal("replay the access delays", e))?;
                }
            }
        }
        // NOTE: EHDS Art. 3(3), a CONTRIBUTION is held while all of its documents are, as in a read
        // of it. The rows name it for a hold in force alone.
        for (row, contributions) in &rows {
            for contribution in contributions {
                holds.hold(contribution.to_string(), row.withheld_until);
            }
        }
        Ok(Some(holds))
    }

    /// Record the expiries every `every` in a detached task that ends with the
    /// runtime; the access-delay register may turn the delay on at any time,
    /// and a hold placed while it was on still expires after it is off.
    pub fn spawn_access_delay_expiries(self: &Arc<Self>, every: Duration) {
        tokio::spawn(record_expiries(Arc::clone(self), every));
    }
}

/// The detached loop behind [`FerroEhrService::spawn_access_delay_expiries`].
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the \
              runtime drops it, and `-> !` cannot be spawned on stable"
)]
async fn record_expiries(service: Arc<FerroEhrService>, every: Duration) {
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        if let Err(error) = service.record_access_delay_expiries().await {
            tracing::warn!(%error, "recording the expired access delays failed; retried next tick");
        }
    }
}
