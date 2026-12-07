// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which care relationships a read may reveal, decided per subject (#6076).
//!
//! Draft access control package, ITS-REST Resources, Care Relationships:
//! "Every read of these resources is decided per subject it reveals: a
//! relationship of a subject whose record the caller may not read is left
//! out of a list, and its role and context are returned only to a caller
//! that may read the record or to the writer for its own provider." A
//! subject's record is each EHR whose subject reference names its `PERSON`,
//! judged by the access evaluator as a read of that EHR; a subject with no
//! EHR has no record a caller may read. The writer for its own provider is
//! an administrator or a caller holding `write_care_relationship` for the
//! relationship's provider. A relationship left out is never named: a list
//! omits it and a read of it answers `404`. No openEHR spec governs this:
//! our own design over the draft package.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the relationship body a read serves is the \
              canonical fragment the version read produced"
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use openehr_rm::draft::access_control::terminology::{CareRelationship, Term};
use serde_json::Value;
use uuid::Uuid;

use crate::access_eval::condition::current;
use crate::access_eval::procedure::Outcome;
use crate::access_eval::scope::Item;
use crate::aql::ir::{QueryIr, SelectValue};
use crate::aql::sql::reaches_care;
use crate::aql::sql::readers::CareRelationships;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::party_binding::derive::container;
use crate::party_binding::grants::caller::care_of::{self, ProviderKey};
use crate::party_binding::grants::caller::store;
use crate::party_binding::grants::caller::subject::declared_by;
use crate::party_binding::grants::capabilities::Capabilities;
use crate::party_binding::grants::operation::{Operation, PROVIDER};
use crate::party_binding::policy_mark::carries;
use crate::service::FerroEhrService;
use crate::service::demographic::care_relationship::{
    CareRead, RelationshipRead, Revealed, not_care,
};
use crate::service::query::request::QueryOutcome;
use crate::service::response::{RawServiceResponse, ReadBody, ServiceResponse};
use crate::storage::access_projection::EhrSubject;
use crate::versioning::object_version_id::{TreeId, UidAddress, parse_uid_based_id};
use crate::versioning::tree::Tree;

/// One care relationship a read may reveal: its versioned object, its
/// subject's `PERSON` and the provider in whose care it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// The relationship's version container.
    pub(crate) holder: Uuid,
    /// The subject's `PERSON`.
    pub(crate) person: Uuid,
    /// The provider in whose care it is.
    pub(crate) provider: ProviderKey,
}

/// The EHRs of each subject, by its `PERSON`; a subject with none is absent.
pub(crate) type Records = BTreeMap<Uuid, Vec<EhrId>>;

/// What a demographic query may serve of the care relationships: the gate
/// its statement applies, and the care relationships the running request may
/// read with the EHRs of their subjects, which name what a served one
/// reveals.
#[derive(Debug, Clone, Default)]
pub(crate) struct QueryCare {
    /// The gate the statement applies.
    pub(crate) gate: CareRelationships,
    /// The care relationships the request may read.
    visible: Vec<Listed>,
    /// The EHRs of each of their subjects.
    records: Records,
}

impl QueryCare {
    /// Adds to `outcome` each subject the care relationships among the
    /// containers `served` reveal: by its EHRs, or by its `PERSON` when it
    /// has none.
    ///
    /// # Errors
    /// As [`Self::revealed`].
    pub(crate) fn record(
        &self,
        outcome: &mut QueryOutcome,
        served: Option<&[Uuid]>,
    ) -> Result<(), ServiceError> {
        // NOTE: draft access control, ITS-REST Resources, Care Relationships, each subject a
        // served care relationship reveals gets the access record a care resource read writes.
        let revealed = self.revealed(served)?;
        outcome.served_ehrs.extend(
            revealed
                .ehrs
                .iter()
                .map(|(ehr, count)| (ehr.0.to_string(), *count)),
        );
        outcome
            .served_parties
            .extend(revealed.persons.iter().map(ToString::to_string));
        Ok(())
    }

