// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR Extract import writes into an EHR that exists, held to what a
//! commit of the same into that EHR is held to: the active status of the EHR (RM
//! ehr master04 §EHR Active Status), the restriction of processing (GDPR
//! Art. 18(2), `docs/law/eu/gdpr/text.html`) and the policies and rules of its
//! `EHR_ACCESS` (RM ehr `ehr_access.adoc`).
//!
//! RM EHR Extract says nothing of the rules of the receiver, so an import has no
//! exception from them: our own design. A clone makes the EHR it writes into, which
//! holds no mark and no rule of its own yet, so it is not judged here (#5513).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;
use sqlx::PgConnection;

use crate::access_eval::scope::{Item, Object};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::ehr::scope::ScopeJudge;
use crate::service::message::import_erased::Brought;
use crate::storage::ehr_repo::{ehr_is_modifiable_locked, restriction_and_revision};
use crate::storage::marks::restricted_among;
use crate::storage::version_repo::gate::Closed;
use crate::storage::version_repo::meta::object_owners;
use crate::storage::version_repo::placement::tx_now;
use crate::versioning::Kind;
use crate::versioning::change::precondition::{closed_error, not_modifiable_error};
use crate::versioning::episode::placed;
use crate::versioning::import::{ImportContainer, ImportVersion};
use crate::versioning::origins::origins;
use crate::versioning::restriction::{Known, WriteGate, ensure_not_restricted_tx};
use crate::versioning::stated::named_by;

/// Judges an import of `containers` into the EHR `ehr_id` on `tx`, which holds the
/// EHR row lock from here on: the EHR exists, `scope` covers what the import does
/// to it, a commit of the same would land, nothing of it was erased here, and no
/// second singleton arrives.
///
/// # Errors
/// `404` for no such EHR, and the refusals of `import_scope::check_containers`,
/// `check_writes`, `Brought::nothing_erased` and
/// `import_singletons::reject_second_singleton`.
pub(super) async fn judge_into(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    (containers, brought): (&[ImportContainer], &mut Brought),
    scope: &dyn ScopeJudge,
) -> Result<(), ServiceError> {
    // Exclusive, because the import re-derives the promoted `ehr` columns
    // before it commits.
    let locked = ehr_is_modifiable_locked(tx, ehr_id, true)
        .await
        .map_err(ServiceError::from)?;
    let Some(modifiable) = locked else {
        return Err(ServiceError::not_found(
            Missing::Ehr,
            format!("EHR {ehr_id}"),
        ));
    };
    // Before the scope, which judges an erased object as one another EHR holds.
    brought.looked_up(tx, ehr_id, false).await?;
    super::import_scope::check_containers(tx, ehr_id, (containers, &*brought), scope).await?;
    check_writes(tx, ehr_id, modifiable, containers).await?;
    brought.nothing_erased(ehr_id)?;
    super::import_singletons::reject_second_singleton(tx, ehr_id, containers).await
}

impl FerroEhrService {
    /// Judges an import as [`judge_into`] does, and holds nothing afterwards.
    ///
    /// # Errors
    /// As [`judge_into`], and a failure of the store.
    pub(super) async fn judged_first(
        &self,
        ehr_id: EhrId,
        brought: (&[ImportContainer], &mut Brought),
        scope: &dyn ScopeJudge,
    ) -> Result<(), ServiceError> {
        // NOTE: our own design (#5879), the parties commit on their own, so the import is
        // judged once before them and gives its connection back, and again as it lands.
        let mut conn = acquire(&self.pool).await?;
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        judge_into(&mut tx, ehr_id, brought, scope).await?;
        tx.rollback().await?;
        Ok(())
    }
}

