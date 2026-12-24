// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The demographic `ITEM_TAG` surface — the RM `common.item_tag` class applied
//! to parties (ehr-less: `ehr_id IS NULL`). The wire contract is RELEASED:
//! ITS-REST 1.1.0 publishes `demographic_tags_get` plus per-kind
//! `{person,agent,group,organisation,role}_tags_{get,update,delete}`
//! (SPECITS-77; the Demographic API's own lifecycle within the release is
//! DEVELOPMENT). The tag store is backed by the `item_tag` table via
//! `crate::storage::tag_repo` (storage owns the SQL — no openEHR spec governs
//! the storage, our own design); the RM `ITEM_TAG` invariants
//! (`Inv_key_valid`/`Inv_value_valid`) are judged through the one shared seam
//! `crate::service::ehr::tags::accepted_tags`, so this family and the EHR
//! family cannot drift apart.

use openehr_base::prelude::{ObjectId, ObjectRef, ObjectRefData, ObjectVersionId};
use openehr_its::rest::generated::common::UpdateItemTag;
use openehr_rm::prelude::ItemTag;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::demographic::types::PartyKind;
use crate::service::ehr::tags::{accepted_tags, ensure_state, tag_target_tail, tagged_version};
use crate::storage::tag_repo;
use crate::versioning::object_version_id::{VersionIdError, hier_object_id};

impl FerroEhrService {
    /// All demographic `ITEM_TAG`s (ehr-less), optionally filtered by
    /// key/value/target path.
    ///
    /// # Errors
    /// [`ServiceError`] on a storage/database fault reading the tag store.
    pub async fn demographic_tags_get(
        &self,
        key: Option<&str>,
        value: Option<&str>,
        target_path: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let rows = tag_repo::list_tags(&self.demographic_pool, None, None, key, value, target_path)
            .await?;
        let sid = self.effective_system_id();
        rows.iter()
            .map(|r| party_item_tag(&sid, r))
            .collect::<Result<Vec<_>, _>>()
    }

    /// The tags on one party target — the `VERSIONED_PARTY` container
    /// (`target_version: None`) or ONE of its VERSIONs (`Some(tail)`). The two
    /// are DISJOINT collections of the same `target_vo_id` (RM
    /// `common.item_tag` `ITEM_TAG.target`: "may be a `VERSIONED_OBJECT<T>` or
    /// a `VERSION<T>`"; the released dual-form `uid_based_id` on every
    /// demographic tag operation).
    pub(super) async fn party_tags(
        &self,
        vo_id: VoId,
        target_version: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let rows = tag_repo::list_tags(
            &self.demographic_pool,
            None,
            Some((vo_id, target_version)),
            None,
            None,
            None,
        )
        .await?;
        let sid = self.effective_system_id();
        rows.iter()
            .map(|r| party_item_tag(&sid, r))
            .collect::<Result<Vec<_>, _>>()
    }

    /// The `ITEM_TAG`s of the stored rows of a party's container and of the
    /// version a read serves, the version's `None` when the read names none
    /// (`versioned`).
    ///
    /// # Errors
    /// [`ServiceError`] for a stored row that does not construct.
    pub(super) fn party_tag_rows(
        &self,
        (container, version): (Vec<tag_repo::TagRow>, Vec<tag_repo::TagRow>),
        versioned: bool,
    ) -> Result<(Vec<ItemTag>, Option<Vec<ItemTag>>), ServiceError> {
        let sid = self.effective_system_id();
        let tags = |rows: &[tag_repo::TagRow]| {
            rows.iter()
                .map(|r| party_item_tag(&sid, r))
                .collect::<Result<Vec<_>, _>>()
        };
        let container = tags(&container)?;
        let version = versioned.then(|| tags(&version)).transpose()?;
        Ok((container, version))
    }

    /// The demographic tag-target guard, mirroring the EHR side
    /// (`service::ehr::tags::ensure_tag_target`): the addressed versioned
    /// object must exist AND be a party of the routed kind (a person route
    /// must not reach an agent's tags — the kind-checked-routes law), and a
    /// VERSION-addressed target must name an existing version, which it answers
    /// under its stored identifier ([`tagged_version`]). The released
    /// 404 trigger: `404_unknown_uid_based_id.yaml` — "returned when the
    /// `uid_based_id` does not exist".
    pub(super) async fn ensure_party_tag_target(
        &self,
        kind: PartyKind,
        vo_id: VoId,
        target_version: Option<&ObjectVersionId>,
    ) -> Result<Option<ObjectVersionId>, ServiceError> {
        let stored = crate::versioning::read::object_kind(&self.demographic_pool, vo_id).await?;
        if stored != Some(crate::service::demographic::support::kind_of(kind)) {
            return Err(ServiceError::not_found(
                Missing::VersionedObject,
                format!("tag target {} {vo_id}", kind.rm_type()),
            ));
        }
        match target_version {
            Some(version) => tagged_version(&self.demographic_pool, vo_id, version)
                .await
                .map(Some),
            None => Ok(None),
        }
    }

