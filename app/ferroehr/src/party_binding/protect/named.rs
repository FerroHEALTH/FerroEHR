// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the rules of the access policy read off a party of any template: the
//! coded `name` of a `ROLE`, the role its `performer` holds, and the coded
//! `name` and the identifier of an `ORGANISATION`, the type and the provider a
//! client acting for it carries (RM demographic
//! `org.openehr.rm.demographic.party.adoc`, `PARTY.type()` with the invariant
//! `type = name`).
//!
//! A `ROLE` states who somebody is the moment it is stored, so a caller who
//! administers no access writes no version of one with a coded name. An
//! `ORGANISATION` says something of a client once an administrator links the
//! two, and of a care relationship that names its identifier. So any
//! demographic writer registers one under an identifier no other holds, and
//! changing what it states is an administrator's, as is bringing back what a
//! deletion took. No openEHR spec governs who writes a party: our own design.

use std::collections::BTreeSet;

use sqlx::PgConnection;

use super::judged::{Judged, body};
use crate::error::ServiceError;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::grants::caller::{CallerFact, FactKind};
use crate::party_binding::grants::store::provider_held;
use crate::party_binding::store::parsed;
use crate::storage::version_repo::gate::Prior;
use crate::versioning::Kind;

/// What a version states that the rules read.
#[derive(Debug, Default, PartialEq)]
struct Stated {
    /// The role or the organisation type its coded `name` is.
    named: Option<CallerFact>,
    /// The identifiers an `ORGANISATION` carries, in no order.
    identifiers: BTreeSet<(String, String)>,
    /// The first of them, which it is a provider by: the clients that act for it
    /// act for this one, so another in its place is a change.
    provider: Option<(String, String)>,
}

impl Stated {
    /// What `facts` state.
    fn of(facts: &Facts) -> Self {
        let named =
            |fact: &&CallerFact| matches!(fact.kind, FactKind::Role | FactKind::OrganisationType);
        Self {
            named: facts.grants.facts.iter().find(named).cloned(),
            identifiers: facts.grants.identifiers.iter().cloned().collect(),
            provider: facts.grants.identifier().cloned(),
        }
    }
}

/// Whether the version `judged` writes what the rules read of its party.
///
/// `current` is the new head's `sys_version` (`None` for a deletion), `facts`
/// what its body holds, and `previous` the version directly before (`None` for
/// a creation and after a deletion, which states nothing). An `ORGANISATION`
/// is created to be a provider by an identifier no other is one by.
///
/// # Errors
/// A storage error when a body cannot be read.
pub(super) async fn written(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    judged: Judged,
    ((current, previous), facts): ((Option<i32>, Option<i32>), Option<&Facts>),
    prior: Option<&Prior>,
) -> Result<bool, ServiceError> {
    let Judged {
        kind,
        vo_id,
        sys_version,
    } = judged;
    if !matches!(kind, Kind::Role | Kind::Organisation) {
        return Ok(false);
    }
    let read = |body: Option<String>| -> Result<Stated, ServiceError> {
        Ok(match body {
            Some(body) => Stated::of(&parsed(kind, &body, mapping)?),
            None => Stated::default(),
        })
    };
    let after = match (current, facts) {
        (Some(_), Some(facts)) => Stated::of(facts),
        (Some(stored), None) => read(body(tx, vo_id, stored).await?)?,
        (None, _) => Stated::default(),
    };
    if kind == Kind::Role && after.named.is_some() {
        return Ok(true);
    }
    if sys_version == 1 {
        return Ok(match &after.provider {
            Some(provider) => provider_held(tx, provider, vo_id.0).await?,
            None => false,
        });
    }
    let before = match previous {
        None => Stated::default(),
        Some(previous) => {
            let held = prior.and_then(|prior| prior.last_body.as_ref());
            match held.filter(|(version, ..)| *version == previous) {
                Some((_, _, body)) => read(Some(body.clone()))?,
                None => read(body(tx, vo_id, previous).await?)?,
            }
        }
    };
    Ok(before != after)
}
