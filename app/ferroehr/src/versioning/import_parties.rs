// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parties of an EHR Extract: who may land them, judged as their own routes
//! judge a commit, and their import into the demographic repository.
//!
//! Landing them there is RM `ehr_extract` `master09-semantics.adoc` §Creation
//! Semantics; no openEHR spec governs who writes a party: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 2): the received party body is stored \
              verbatim (RM common master06 §Copying)"
)]

use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::store::judge_received;
use crate::storage::erasure::erased_parties;
use crate::versioning::SigningCtx;
use crate::versioning::audit::AuditInput;
use crate::versioning::import::{ImportContainer, commit_import_scoped, container_state};

/// Land demographics-chapter parties into the demographic repository under their
/// own (ehr-less) import CONTRIBUTION (master09 §Creation Semantics — demographic
/// content is not EHR-owned). A party whose version container already exists
/// locally is SKIPPED — parties are shared continuants across extracts. Any
/// other is judged as its own route judges it ([`judge_received`]), one that was
/// erased here is refused ([`never_erased`]), and one refused party refuses them all.
///
/// # Errors
/// The refusals of [`judge_received`] and of [`never_erased`]; the conflicts and
/// storage errors of [`crate::versioning::import::commit_import`], restricted to the containers
/// that do not already exist locally.
pub(crate) async fn commit_demographic_import(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    privacy: &crate::privacy::PrivacyPolicy,
    import_audit: &AuditInput,
    containers: Vec<ImportContainer>,
) -> Result<(), ServiceError> {
    if containers.is_empty() {
        return Ok(());
    }
    let mut fresh = Vec::with_capacity(containers.len());
    for container in containers {
        let state = container_state(tx, container.vo_id).await?;
        if state.kind.is_none() {
            fresh.push(container);
        }
    }
    if fresh.is_empty() {
        return Ok(());
    }
    never_erased(tx, &fresh).await?;
    commit_import_scoped(tx, ctx, privacy, None, import_audit, fresh, true).await?;
    Ok(())
}

/// Judges each of `parties` the store on `conn` does not hold, as
/// [`commit_demographic_import`] does before it lands it, and writes nothing.
///
/// # Errors
/// The refusals of [`judge_received`] and of [`never_erased`], and a storage failure.
pub(crate) async fn judge_parties(
    conn: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    parties: &[ImportContainer],
) -> Result<(), ServiceError> {
    never_erased(conn, parties).await?;
    for party in parties {
        if container_state(conn, party.vo_id).await?.kind.is_none() {
            judge_party(conn, ctx, party).await?;
        }
    }
    Ok(())
}

/// Refuses `parties` when one of them was erased here and is not in the store: an erased
/// person (GDPR Art. 17) does not come back with an extract. No openEHR spec governs a
/// physical deletion: our own design. The answer names each one and not the reason, which
/// is for the controller alone and goes to the server's log.
///
/// # Errors
/// `conflict` (`409`), and a storage failure.
async fn never_erased(
    conn: &mut PgConnection,
    parties: &[ImportContainer],
) -> Result<(), ServiceError> {
    let ids: Vec<VoId> = parties.iter().map(|party| party.vo_id).collect();
    let erased = erased_parties(conn, &ids).await?;
    if erased.is_empty() {
        return Ok(());
    }
    let named: Vec<String> = erased.keys().map(Uuid::to_string).collect();
    let named = named.join(", ");
    tracing::warn!(parties = %named, "an import was refused: these parties were erased here");
    Err(ServiceError::conflict(format!(
        "the extract carries parties that cannot be imported here ({named}); without them the \
         rest is imported"
    )))
}

/// Judges the new party `party` by the rules of its own route.
///
/// # Errors
/// The refusals of [`judge_received`], and a storage failure.
pub(super) async fn judge_party(
    conn: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    party: &ImportContainer,
) -> Result<(), ServiceError> {
    let bodies: Vec<&Value> = party
        .versions
        .iter()
        .map(|version| &*version.data)
        .collect();
    judge_received(conn, ctx, (party.kind, party.vo_id), &bodies).await
}
