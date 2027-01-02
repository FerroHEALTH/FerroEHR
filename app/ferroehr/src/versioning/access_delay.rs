// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit side of the EHDS Art. 3(3) delay of the person's own access: a
//! new COMPOSITION of a configured category is held at creation, and a
//! patient-context write to a held object is refused as absent.
//!
//! Art. 3(1) asks access "immediately after the personal electronic health
//! data have been registered", and Art. 3(3) lets a Member State delay it
//! until a professional has explained the data (`docs/law/eu/ehds/text.html`),
//! so the hold is placed in the transaction that registers the data. No
//! openEHR spec governs a delay of the person's access: our own
//! design/extension.

use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::policy_register::access_delay::MAX_HOURS;
use crate::versioning::change::Committed;
use crate::versioning::import::{ImportContainer, ImportVersion};
use crate::versioning::latest::{Place, made_in_order};
use crate::versioning::stated::named_by;
use crate::versioning::{Kind, SigningCtx};

/// Hold the first version of a COMPOSITION the configured categories cover,
/// inside its commit transaction.
///
/// A later version leaves the object as it is: once released, data stays
/// visible, and a professional holds an amended object by hand. A write the
/// person makes is never held from that person.
///
/// # Errors
/// [`ServiceError::Storage`] when the hold cannot be written.
pub(crate) async fn hold_on_creation(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    ehr_id: Option<EhrId>,
    committed: &Committed,
) -> Result<(), ServiceError> {
    let (Some(policy), Some(ehr_id)) = (ctx.access_delay.as_deref(), ehr_id) else {
        return Ok(());
    };
    // NOTE: EHDS Art. 3(3), the delay withholds data from the person until a professional
    // explains it, so data the person registers themself is not held from them.
    if committed.sys_version != 1
        || committed.kind != Kind::Composition
        || policy.categories().is_empty()
        || crate::system_log::access_context::access_delay_enforced_on(ehr_id)
    {
        return Ok(());
    }
    crate::storage::access_delay::hold_new_composition(
        tx,
        ehr_id,
        committed.vo_id,
        (
            committed.template_id.as_deref(),
            committed.root_archetype.as_deref(),
        ),
        policy.categories(),
        policy.hours(),
        None,
    )
    .await?;
    Ok(())
}

/// Hold what an import landed in `container`, whose content may be `new` here, inside the
/// import's transaction: by category ([`hold_on_first_content`]), and as the extract tells of a
/// professional's hold ([`hold_as_told`]).
///
/// It answers how many holds are stored that withhold nothing while the register is off.
///
/// # Errors
/// [`ServiceError::Storage`] when a hold cannot be written.
pub(crate) async fn hold_from_the_person(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    (ehr_id, contribution_id): (Option<EhrId>, Uuid),
    container: &ImportContainer,
    new: bool,
) -> Result<usize, ServiceError> {
    if new {
        hold_on_first_content(tx, ctx, ehr_id, container).await?;
    }
    let told = hold_as_told(tx, ctx, (ehr_id, contribution_id), container).await?;
    Ok(usize::from(told && ctx.access_delay.is_none()))
}

/// Hold a COMPOSITION whose content this store first receives in an import, inside
/// the import's transaction, when the configured categories cover it.
///
/// Art. 3(1) asks access once the data "have been registered in an EHR system", so
/// the limit counts from when the source registered the latest version with content,
/// which also names the category, and from now when that lies ahead or is not stated.
/// A later receipt leaves the object as it is. What the person or who acts for them
/// wrote at the source is not held from them, nor what they import themself, as in
/// [`hold_on_creation`].
///
/// # Errors
/// [`ServiceError::Storage`] when the hold cannot be written.
async fn hold_on_first_content(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    ehr_id: Option<EhrId>,
    container: &ImportContainer,
) -> Result<(), ServiceError> {
    let (Some(policy), Some(ehr_id)) = (ctx.access_delay.as_deref(), ehr_id) else {
        return Ok(());
    };
    if container.kind != Kind::Composition
        || policy.categories().is_empty()
        || crate::system_log::access_context::access_delay_enforced_on(ehr_id)
    {
        return Ok(());
    }
    let Some((version, made)) = latest_content(container) else {
        return Ok(());
    };
    if by_the_person(version) {
        return Ok(());
    }
    crate::storage::access_delay::hold_new_composition(
        tx,
        ehr_id,
        container.vo_id,
        (
            named_by(container.kind, &version.data),
            version
                .data
                .get("archetype_node_id")
                .and_then(Value::as_str),
        ),
        policy.categories(),
        policy.hours(),
        // An instant the store cannot hold is long past, as the epoch is.
        made.map(|made| made.max(jiff::Timestamp::UNIX_EPOCH)),
    )
    .await?;
    Ok(())
}