    /// Each subject the care relationships among the containers `served`
    /// reveal, as a read of the care relationship resources records them.
    ///
    /// # Errors
    /// The fault of a statement that may serve care relationships and named
    /// none of the versions it served, which no access record could follow.
    fn revealed(&self, served: Option<&[Uuid]>) -> Result<Revealed, ServiceError> {
        if self.visible.is_empty() {
            return Ok(Revealed::default());
        }
        let Some(served) = served else {
            return Err(ServiceError::exception(
                "a demographic statement that may serve care relationships named no version it \
                 served"
                    .to_owned(),
            ));
        };
        let served: BTreeSet<Uuid> = served.iter().copied().collect();
        let hit: Vec<Listed> = self
            .visible
            .iter()
            .filter(|listed| served.contains(&listed.holder))
            .cloned()
            .collect();
        Ok(reveal(&hit, &self.records))
    }
}

impl FerroEhrService {
    /// The care relationships a demographic query of `ir` may serve: those
    /// the running request may read when `ir` binds a `PARTY_RELATIONSHIP`
    /// and its statement names the versions it served, and none when it
    /// cannot name them (`DISTINCT`, an aggregate), so every one it serves
    /// is recorded per subject.
    ///
    /// # Errors
    /// As [`Self::care_visible`].
    pub(crate) async fn query_care(&self, ir: &QueryIr) -> Result<QueryCare, ServiceError> {
        let names_versions = !ir.distinct
            && !ir
                .select
                .iter()
                .any(|column| matches!(column.value, SelectValue::Aggregate { .. }));
        if !reaches_care(ir) || !names_versions {
            return Ok(QueryCare::default());
        }
        let subjects = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            let persons = store::cared_persons(&mut conn).await?;
            store::care_of_subjects(&mut conn, &persons).await?
        };
        let listed: Vec<Listed> = subjects
            .iter()
            .flat_map(|(person, rows)| rows.iter().filter_map(|row| Listed::of(*person, row)))
            .collect();
        let (visible, records) = self.care_visible(listed).await?;
        Ok(QueryCare {
            gate: CareRelationships {
                readable: visible.iter().map(|listed| listed.holder).collect(),
            },
            visible,
            records,
        })
    }

    /// Of `rows`, those the running request may read, in their order, and the
    /// EHRs of each of their subjects.
    ///
    /// # Errors
    /// `503` when a store cannot be read, and the fail-closed fault of EHR
    /// settings that do not read.
    pub(super) async fn care_visible(
        &self,
        rows: Vec<Listed>,
    ) -> Result<(Vec<Listed>, Records), ServiceError> {
        let mut persons: Vec<Uuid> = rows.iter().map(|row| row.person).collect();
        persons.sort_unstable();
        persons.dedup();
        let records = self.subject_records(&persons).await?;
        let readable = self.readable_subjects(&persons, &records).await?;
        let visible = rows
            .into_iter()
            .filter(|row| readable.contains(&row.person) || self.writes_care_for(&row.provider))
            .collect();
        Ok((visible, records))
    }

    /// The EHRs whose subject reference names each of `persons`: its own
    /// reference in this CDR's namespace, in either case, and each record
    /// subject it declares, read on the party pool and then on the clinical
    /// pool, never both at once.
    async fn subject_records(&self, persons: &[Uuid]) -> Result<Records, ServiceError> {
        let owners = self.subject_references(persons).await?;
        let references: Vec<EhrSubject> = owners.keys().cloned().collect();
        let mut records = Records::new();
        for (subject, ehr) in
            crate::storage::subject_ehrs::ehrs_of_subjects(&self.pool, &references).await?
        {
            if let Some(person) = owners.get(&subject) {
                records.entry(*person).or_default().push(ehr);
            }
        }
        for ehrs in records.values_mut() {
            ehrs.sort_unstable();
            ehrs.dedup();
        }
        Ok(records)
    }

    /// The subject references that name each of `persons`, with the person
    /// each names: its own reference in this CDR's namespace, in either case,
    /// and each record subject it declares, read on the party pool and given
    /// back before this returns (draft decision procedure, Terms, the
    /// subject's `PERSON`).
    pub(super) async fn subject_references(
        &self,
        persons: &[Uuid],
    ) -> Result<BTreeMap<EhrSubject, Uuid>, ServiceError> {
        let declared = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            declared_by(&mut conn, persons).await?
        };
        let namespace = self.grants.namespace();
        let mut owners: BTreeMap<EhrSubject, Uuid> = BTreeMap::new();
        for person in persons {
            let id = person.to_string();
            owners.insert(EhrSubject::new(&*namespace, id.to_uppercase()), *person);
            owners.insert(EhrSubject::new(&*namespace, id), *person);
        }
        owners.extend(
            declared
                .into_iter()
                .map(|(person, subject)| (subject, person)),
        );
        Ok(owners)
    }

    /// The subjects of `persons` whose record the running request may read:
    /// each of their EHRs is admitted, as a read of that EHR is judged; every
    /// subject outside a request.
    async fn readable_subjects(
        &self,
        persons: &[Uuid],
        records: &Records,
    ) -> Result<BTreeSet<Uuid>, ServiceError> {
        let Some(access) = current() else {
            return Ok(persons.iter().copied().collect());
        };
        let mut readable = BTreeSet::new();
        for person in persons {
            let Some(ehrs) = records.get(person).filter(|ehrs| !ehrs.is_empty()) else {
                continue;
            };
            let mut admitted = true;
            for ehr in ehrs {
                let verdict = self.ehr_verdict(&access, *ehr).await?;
                admitted &= matches!(verdict.outcome(&Item::Ehr), Outcome::Admit);
            }
            if admitted {
                readable.insert(*person);
            }
        }
        Ok(readable)
    }

    /// Whether the running request writes care relationships for `provider`:
    /// an administrator, or a `write_care_relationship` grant naming it.
    fn writes_care_for(&self, provider: &ProviderKey) -> bool {
        crate::party_binding::protect::administrator(&self.binding)
            || Capabilities::current()
                .of(Operation::WriteCareRelationship)
                .any(|grant| grant.credentials().identifiers(PROVIDER).contains(provider))
    }

    /// The care relationship `address` names, its current version or the
    /// one it names, when the running request may read it; a body of `null`
    /// for a deleted one.
    ///
    /// # Errors
    /// `404` when it names no care relationship or one the request may not
    /// read; the refusals of [`Self::party_relationship_get_raw`].
    pub async fn care_relationship_get(
        &self,
        address: UidAddress,
    ) -> Result<CareRead<RawServiceResponse>, ServiceError> {
        let vo_id = address.vo_id;
        let read = self.party_relationship_get_raw(address, None).await?;
        only_care(vo_id, read)
    }

    /// The `VERSIONED_OBJECT` of the care relationship `vo_id`, when the
    /// running request may read it.
    ///
    /// # Errors
    /// As [`Self::care_relationship_get`].
    pub async fn versioned_care_relationship_get(
        &self,
        vo_id: VoId,
    ) -> Result<CareRead<ServiceResponse>, ServiceError> {
        only_care(vo_id, self.versioned_party_relationship_get(vo_id).await?)
    }

    /// The `REVISION_HISTORY` of the care relationship `vo_id`, when the
    /// running request may read it.
    ///
    /// # Errors
    /// As [`Self::care_relationship_get`].
    pub async fn care_relationship_revision_history(
        &self,
        vo_id: VoId,
    ) -> Result<CareRead<ServiceResponse>, ServiceError> {
        only_care(
            vo_id,
            self.party_relationship_revision_history(vo_id).await?,
        )
    }

    /// The `ORIGINAL_VERSION` `version` of the care relationship `vo_id`,
    /// when the running request may read it.
    ///
    /// # Errors
    /// As [`Self::care_relationship_get`].
    pub async fn care_relationship_version_get_by_id(
        &self,
        vo_id: VoId,
        version: TreeId,
    ) -> Result<CareRead<ServiceResponse>, ServiceError> {
        only_care(
            vo_id,
            self.party_relationship_version_get_by_id(vo_id, version)
                .await?,
        )
    }

    /// What the request may reveal of the relationship `vo_id`, decided on
    /// the stored body `data` it serves, or on its last version that holds
    /// data when it serves none; `None` when that is no care relationship.
    ///
    /// # Errors
    /// The `404` of a care relationship the request may not read; `503`
    /// when a store cannot be read.
    pub(super) async fn relationship_revealed(
        &self,
        vo_id: VoId,
        data: Option<&Value>,
    ) -> Result<Option<Revealed>, ServiceError> {
        let listed = match data.filter(|data| !data.is_null()) {
            Some(data) => care_of_body(vo_id, data)?,
            None => self.care_of_history(vo_id).await?,
        };
        self.care_decided(vo_id, listed).await
    }

    /// [`Self::relationship_revealed`] on the stored `body` a raw read
    /// serves, parsed only when its text names the `under_care_of` code.
    ///
    /// # Errors
    /// As [`Self::relationship_revealed`], and the fault of a stored body
    /// that does not parse.
    pub(super) async fn raw_relationship_revealed(
        &self,
        vo_id: VoId,
        body: &ReadBody,
    ) -> Result<Option<Revealed>, ServiceError> {
        let data = match body {
            ReadBody::Value(value) => Some(Cow::Borrowed(value)),
            // NOTE: our own design, the stored text is our own jsonb rendering, which escapes no
            // ASCII, so a body whose text lacks the code carries no care relationship.
            ReadBody::RawJson(text) if !names_care(text.bytes()) => return Ok(None),
            ReadBody::RawJson(_) => {
                Some(Cow::Owned(body.clone().into_value().map_err(|error| {
                    ServiceError::exception(format!("the stored relationship {vo_id}: {error}"))
                })?))
            }
        };
        self.relationship_revealed(vo_id, data.as_deref()).await
    }

    /// What the request may reveal of the relationship `vo_id` as an
    /// object, decided on its head's fact or, for a head that holds none, on
    /// its last version that holds data; `None` when that is no care
    /// relationship.
    ///
    /// # Errors
    /// As [`Self::relationship_revealed`].
    pub(super) async fn relationship_object_revealed(
        &self,
        vo_id: VoId,
    ) -> Result<Option<Revealed>, ServiceError> {
        if !self.ever_care(vo_id).await? {
            return Ok(None);
        }
        let listed = match self.care_held(vo_id).await {
            Ok((person, provider)) => Some(Listed {
                holder: vo_id.0,
                person,
                provider,
            }),
            Err(ServiceError::NotFound(_)) => self.care_of_history(vo_id).await?,
            Err(other) => return Err(other),
        };
        self.care_decided(vo_id, listed).await
    }

    /// Whether the relationship `vo_id` is a care relationship the running
    /// request may not read, which a write answers as a missing one, before
    /// its precondition: neither a refusal nor an `ETag` tells a caller the
    /// reads hide it from that it exists.
    ///
    /// # Errors
    /// `503` when a store cannot be read.
    pub(super) async fn care_hidden(&self, vo_id: VoId) -> Result<bool, ServiceError> {
        // NOTE: draft access control, ITS-REST Resources, Care Relationships, a relationship the
        // caller may not read is answered as one that does not exist, on a write too (#7216).
        match self.relationship_object_revealed(vo_id).await {
            Ok(_) => Ok(false),
            Err(ServiceError::NotFound(_)) => Ok(true),
            Err(other) => Err(other),
        }
    }

    /// Whether a version of the relationship `vo_id` ever named the
    /// `under_care_of` code, read in one indexed statement.
    async fn ever_care(&self, vo_id: VoId) -> Result<bool, ServiceError> {
        let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
        Ok(crate::storage::party_heads::names_care(&mut conn, vo_id.0).await?)
    }

    /// The subjects `listed` reveals, or the `404` of a relationship the
    /// running request may not read; `None` when `listed` is none.
    async fn care_decided(
        &self,
        vo_id: VoId,
        listed: Option<Listed>,
    ) -> Result<Option<Revealed>, ServiceError> {
        let Some(listed) = listed else {
            return Ok(None);
        };
        let (visible, records) = self.care_visible(vec![listed]).await?;
        if visible.is_empty() {
            return Err(not_care(vo_id));
        }
        Ok(Some(reveal(&visible, &records)))
    }

    /// The care relationship the last version of `vo_id` that holds data
    /// states, read from its revision history newest first; `None` when
    /// that version states none, or no version holds data.
    async fn care_of_history(&self, vo_id: VoId) -> Result<Option<Listed>, ServiceError> {
        if !self.ever_care(vo_id).await? {
            return Ok(None);
        }
        let history = self.relationship_revision_history(vo_id).await?;
        let items = history
            .get("items")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for item in items.iter().rev() {
            let Some(uid) = item.pointer("/version_id/value").and_then(Value::as_str) else {
                continue;
            };
            let Some(tree) = parse_uid_based_id(uid)?.tree() else {
                continue;
            };
            let version = self.relationship_version(vo_id, tree).await?;
            if let Some(data) = version.get("data").filter(|data| !data.is_null()) {
                return care_of_body(vo_id, data);
            }
        }
        Ok(None)
    }
}

