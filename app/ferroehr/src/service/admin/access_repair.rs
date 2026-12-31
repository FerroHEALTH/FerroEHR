// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The controller's commit and read of an EHR's `EHR_ACCESS` settings, and the
//! repair of an EHR held closed by settings that do not parse.
//!
//! The controller commits the person's instructions, the EHDS Art. 8
//! restriction and the Art. 10 opt-out among them, as a new `EHR_ACCESS`
//! version over the one it read (`docs/law/eu/ehds/text.html`): the settings
//! hold them as `restriction` and `opt_out` directives, which the access
//! evaluator reads for every caller ([`crate::access_eval`]). Its read
//! returns every version, so the history of the person's choices is the
//! version history (BASE Architecture Overview §Security and
//! Confidentiality, "Audit trailing").
//!
//! An EHR whose `access_directives` settings cannot be read is held closed:
//! every path route refuses it and every query leaves it out
//! ([`crate::service::ehr::access_settings::EhrAccessSettings::HeldClosed`]). The
//! CONTRIBUTION that would replace the settings names the EHR and is refused
//! too, so the repair is the one way back. Each act commits a modification
//! with its own commit audit (RM common `master06-change_control_package.adoc`
//! §Committal and Audits) and writes an access record. No openEHR
//! specification governs FerroEHR's access-control scheme: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 10): EHR_ACCESS.settings is the RM-mandated \
              open slot (RM ehr access_control_settings.adoc — abstract, implementation-dependent \
              by specification)"
)]

use serde_json::Value;

use crate::access_eval::record::Decision;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr::access::written_marking;
use crate::service::ehr::access_settings::{EhrAccessSettings, check_written_settings};
use crate::service::ehr::access_view::MARKING;
use crate::service::multimedia::Images;
use crate::service::response::ResourceMeta;
use crate::storage::version_repo::ehr_access::current_ehr_access_body;
use crate::storage::version_repo::read::VersionAt;
use crate::system_log::event::{AuditEvent, EventActionCode};
use crate::versioning::Kind;
use crate::versioning::audit::{AuditInput, change_type};
use crate::versioning::change::{Change, Committed, Write, WriteEnvelope};
use crate::versioning::object_version_id::{TreeId, object_version_id};
use crate::versioning::read::VersionRead;
use openehr_rm::draft::access_control::terminology::Confidentiality;

/// The name the access record gives the act.
pub(in crate::service) const ACT: &str = "ehr-access-repair";

/// The name the access record gives the controller's commit and read of the
/// settings.
pub(in crate::service) const SETTINGS: &str = "ehr-access";

impl FerroEhrService {
    /// Replace the `EHR_ACCESS` settings of an EHR held closed by settings that
    /// do not parse, committing the new `EHR_ACCESS` version as a modification.
    ///
    /// `settings` is the whole new `EHR_ACCESS.settings` object; every other
    /// attribute of the current `EHR_ACCESS` is kept.
    ///
    /// # Errors
    /// - `ehr_id_does_not_exist` (`404`) — the EHR is unknown or has no
    ///   `EHR_ACCESS`.
    /// - `conflict` (`409`) — the EHR's settings parse, so it is not held; the
    ///   ordinary CONTRIBUTION changes them.
    /// - `bad_request` (`400`) — `settings` are not settings of the
    ///   `access_directives` scheme whose every invariant holds, naming the
    ///   first defect.
    /// - `version_conflict` — the `EHR_ACCESS` moved on while the repair ran.
    /// - `exception` — a database fault (rolled back).
    /// - `service_overloaded` — the access record could not be written.
    pub async fn repair_ehr_access_settings(
        &self,
        ehr_id: EhrId,
        settings: Value,
    ) -> Result<ResourceMeta, ServiceError> {
        let (vo_id, tip, current) = self.current_ehr_access(ehr_id).await?;
        if EhrAccessSettings::from_ehr_access(&current.canonical).is_ok() {
            return Err(ServiceError::conflict(format!(
                "the EHR_ACCESS settings of EHR {ehr_id} parse, so the EHR is not held; \
                 change them with a CONTRIBUTION"
            )));
        }
        let record = self.mark_record(EventActionCode::Update, ehr_id, Some(vo_id), ACT);
        let replacing = self.replace_ehr_access_settings(
            ehr_id,
            (vo_id, tip, current.canonical),
            settings,
            "EHR_ACCESS settings repair",
        );
        let committed = Box::pin(self.recorded_beside(record, replacing)).await?;
        Ok(self.version_meta(
            ehr_id,
            committed.vo_id,
            &committed.creating_system_id,
            committed.tree,
            committed.time_committed,
        ))
    }