/// Hold a COMPOSITION as the extract says a professional holds it at the source, when the
/// import of the CONTRIBUTION brought its latest version and nobody released it here.
///
/// The hold ends when the source ends it, and no later than this server's limit after the
/// import; with the register off, no later than the longest limit it can state. What the
/// person or who acts for them wrote or imports is not held, as in
/// [`hold_on_first_content`].
///
/// # Errors
/// [`ServiceError::Storage`] when the hold cannot be written.
async fn hold_as_told(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    (ehr_id, contribution_id): (Option<EhrId>, Uuid),
    container: &ImportContainer,
) -> Result<bool, ServiceError> {
    let (Some(ehr_id), Some(until)) = (ehr_id, container.told_until) else {
        return Ok(false);
    };
    let content = latest_content(container);
    if content.is_none_or(|(version, _)| by_the_person(version))
        || crate::system_log::access_context::access_delay_enforced_on(ehr_id)
    {
        return Ok(false);
    }
    let hours = match ctx.access_delay.as_deref() {
        Some(policy) => policy.hours(),
        None => i32::try_from(MAX_HOURS).unwrap_or(i32::MAX),
    };
    let held = crate::storage::access_delay::hold_as_told(
        tx,
        (ehr_id, container.vo_id),
        contribution_id,
        // An instant the store cannot hold is long past, as the epoch is.
        until.max(jiff::Timestamp::UNIX_EPOCH),
        hours,
    )
    .await?;
    Ok(held)
}

/// The version with content that was made last, and when, no earlier than the versions
/// before it; no time when its audit states none. `None` when every version is a deletion.
fn latest_content(
    container: &ImportContainer,
) -> Option<(&ImportVersion, Option<jiff::Timestamp>)> {
    let places: Vec<Place> = container
        .versions
        .iter()
        .map(ImportVersion::place)
        .collect();
    made_in_order(&places)
        .into_iter()
        .zip(&container.versions)
        .filter(|(_, version)| !version.data.is_null())
        .max_by_key(|(made, _)| *made)
        .map(|(made, version)| (version, version.committed_at().map(|_| made)))
}

/// Whether the person the record is about, or who acts for them, committed `version`:
/// RM common `AUDIT_DETAILS.committer` as `PARTY_SELF` or `PARTY_RELATED`.
fn by_the_person(version: &ImportVersion) -> bool {
    matches!(
        version
            .commit_audit
            .pointer("/committer/_type")
            .and_then(Value::as_str),
        Some("PARTY_SELF" | "PARTY_RELATED")
    )
}

/// Refuse, as though the object did not exist, a patient-context write to an
/// object withheld from the person (EHDS Art. 3(3)).
///
/// # Errors
/// [`ServiceError::NotFound`] (`versioned_object_does_not_exist`) when the
/// object is withheld; [`ServiceError::Storage`] if the mark cannot be read.
pub(crate) async fn ensure_not_withheld_tx(
    tx: &mut PgConnection,
    ehr_id: Option<EhrId>,
    vo_id: Option<VoId>,
) -> Result<(), ServiceError> {
    let Some(vo_id) = vo_id else {
        return Ok(());
    };
    let delayed = crate::system_log::access_context::access_delay_enforced()
        || ehr_id.is_some_and(crate::system_log::access_context::access_delay_enforced_on);
    if delayed && crate::storage::access_delay::is_withheld(tx, vo_id).await? {
        return Err(ServiceError::not_found(
            Missing::VersionedObject,
            format!("versioned object {vo_id}"),
        ));
    }
    Ok(())
}