/// Refuses an import of `containers` into the EHR `ehr_id` that a commit of one
/// of them would be refused, before anything of the extract is stored.
///
/// `tx` holds the EHR row lock, which a restriction, its lift and a change of
/// `is_modifiable` wait for, so what is read here holds until the import commits.
/// Each version is judged and not the last one alone, since each is read by what
/// it states itself.
///
/// An extract without content of the EHR, and a new object of deleted versions
/// alone, state nothing a rule could read, so the EHR itself is judged for them.
///
/// # Errors
/// - [`ServiceError::Conflict`] (`409`) for content into an EHR that is not
///   `modifiable`, unless the extract makes it modifiable again, and for a new object
///   in a record of which nobody knows whose it is (#8840).
/// - [`ServiceError::Restricted`] (`403`) when the EHR or an object is under a
///   restriction of processing.
/// - [`ServiceError::NotFound`] (`404`) and [`ServiceError::Forbidden`] (`403`) of
///   the access evaluator, as `ensure_not_restricted_tx` and
///   `WriteGate::admit_written` answer them.
async fn check_writes(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    modifiable: bool,
    containers: &[ImportContainer],
) -> Result<(), ServiceError> {
    if !modifiable && writes_content_without_reactivating(containers) {
        return Err(not_modifiable_error(ehr_id));
    }
    let ids: Vec<VoId> = containers.iter().map(|container| container.vo_id).collect();
    let owners: HashMap<VoId, Option<EhrId>> = object_owners(tx, &ids).await?.into_iter().collect();
    let new = containers.iter().any(|container| {
        owners.get(&container.vo_id) != Some(&Some(ehr_id))
            && container
                .versions
                .iter()
                .any(|version| !version.data.is_null())
    });
    if new && let Some(closed) = Closed::read(tx, ehr_id).await? {
        return Err(closed_error(ehr_id, closed));
    }
    let restricted: BTreeSet<VoId> = restricted_among(tx, &ids).await?.into_iter().collect();
    let known = Known {
        now: None,
        restriction: Some(restriction_and_revision(tx, ehr_id).await?),
        object_restricted: None,
        in_doubt_since: None,
    };
    if containers.is_empty() {
        let gate = ensure_not_restricted_tx(tx, Some(ehr_id), None, &known);
        return admit_ehr(Box::pin(gate).await?.as_ref());
    }
    let recorded = tx_now(tx).await?;
    let mut creating: Option<Option<WriteGate>> = None;
    for container in containers {
        let vo_id = container.vo_id;
        if owners.get(&vo_id) == Some(&Some(ehr_id)) {
            let known = Known {
                object_restricted: Some(restricted.contains(&vo_id)),
                ..known.clone()
            };
            let gate = Box::pin(ensure_not_restricted_tx(
                tx,
                Some(ehr_id),
                Some(vo_id),
                &known,
            ))
            .await?;
            admit_versions(gate.as_ref(), container, recorded)?;
            continue;
        }
        if creating.is_none() {
            let gate = ensure_not_restricted_tx(tx, Some(ehr_id), None, &known);
            creating = Some(Box::pin(gate).await?);
        }
        let gate = creating.as_ref().and_then(Option::as_ref);
        admit_versions(gate, container, recorded)?;
        if container
            .versions
            .iter()
            .all(|version| version.data.is_null())
        {
            admit_ehr(gate)?;
        }
    }
    Ok(())
}

/// Judges a write that states no content by `gate`, the verdict of the EHR.
///
/// # Errors
/// The refusal of `WriteGate::admit_written`.
fn admit_ehr(gate: Option<&WriteGate>) -> Result<(), ServiceError> {
    gate.map_or(Ok(()), |gate| gate.admit_written(&Item::Ehr))
}

/// Whether `containers` write content and do not make the EHR modifiable, the
/// rule a CONTRIBUTION is held to
/// (`crate::versioning::contribution::needs_content_write_permission`). The
/// `EHR_STATUS` counts by the version the import puts in force.
fn writes_content_without_reactivating(containers: &[ImportContainer]) -> bool {
    let (statuses, content): (Vec<_>, Vec<_>) = containers
        .iter()
        .partition(|container| container.kind == Kind::EhrStatus);
    let reactivates = statuses.iter().any(|status| {
        status
            .head()
            .and_then(|head| head.data.get("is_modifiable"))
            .and_then(Value::as_bool)
            == Some(true)
    });
    !content.is_empty() && !reactivates
}

/// Judges the content of each version of `container` by `gate`, the verdict of
/// the EHR it is written into, as committed at `recorded`; a deleted version has
/// none.
///
/// # Errors
/// The refusal of `WriteGate::admit_written`, and that of a malformed episode.
fn admit_versions(
    gate: Option<&WriteGate>,
    container: &ImportContainer,
    recorded: jiff::Timestamp,
) -> Result<(), ServiceError> {
    let Some(gate) = gate else {
        return Ok(());
    };
    let versions = container.versions.iter();
    for version in versions.filter(|version| !version.data.is_null()) {
        admit_version(gate, container, version, recorded)?;
    }
    Ok(())
}

/// Judges one `version` of `container` by the facts its rows will hold.
///
/// # Errors
/// As `admit_versions`.
fn admit_version(
    gate: &WriteGate,
    container: &ImportContainer,
    version: &ImportVersion,
    recorded: jiff::Timestamp,
) -> Result<(), ServiceError> {
    let data = &*version.data;
    let origins = origins(&version.creating_system_id, data);
    let episodes = if container.kind == Kind::Composition {
        placed(data)?
    } else {
        Vec::new()
    };
    gate.admit_written(&Item::Object(Object {
        vo_id: container.vo_id.0,
        template: named_by(container.kind, data),
        archetype: data.get("archetype_node_id").and_then(Value::as_str),
        origins: Some(&origins),
        recorded: Some(recorded),
        episodes: Some(&episodes),
    }))
}
