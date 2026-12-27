// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A care relationship as the demographic services read it (#6076).
//!
//! It is the standalone `under_care_of` `PARTY_RELATIONSHIP` (#6055), written
//! and read as every relationship is. That a person is under a carer is data
//! concerning health (GDPR Art 4(15), Art 9), so each read of one is decided
//! per subject it reveals (`care_visible`; draft access control package,
//! ITS-REST Resources, Care Relationships). No openEHR spec defines a care
//! relationship: our own design over the draft package.

use std::collections::BTreeSet;

use uuid::Uuid;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::party_binding::grants::caller::care_of::ProviderKey;
use crate::party_binding::grants::caller::store::{self, FactRow};
use crate::party_binding::grants::caller::{FactKind, FactValue};
use crate::party_binding::grants::care::care_of;
use crate::service::FerroEhrService;
use crate::service::demographic::care_visible::Listed;
use crate::service::response::ServiceResponse;
use crate::storage::access_projection::EhrSubject;
use crate::versioning::episode::EpisodeKey;

/// Each subject a read revealed, the access-log entries it writes: the EHRs
/// of a subject that has a record, with how many relationships were revealed
/// of it, and the `PERSON` of a subject that has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Revealed {
    /// The EHRs of the revealed subjects, with the relationships revealed.
    pub ehrs: Vec<(EhrId, u64)>,
    /// The revealed subjects that have no EHR here, by their `PERSON`.
    pub persons: Vec<Uuid>,
}

/// What a read of one relationship answers, with each subject a care
/// relationship revealed.
///
/// The read writes one access record per revealed subject.
#[derive(Debug, Clone)]
pub struct RelationshipRead {
    /// What the read serves.
    pub body: ServiceResponse,
    /// Each subject it revealed; `None` for a relationship that is no care
    /// relationship.
    pub care: Option<Revealed>,
}

impl FerroEhrService {
    /// The `PERSON` that declares `subject`, with the episodes of its care.
    ///
    /// They are the episodes the stored care relationships of that person name,
    /// live or ended; `None` and no episode when no `PERSON` declares it.
    ///
    /// # Errors
    /// `service_overloaded` (`503`) when a store cannot be read.
    pub(crate) async fn stored_episodes_of(
        &self,
        subject: Option<EhrSubject>,
    ) -> Result<(Option<Uuid>, BTreeSet<EpisodeKey>), ServiceError> {
        let person = match subject {
            Some(subject) => self.grants.person_of(&subject).await?,
            None => None,
        };
        let Some(person) = person else {
            return Ok((None, BTreeSet::new()));
        };
        let rows = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            store::care_of_subject(&mut conn, person).await?
        };
        let episodes = care_of(&rows)
            .iter()
            .filter_map(|care| care.episode().map(|episode| episode.key))
            .collect();
        Ok((Some(person), episodes))
    }

    /// The subject and the provider of the care relationship the head of
    /// `vo_id` holds, read in one indexed statement.
    ///
    /// # Errors
    /// `404` when the head holds none; `503` when the store cannot be read.
    pub(super) async fn care_held(&self, vo_id: VoId) -> Result<(Uuid, ProviderKey), ServiceError> {
        let held = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            store::care_of_holders(&mut conn, &[vo_id.0])
                .await?
                .into_iter()
                .find_map(|(subject, facts)| facts.into_iter().next().map(|fact| (subject, fact)))
        };
        held.and_then(|(person, row)| Listed::of(person, &row))
            .map(|listed| (listed.person, listed.provider))
            .ok_or_else(|| not_care(vo_id))
    }
}

impl Listed {
    /// The care relationship `row` of the subject `person`; `None` for a
    /// fact of another kind.
    pub(super) fn of(person: Uuid, row: &FactRow) -> Option<Self> {
        match (&row.kind, &row.value) {
            (FactKind::UnderCareOf, FactValue::Care(care)) => Some(Self {
                holder: row.holder,
                person,
                provider: care.provider.clone(),
            }),
            _ => None,
        }
    }
}

/// The `404` of `vo_id`, which holds no care relationship.
pub(super) fn not_care(vo_id: VoId) -> ServiceError {
    ServiceError::not_found(
        Missing::VersionedObject,
        format!("care relationship {vo_id}"),
    )
}