    /// Replace the whole tag collection of a party with the posted set (PUT
    /// full-collection semantics; an empty list clears all), judged as the EHR
    /// family's is ([`accepted_tags`]). An `if_match` that names another state of
    /// the collection is refused before the write.
    pub(super) async fn replace_party_tags(
        &self,
        kind: PartyKind,
        vo_id: VoId,
        target_version: Option<&ObjectVersionId>,
        tags: &[UpdateItemTag],
        if_match: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let target_version = self
            .ensure_party_tag_target(kind, vo_id, target_version)
            .await?;
        let target_version = target_version.as_ref();
        let new_tags = accepted_tags(
            tags,
            kind.rm_type(),
            (vo_id, target_version),
            &party_owner_ref(&self.effective_system_id())?,
        )?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await?;
        let version = tag_target_tail(target_version);
        let sid = self.effective_system_id();
        if let Some(expected) = if_match {
            let standing = tag_repo::locked_tags(&mut tx, None, vo_id, version).await?;
            let standing = standing
                .iter()
                .map(|r| party_item_tag(&sid, r))
                .collect::<Result<Vec<_>, _>>()?;
            ensure_state(expected, &standing)?;
        }
        // The replace RETURNS the stored collection (list order), so the
        // response never re-reads the rows the transaction just wrote.
        let stored = tag_repo::replace_tags(&mut tx, None, vo_id, version, &new_tags).await?;
        self.commit_recorded(
            tx,
            &crate::system_log::recorder::WriteFacts::default(),
            Vec::new(),
        )
        .await?;
        stored
            .iter()
            .map(|r| party_item_tag(&sid, r))
            .collect::<Result<Vec<_>, _>>()
    }

    /// Delete a target's tags by key (a SET delete over the `(key,
    /// target_path)` identities sharing the key, addressed to the container or
    /// ONE VERSION per the parsed `uid_based_id`). The target itself is gated
    /// first (`404_unknown_uid_based_id_or_key.yaml`: "the `uid_based_id` does
    /// not exist, or … the `ITEM_TAG` identified by the `key` does not exist");
    /// an unknown key on an existing target is the same `404`.
    pub(super) async fn delete_party_tag(
        &self,
        kind: PartyKind,
        vo_id: VoId,
        target_version: Option<&ObjectVersionId>,
        key: &str,
    ) -> Result<(), ServiceError> {
        let target_version = self
            .ensure_party_tag_target(kind, vo_id, target_version)
            .await?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await?;
        let deleted = tag_repo::delete_tag(
            &mut tx,
            None,
            vo_id,
            tag_target_tail(target_version.as_ref()),
            key,
        )
        .await?;
        self.commit_tag_delete(tx, deleted, key).await
    }
}

/// One stored demographic tag row as the RM `ITEM_TAG` it is
/// (`item_tag.adoc`): `key`, optional `value` and `target_path`, and `target` as
/// a bare `UID_BASED_ID`, a `HIER_OBJECT_ID` for a container target and an
/// `OBJECT_VERSION_ID` for a VERSION target ("may be a `VERSIONED_OBJECT<T>` or
/// a `VERSION<T>`"). This is the EHR sibling's shape; the released OAS
/// `ItemTag` schema's `OBJECT_REF` wrapper loses the conflict to the RM.
///
/// NOTE: `owner_id` follows the released examples' shape, an `OBJECT_REF`
/// `{namespace: local, type: SYSTEM}` whose `id` carries the server's configured
/// system identifier (every `schemas/demographic/ItemTagOf<T>.yaml` example); no
/// demographic class declares a `tags` containment, so the EHR side's `EHR.tags`
/// anchor has no analogue here.
///
/// # Errors
/// [`VersionIdError`] when the configured `system_id` or the stored tag target
/// is not a well-formed BASE identifier.
fn party_item_tag(system_id: &str, row: &tag_repo::TagRow) -> Result<ItemTag, ServiceError> {
    // A stored row that does not construct is storage corruption, not a client
    // fault.
    ItemTag::new(
        row.key.clone(),
        row.value.clone(),
        crate::service::ehr::tags::tag_target(row)?,
        row.target_path.clone(),
        party_owner_ref(system_id)?,
    )
    .map_err(|e| ServiceError::internal("stored ITEM_TAG row", e))
}

/// The `ITEM_TAG.owner_id` of a demographic (ehr-less) tag — the `OBJECT_REF`
/// `{namespace: local, type: SYSTEM}` of every released
/// `schemas/demographic/ItemTagOf<T>.yaml` example, whose `id` carries the
/// server's configured system identifier. One function so
/// the shape a tag is VALIDATED under is the shape it is SERVED under.
///
/// # Errors
/// [`VersionIdError`] when the configured `system_id` is not a well-formed
/// BASE identifier.
fn party_owner_ref(system_id: &str) -> Result<ObjectRef, VersionIdError> {
    Ok(ObjectRef::ObjectRef(ObjectRefData {
        namespace: "local".to_owned(),
        r#type: "SYSTEM".to_owned(),
        id: ObjectId::HierObjectId(hier_object_id(system_id)?),
    }))
}