    /// Commit the controller's change of an EHR's `EHR_ACCESS` settings, on the
    /// person's instruction, as a new version over `preceding_version_uid`.
    ///
    /// This is the controller's route for the EHDS Art. 8 restriction and the
    /// Art. 10 opt-out, which are `restriction` and `opt_out` directives of
    /// the settings. `settings` is the whole new `EHR_ACCESS.settings`
    /// object, or `null` for none.
    ///
    /// # Errors
    /// - `ehr_id_does_not_exist` (`404`) — the EHR is unknown or has no
    ///   `EHR_ACCESS`.
    /// - `bad_request` (`400`) — `settings` are not settings of the
    ///   `access_directives` scheme whose every invariant holds, or a data
    ///   scope names an object by a reference that names no versioned
    ///   object.
    /// - `version_conflict` (`412`) — `preceding_version_uid` is not the
    ///   current version, or the `EHR_ACCESS` moved on while the commit ran.
    /// - `exception` — a database fault (rolled back).
    /// - `service_overloaded` — the access record could not be written.
    pub async fn commit_ehr_access_settings(
        &self,
        ehr_id: EhrId,
        preceding_version_uid: &str,
        settings: Value,
    ) -> Result<ResourceMeta, ServiceError> {
        let (vo_id, tip, current) = self.current_ehr_access(ehr_id).await?;
        let current_uid = object_version_id(vo_id, &current.creating_system_id, tip);
        if preceding_version_uid != current_uid {
            return Err(ServiceError::version_conflict(format!(
                "the current EHR_ACCESS version of EHR {ehr_id} is {current_uid}, not \
                 {preceding_version_uid}"
            )));
        }
        let level = settings
            .get(MARKING)
            .and_then(marked_level)
            .or_else(|| stored_level(&current.canonical));
        let mut record = self.mark_record(EventActionCode::Update, ehr_id, None, SETTINGS);
        record.decided = level.map(decided_at).map(Box::new);
        let replacing = self.replace_ehr_access_settings(
            ehr_id,
            (vo_id, tip, current.canonical),
            settings,
            "EHR_ACCESS settings committed on the person's instruction",
        );
        let committed = Box::pin(self.recorded_beside(record, replacing)).await?;
        Ok(self.version_meta(
            ehr_id,
            committed.vo_id,
            &committed.creating_system_id,
            committed.tree,
            committed.time_committed,
        ))
    }

    /// The access record of the change of the settings, when `changes` hold a
    /// version of the `EHR_ACCESS` of `ehr_id`, stamped before the transaction
    /// it is written in, whose instant the version takes.
    pub(in crate::service) fn settings_act(
        &self,
        ehr_id: EhrId,
        changes: &[(AuditInput, Change)],
    ) -> Option<AuditEvent> {
        let written = changes
            .iter()
            .any(|(_, change)| change.kind() == Kind::EhrAccess);
        if !(written && self.audit_enabled()) {
            return None;
        }
        // NOTE: our own design (#8361), a CONTRIBUTION names no settings in its own record, so the
        // act is recorded beside it, and a replay after a restore finds what it withdrew.
        let mut act = self.mark_record(EventActionCode::Update, ehr_id, None, SETTINGS);
        crate::system_log::stamp_origin(&mut act);
        Some(act)
    }

    /// Puts into `act`, the record of the controller's change of the settings of
    /// `ehr_id`, the level of the marking `changes` set, or of the one they
    /// replace. Anyone else's commit carries a marking they may not know of, so
    /// its record names no level.
    ///
    /// # Errors
    /// The storage error of the read of the settings `tx` replaces.
    pub(in crate::service) async fn name_marking(
        &self,
        tx: &mut sqlx::PgConnection,
        ehr_id: EhrId,
        changes: &[(AuditInput, Change)],
        act: &mut AuditEvent,
    ) -> Result<(), ServiceError> {
        if !self.settings_caller_on(ehr_id).administrator() {
            return Ok(());
        }
        let mut level = set_level(changes);
        if level.is_none()
            && let Some(body) = current_ehr_access_body(tx, ehr_id).await?
        {
            let stored = serde_json::from_str(&body)
                .map_err(|e| ServiceError::internal("read a stored EHR_ACCESS body", e))?;
            level = stored_level(&stored);
        }
        act.decided = level.map(decided_at).map(Box::new);
        Ok(())
    }

