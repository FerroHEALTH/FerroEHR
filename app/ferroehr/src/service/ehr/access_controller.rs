// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR holds that a caller may not change: the controller's exclusions
//! and marking, the subject they are about, and the settings of a caller who
//! may not write them.
//!
//! Draft access control, The Decision Procedure, Reading and Writing the
//! Settings: `marking` and `exclusions` are changed only by the controller, and
//! the settings are committed only by who may write them. An exclusion never
//! binds the subject, so while an EHR holds either, naming another subject in
//! its `EHR_STATUS` changes whom they bind, and it is the controller's to do
//! (item 2). FerroEHR's controller is a caller holding `admin_role`: our own
//! design (#6077).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 10): EHR_ACCESS.settings is the RM-mandated \
              open slot (RM ehr access_control_settings.adoc — abstract, implementation-dependent \
              by specification)"
)]

use openehr_rm::draft::access_control::terminology::Confidentiality;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr::access::same_marking;
use crate::service::ehr::access_exclusions::EXCLUSIONS;
use crate::service::ehr::access_settings::EhrAccessSettings;
use crate::service::ehr::access_view::{MARKING, leave_out};
use crate::storage::access_projection::EhrSubject;
use crate::storage::version_repo::ehr_access::{CurrentAccess, current_ehr_access};
use crate::storage::version_repo::import::lock_containers;

impl FerroEhrService {
    /// What the caller may not change of the current `EHR_ACCESS` of
    /// `ehr_id`, for an import that lands the containers `landed` to be judged
    /// against ([`KeptSettings::unchanged_by`]); `None` for the controller,
    /// and for an EHR with no `EHR_ACCESS`.
    ///
    /// # Errors
    /// The storage errors of the lock and the read, and a stored body that is
    /// not JSON.
    pub(in crate::service) async fn kept_settings(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        landed: &[VoId],
    ) -> Result<Option<KeptSettings>, ServiceError> {
        let caller = self.settings_caller_on(ehr_id);
        if caller.administrator() {
            return Ok(None);
        }
        // NOTE: our own design, every container the import lands is locked at once, in the
        // order the import takes them, so no commit lands between this read and the import.
        lock_containers(tx, landed.iter().copied()).await?;
        let Some(current) = current_ehr_access(tx, ehr_id).await? else {
            return Ok(None);
        };
        let access = body_of(&current)?;
        let settings = access.as_ref().and_then(EhrAccessSettings::held_or_read);
        Ok(Some(KeptSettings {
            binds: match (&access, &settings) {
                (None, _) | (_, Some(EhrAccessSettings::HeldClosed)) => true,
                (_, Some(read @ EhrAccessSettings::Directives(held))) => {
                    held.exclusions.as_ref().is_some_and(|e| !e.is_empty())
                        || read.marking() > Confidentiality::Normal
                }
                (_, None) => false,
            },
            held: access.as_ref().map(Held::of),
            writes: caller.may_write(settings.as_ref()).is_ok(),
        }))
    }

    /// Refuses a caller who is not the controller and commits an `EHR_STATUS`
    /// of `ehr_id` that names the subject `next` where the current one names
    /// `current`, while the EHR holds exclusions or a marking. A status that
    /// names the same subject costs no read.
    ///
    /// # Errors
    /// [`ServiceError::Forbidden`] (`403`) for such a change, and as
    /// [`Self::kept_settings`].
    pub(in crate::service) async fn check_subject_writer(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        current: Option<&EhrSubject>,
        next: Option<&EhrSubject>,
    ) -> Result<(), ServiceError> {
        if current == next {
            return Ok(());
        }
        // NOTE: draft access control, step 0, an exclusion never binds the subject, so the subject
        // is changed by who changes the exclusions; a deleted EHR_ACCESS hides what it ended.
        match self.kept_settings(tx, ehr_id, &[]).await? {
            Some(kept) if kept.binds => Err(ServiceError::not_permitted(
                "only the controller changes the subject the EHR_STATUS of this EHR names (draft \
                 access control decision procedure, Reading and Writing the Settings)",
            )),
            _ => Ok(()),
        }
    }
}

/// The current settings of an EHR as a caller who is not the controller finds
/// them.
pub(in crate::service) struct KeptSettings {
    /// What the version holds; `None` for a deletion, which hides what it
    /// ended.
    held: Option<Held>,
    /// Whether the caller may write the settings.
    writes: bool,
    /// Whether the EHR holds exclusions or a marking above `N`, or something
    /// that may have and nobody can read: a deletion, or settings held closed.
    binds: bool,
}

/// The parts of an `EHR_ACCESS` version by who changes them.
struct Held {
    /// The controller's exclusions.
    exclusions: Option<Value>,
    /// The controller's marking.
    marking: Option<Value>,
    /// The other members of the settings, the gate-keepers and directives
    /// among them, which only who may write the settings changes; `None`
    /// without settings.
    others: Option<Value>,
}

impl Held {
    /// The parts of the stored `EHR_ACCESS` `access`.
    fn of(access: &Value) -> Self {
        let settings = access.get("settings").filter(|value| !value.is_null());
        let member = |name: &str| {
            settings
                .and_then(|settings| settings.get(name))
                .filter(|value| !value.is_null())
                .cloned()
        };
        Self {
            exclusions: member(EXCLUSIONS),
            marking: member(MARKING),
            others: settings.cloned().map(|mut settings| {
                leave_out(&mut settings, &[EXCLUSIONS, MARKING]);
                settings
            }),
        }
    }
}

impl KeptSettings {
    /// Refuses an import, by a caller who is not the controller, that left
    /// `landed` in force where these settings held: an exclusion or a marking
    /// the EHR held is the same in it, and one the EHR did not hold may
    /// arrive; the rest is the same unless the caller may write the settings.
    ///
    /// # Errors
    /// [`ServiceError::Forbidden`] (`403`) for a changed part, and a stored
    /// body that is not JSON.
    pub(in crate::service) fn unchanged_by(
        &self,
        landed: Option<&CurrentAccess>,
    ) -> Result<(), ServiceError> {
        let landed = landed.map(body_of).transpose()?.flatten();
        let (controllers, others) = match (&self.held, landed.as_ref().map(Held::of)) {
            (Some(held), Some(landed)) => (
                (held.exclusions.is_none() || held.exclusions == landed.exclusions)
                    && (held.marking.is_none()
                        || same_marking(landed.marking.as_ref(), held.marking.as_ref())),
                self.writes || held.others == landed.others,
            ),
            (None, None) => (true, true),
            _ => (false, false),
        };
        if !controllers {
            return Err(ServiceError::not_permitted(
                "the extract's EHR_ACCESS does not carry the controller's settings of this EHR \
                 unchanged; only the controller imports it (draft access control, Exchange)",
            ));
        }
        if others {
            return Ok(());
        }
        Err(ServiceError::not_permitted(
            "the extract's EHR_ACCESS changes the settings of this EHR, which only who may write \
             them imports: a gate-keeper they name, the subject while they name none, and the \
             controller (draft access control, Exchange)",
        ))
    }
}

/// The canonical body of `current`; `None` for a deletion.
fn body_of(current: &CurrentAccess) -> Result<Option<Value>, ServiceError> {
    current
        .body
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|e| ServiceError::internal("read a stored EHR_ACCESS body", e))
}
