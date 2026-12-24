// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The projections a committed version updates in the commit's own
//! transaction, and the event row it announces itself with. No openEHR spec
//! governs either: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::ehr::access_projection::AccessCommit;
use crate::storage::version_repo::commit::write_outbox;
use crate::versioning::SigningCtx;
use crate::versioning::change::Committed;

/// The projections a committed version updates in its own transaction: the
/// EHDS Art. 3(3) hold of a new object, the projection of the settings of an
/// `EHR_ACCESS` (`access`, [`AccessCommit`]), and the binding side table of a
/// demographic party, past what its guarded statement `held`.
///
/// # Errors
/// The errors of each projection.
pub(super) async fn committed(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    ehr_id: Option<EhrId>,
    committed: &Committed,
    party_facts: Option<&crate::party_binding::derive::Facts>,
    access: Option<AccessCommit>,
    held: crate::party_binding::store::Held,
) -> Result<(), ServiceError> {
    crate::versioning::access_delay::hold_on_creation(tx, ctx, ehr_id, committed).await?;
    if let (Some(ehr_id), Some(access)) = (ehr_id, access) {
        access.project(tx, ehr_id, committed).await?;
    }
    if committed.kind.is_demographic() {
        Box::pin(crate::party_binding::store::reindex_committed(
            tx,
            ctx,
            committed,
            party_facts,
            held,
        ))
        .await?;
    }
    Ok(())
}

/// Write the one PHI-free event-outbox row a single-object commit announces,
/// when eventing is enabled (our own extension; no openEHR spec governs it — the
/// row is skipped entirely, envelope included, when no consumer is configured).
pub(super) async fn write_single_outbox(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    contribution_id: Uuid,
    ehr_id: Option<EhrId>,
    committed: &Committed,
) -> Result<(), ServiceError> {
    if ctx.outbox_enabled {
        write_outbox(
            tx,
            contribution_id,
            ehr_id,
            committed.time_committed,
            vec![committed.envelope_entry()],
        )
        .await?;
    }
    Ok(())
}
