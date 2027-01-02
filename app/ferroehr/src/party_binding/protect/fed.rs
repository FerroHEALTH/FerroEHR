// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the applier of the identity feed may write on a protected `PERSON`: the numbers
//! of its patient and what it lacks of their name, date of birth and sex (#8867).
//!
//! The permission is of one commit of the applier, which names the record subjects it
//! moves; the feed's client holds none of it over the Demographic API. No specification
//! governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use sqlx::PgConnection;
use tokio::task_local;
use uuid::Uuid;

use super::body;
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::BindingMapping;
use crate::service::demographic::identity_feed::body::{SubjectRef, only_fed_differs};
use crate::versioning::Kind;

/// What one message has the applier write on protected `PERSON`s beside numbers.
#[derive(Debug, Clone, Default)]
pub(crate) struct Fed {
    /// The record subjects each `PERSON` may give up or take back.
    pub(crate) subjects: BTreeMap<Uuid, Vec<SubjectRef>>,
    /// The `PERSON`s in which something missing is filled in.
    pub(crate) filled: BTreeSet<Uuid>,
}

task_local! {
    /// What the running commit of the applier may write.
    static FED: Fed;
}

/// Runs `fut`, a commit of the applier, which may write `fed` and numbers.
pub(crate) fn feeding<F: Future>(fed: Fed, fut: F) -> impl Future<Output = F::Output> {
    FED.scope(fed, fut)
}

/// Whether the running commit is the applier's, which has its own rule for what waits.
pub(crate) fn feeds() -> bool {
    FED.try_with(|_| ()).is_ok()
}

/// Whether the commit of the `PERSON` `vo_id`, whose versions `held` are the new head and
/// the one before it, is the applier's ([`feeding`]) and changes only what it may: a
/// version in the same lifecycle state, with the same sign-in.
///
/// # Errors
/// A storage error when the versions cannot be read.
pub(super) async fn writes(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    (kind, vo_id): (Kind, VoId),
    held: [Option<i32>; 2],
) -> Result<bool, ServiceError> {
    let Ok(fed) = FED.try_with(Clone::clone) else {
        return Ok(false);
    };
    let ([Some(current), Some(previous)], Some((_, path))) =
        (held, mapping.patient_identifier_path())
    else {
        return Ok(false);
    };
    if kind != Kind::Person || !super::one_state(tx, vo_id, [current, previous]).await? {
        return Ok(false);
    }
    let (Some(after), Some(before)) = (
        body(tx, vo_id, current).await?,
        body(tx, vo_id, previous).await?,
    ) else {
        return Ok(false);
    };
    let moved = fed.subjects.get(&vo_id.0).map_or(&[][..], Vec::as_slice);
    Ok(only_fed_differs(
        (&before, &after),
        (path, &mapping.sign_in_types()),
        moved,
        fed.filled.contains(&vo_id.0),
    )?)
}