/// `read`, the read of a relationship, when it is a care relationship.
///
/// # Errors
/// The `404` of a relationship that is no care relationship.
fn only_care<B>(vo_id: VoId, read: RelationshipRead<B>) -> Result<CareRead<B>, ServiceError> {
    match read.care {
        Some(revealed) => Ok(CareRead {
            body: read.body,
            revealed,
        }),
        None => Err(not_care(vo_id)),
    }
}

/// Each subject `visible` reveals, by the EHRs `records` holds for it, with
/// how many of its relationships were revealed, or by its `PERSON` when it
/// has none.
pub(crate) fn reveal(visible: &[Listed], records: &Records) -> Revealed {
    let mut counts: BTreeMap<Uuid, u64> = BTreeMap::new();
    for row in visible {
        let count = counts.entry(row.person).or_insert(0);
        *count = count.saturating_add(1);
    }
    let mut revealed = Revealed::default();
    for (person, count) in counts {
        match records.get(&person).filter(|ehrs| !ehrs.is_empty()) {
            Some(ehrs) => revealed.ehrs.extend(ehrs.iter().map(|ehr| (*ehr, count))),
            None => revealed.persons.push(person),
        }
    }
    revealed
}

/// Whether the stored text `bytes` names the `under_care_of` code.
fn names_care(bytes: &[u8]) -> bool {
    let code = CareRelationship::UnderCareOf.code().as_bytes();
    bytes.windows(code.len()).any(|window| window == code)
}