    /// Writes `settings` again as the `EHR_ACCESS.settings` of `ehr_id`, after a
    /// restore brought older ones back (#8361). `null` stands for none.
    ///
    /// # Errors
    /// As [`Self::commit_ehr_access_settings`].
    pub(in crate::service) async fn put_ehr_access_settings(
        &self,
        ehr_id: EhrId,
        settings: Value,
    ) -> Result<(), ServiceError> {
        let (vo_id, tip, current) = self.current_ehr_access(ehr_id).await?;
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, SETTINGS);
        let replacing = self.replace_ehr_access_settings(
            ehr_id,
            (vo_id, tip, current.canonical),
            settings,
            "EHR_ACCESS settings put in force again after a restore",
        );
        Box::pin(self.recorded_beside(record, replacing)).await?;
        Ok(())
    }

    /// Every version of an EHR's `EHR_ACCESS`, newest first, each as its
    /// version uid and its settings (`null` for none or a logical deletion):
    /// the controller's read of the person's choices and their history.
    ///
    /// # Errors
    /// - `ehr_id_does_not_exist` (`404`) — the EHR is unknown or has no
    ///   `EHR_ACCESS`.
    /// - `exception` — a database fault.
    /// - `service_overloaded` — the access record could not be written.
    pub async fn ehr_access_versions(
        &self,
        ehr_id: EhrId,
    ) -> Result<Vec<(String, Value)>, ServiceError> {
        let (vo_id, _, _) = self.current_ehr_access(ehr_id).await?;
        let mut versions = Vec::new();
        for ordinal in 1.. {
            let Some(read) = crate::versioning::read::read(
                &self.pool,
                self.spec_profile,
                VersionAt::Ordinal(vo_id, ordinal),
            )
            .await?
            else {
                break;
            };
            let settings = read
                .canonical
                .get("settings")
                .cloned()
                .unwrap_or(Value::Null);
            versions.push((
                object_version_id(vo_id, &read.creating_system_id, read.tree),
                settings,
            ));
        }
        versions.reverse();
        self.emit_mark_access(EventActionCode::Read, ehr_id, None, SETTINGS)
            .await?;
        Ok(versions)
    }

    /// The `EHR_ACCESS` of `ehr_id`: its object, its current version and that
    /// version read.
    async fn current_ehr_access(
        &self,
        ehr_id: EhrId,
    ) -> Result<(VoId, TreeId, VersionRead), ServiceError> {
        let missing = || {
            ServiceError::not_found(
                Missing::Ehr,
                format!("no EHR with id {ehr_id} holds an EHR_ACCESS"),
            )
        };
        let (vo_id, tip) = self
            .current_vo(ehr_id, Kind::EhrAccess)
            .await?
            .ok_or_else(missing)?;
        let current =
            crate::versioning::read::read(&self.pool, self.spec_profile, VersionAt::Current(vo_id))
                .await?
                .ok_or_else(missing)?;
        Ok((vo_id, tip, current))
    }

    /// Commit `settings` in place of the current settings of the `EHR_ACCESS`
    /// `current`, as a modification over its version `tip`, and drop the
    /// cached settings.
    async fn replace_ehr_access_settings(
        &self,
        ehr_id: EhrId,
        (vo_id, tip, mut access): (VoId, TreeId, Value),
        settings: Value,
        description: &'static str,
    ) -> Result<Committed, ServiceError> {
        if !settings.is_null() {
            check_written_settings(&settings)?;
        }
        let Some(object) = access.as_object_mut() else {
            return Err(ServiceError::exception(format!(
                "the stored EHR_ACCESS of EHR {ehr_id} is not a JSON object"
            )));
        };
        if settings.is_null() {
            object.remove("settings");
        } else {
            object.insert("settings".to_owned(), settings);
        }
        self.validate_for_commit(Kind::EhrAccess, &access, false)
            .await?;
        let notices = self
            .externalize(
                Kind::EhrAccess,
                Some(vo_id),
                &mut access,
                &mut Images::of(Some(ehr_id)),
            )
            .await?;
        let access = crate::versioning::body::decoded(Kind::EhrAccess, access, false)?;
        let audit = self.audit(change_type::MODIFICATION, description);
        let committed = self
            .commit_one(&self.pool, async move |_tx| {
                Ok(Write::new(
                    Some(ehr_id),
                    Change::modify(
                        vo_id,
                        Kind::EhrAccess,
                        access,
                        Some(tip),
                        None,
                        WriteEnvelope {
                            notices: notices.clone(),
                            ..WriteEnvelope::default()
                        },
                    ),
                    audit,
                ))
            })
            .await
            .map_err(ServiceError::flattened)?;
        self.invalidate_ehr_access(ehr_id).await;
        Ok(committed)
    }
}

/// What the record of a change of a marking of `level` names.
fn decided_at(level: Confidentiality) -> Decision {
    // NOTE: draft access control, Refusals: setting or clearing a marking is an entry
    // naming the level, the one set or, for a clearing, the one cleared (#6057).
    Decision {
        confidentiality: Some(level),
        ..Decision::default()
    }
}

/// The level of the marking a version of the `EHR_ACCESS` in `changes` sets,
/// when it is above `N`.
fn set_level(changes: &[(AuditInput, Change)]) -> Option<Confidentiality> {
    changes
        .iter()
        .filter(|(_, change)| change.kind() == Kind::EhrAccess)
        .find_map(|(_, change)| written_marking(change).and_then(marked_level))
}

/// The level of the marking the `EHR_ACCESS` `stored` carries, when it is above
/// `N`.
fn stored_level(stored: &Value) -> Option<Confidentiality> {
    stored.get("settings")?.get(MARKING).and_then(marked_level)
}

/// The level of `marking`, when it is above `N`.
fn marked_level(marking: &Value) -> Option<Confidentiality> {
    let level = marking.get("confidentiality")?;
    // NOTE: our own design, a level that does not decode is refused by the settings check
    // the commit runs, so it never names an entry's label.
    let level = openehr_its::json::from_canonical_value(level).ok()?;
    Confidentiality::read(&level)
        .ok()
        .filter(|level| *level > Confidentiality::Normal)
}