/// The care relationship the stored body `data` of `vo_id` states; `None`
/// when it carries no `under_care_of` code.
///
/// # Errors
/// The `404` of a body that carries the code and names no subject or no
/// provider, which no read may reveal.
pub(super) fn care_of_body(vo_id: VoId, data: &Value) -> Result<Option<Listed>, ServiceError> {
    let care = CareRelationship::UnderCareOf;
    if !carries(data, care.terminology(), care.code()) {
        return Ok(None);
    }
    let person = data
        .pointer_text("/source/id/value")
        .and_then(|id| container(&id));
    match (person, care_of::provider(data)) {
        (Some(person), Ok(provider)) => Ok(Some(Listed {
            holder: vo_id.0,
            person,
            provider,
        })),
        _ => Err(not_care(vo_id)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Only a stored text that names the `under_care_of` code is read
    /// further, and only a body that carries it is a care relationship.
    #[test]
    fn only_the_care_code_makes_a_care_relationship() {
        assert!(names_care(br#"{"code_string":"under_care_of"}"#));
        assert!(!names_care(br#"{"code_string":"acts_for"}"#));
        let other = json!({ "_type": "PARTY_RELATIONSHIP",
            "name": { "_type": "DV_TEXT", "value": "under care of" } });
        assert_eq!(
            care_of_body(VoId(Uuid::nil()), &other).expect("no care relationship"),
            None
        );
        let unnamed = json!({ "_type": "PARTY_RELATIONSHIP",
            "name": { "_type": "DV_CODED_TEXT", "value": "under care of",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                    "code_string": "under_care_of" } } });
        assert!(
            matches!(
                care_of_body(VoId(Uuid::nil()), &unnamed),
                Err(ServiceError::NotFound(_))
            ),
            "a care relationship that names no subject or provider is revealed to no one"
        );
    }
}
