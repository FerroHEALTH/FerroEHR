// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ITEM_TAG` CRUD on the `item_tag` table.
//!
//! It is a RELEASED ITS-REST 1.1.0 surface (23 dedicated operations plus the
//! two wrapper headers, added by SPECITS-77; ITS-REST overview
//! `Amendment_record.md` §Release-1.1.0). Server support for
//! it is optional — "If the server does not support `ITEM_TAGs`, these headers
//! will also be unsupported" (overview `Requests_and_responses.md` §item-tag
//! headers) — and this server supports it.
//!
//! Spec: RM `ITEM_TAG`
//! (`docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.common.item_tag.adoc`
//! — `target: UID_BASED_ID` "may be a `VERSIONED_OBJECT<T>` or a `VERSION<T>`",
//! `owner_id: OBJECT_REF`, the invariants `Inv_key_valid` / `Inv_value_valid`;
//! RM ehr `ehr.adoc` `EHR.tags`: "Tag target values can only be within the
//! same EHR") and ITS-REST overview `Requests_and_responses.md` §item-tag
//! headers (identity: "uniquely identified by their `key` and `target_path`
//! pair"; container vs specific-VERSION targets are distinct). `PUT …/tags`
//! is a full-collection replace of the ADDRESSED collection — the container's
//! or one VERSION's, never both. The `item_tag`
//! table SQL is spec-silent (storage seam — our own design).

use std::collections::BTreeSet;

use openehr_base::prelude::{
    HierObjectId, ObjectId, ObjectRef, ObjectRefData, ObjectVersionId, UidBasedId,
};
use openehr_base::v1_3::base_types::identification::lexical::composite_ids_equal;
use openehr_its::rest::generated::common::UpdateItemTag;
use openehr_rm::prelude::ItemTag;
use sqlx::PgPool;

use crate::db::acquire::acquire;
use crate::error::refusal::Missing;
use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::version_update::HeaderTags;
use crate::storage::access_facts::{RefusedVersions, judges_each_version, refused_versions};
use crate::storage::tag_repo::{NewTag, TagRow};
use crate::versioning::change::Committed;
use crate::versioning::object_version_id::{
    UidAddress, VersionIdError, components, hier_object_id, version_id,
};
use crate::versioning::person::refuse_tagging_others;

impl FerroEhrService {
    /// `GET /ehr/{ehr_id}/tags` — the tags in an EHR, optionally filtered, of
    /// the targets the caller may read.
    ///
    /// # Errors
    /// [`ServiceError`] if the tag listing fails.
    pub async fn ehr_tags_get(
        &self,
        ehr_id: EhrId,
        key: Option<&str>,
        value: Option<&str>,
        target_path: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        // The released 404 trigger ("when an EHR with `ehr_id` does not
        // exist", 404_unknown_ehr_id) — an unknown EHR is 404, never an
        // empty 200 list; an EXISTING EHR with no matching tags is [].
        crate::storage::ehr_repo::require_processable_ehr(&mut *acquire(&self.pool).await?, ehr_id)
            .await?;
        let rows = crate::storage::tag_repo::list_tags(
            &self.pool,
            Some(ehr_id),
            None,
            key,
            value,
            target_path,
        )
        .await?;
        let targets: Vec<VoId> = rows.iter().map(|row| row.target_vo_id).collect();
        let served = crate::storage::access_facts::served_objects(
            &mut *acquire(&self.pool).await?,
            &targets,
            crate::system_log::access_context::access_delay_enforced_on(ehr_id),
        )
        .await?;
        // A tag of one version is served with that version, which may state another
        // template than the latest.
        let versions: Vec<VoId> = rows
            .iter()
            .filter(|row| row.target_version.is_some() && served.contains(&row.target_vo_id))
            .map(|row| row.target_vo_id)
            .collect();
        let refused = self.refused_targets(ehr_id, &versions).await?;
        let readable = |row: &TagRow| {
            served.contains(&row.target_vo_id)
                && row
                    .target_version
                    .as_deref()
                    .is_none_or(|tail| !refused.named(row.target_vo_id, tail))
        };
        rows.iter()
            .filter(|row| readable(row))
            .map(|r| Self::stored_item_tag(ehr_id, r))
            .collect::<Result<Vec<_>, _>>()
    }

    /// The versions of `targets`, objects of `ehr_id`, the running request may not
    /// read; none, and no statement, where no rule reads the object.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    async fn refused_targets(
        &self,
        ehr_id: EhrId,
        targets: &[VoId],
    ) -> Result<RefusedVersions, ServiceError> {
        if targets.is_empty() || !judges_each_version(Some(ehr_id)) {
            return Ok(RefusedVersions::default());
        }
        let mut conn = acquire(&self.pool).await?;
        Ok(refused_versions(&mut conn, targets).await?)
    }

    /// Tags on one target object (a COMPOSITION or `EHR_STATUS`). The caller
    /// runs [`Self::ensure_tag_target`] first — this reads the collection of
    /// an already-verified target (an existing target with no tags is an
    /// empty list, never an error).
    ///
    /// NOTE (supersession): a CONTAINER-addressed tag survives every new version
    /// of its target and a VERSION-addressed tag stays pinned to the version it
    /// names, migrated by nothing — the two arities are the point of
    /// `ITEM_TAG.target`, a `UID_BASED_ID` that "may be a `VERSIONED_OBJECT<T>`
    /// or a `VERSION<T>`" (RM common
    /// `UML/classes/org.openehr.rm.common.item_tag.adoc` §Attributes), and RM ehr
    /// `master04-ehr_package.adoc` §Tags forbids a commit from touching tags at
    /// all ("they do not cause re-versioning of the content"). Our own design.
    ///
    /// # Errors
    /// [`ServiceError::Database`] if the tag listing fails.
    pub(in crate::service) async fn target_tags(
        &self,
        ehr_id: EhrId,
        target_vo_id: VoId,
        target_version: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let rows = crate::storage::tag_repo::list_tags(
            &self.pool,
            Some(ehr_id),
            Some((target_vo_id, target_version)),
            None,
            None,
            None,
        )
        .await?;
        rows.iter()
            .map(|r| Self::stored_item_tag(ehr_id, r))
            .collect::<Result<Vec<_>, _>>()
    }

    /// Replace the **whole** tag collection of a target with the posted set,
    /// returning the target's tags after — `PUT` full-collection semantics
    ///: tags omitted from the body are removed, and an empty list
    /// clears all tags on the target.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the EHR does not exist or the target
    /// versioned object is not in this EHR; [`ServiceError::Unprocessable`]
    /// when a tag violates `Inv_key_valid` / `Inv_value_valid` or the set holds
    /// one identity twice;
    /// [`ServiceError::VersionConflict`] when `if_match` names another state
    /// of the collection than [`tags_state`] gives it;
    /// [`ServiceError::Restricted`] as [`refuse_tagging_others`];
    /// [`ServiceError::Database`] on a storage failure.
    pub(in crate::service) async fn replace_tags(
        &self,
        ehr_id: EhrId,
        target_vo_id: VoId,
        target_version: Option<&ObjectVersionId>,
        target_type: &str,
        tags: &[UpdateItemTag],
        if_match: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        crate::storage::ehr_repo::require_processable_ehr(&mut *acquire(&self.pool).await?, ehr_id)
            .await?;
        let target_version = self
            .ensure_tag_target(ehr_id, target_vo_id, target_version, target_type)
            .await?;
        refuse_tagging_others(
            &self.pool,
            target_vo_id,
            named_version(target_version.as_ref())?,
        )
        .await?;
        let target_version = target_version.as_ref();
        let new_tags = accepted_tags(
            tags,
            target_type,
            (target_vo_id, target_version),
            &ehr_owner_ref(ehr_id),
        )?;
        self.replace_collection(
            &self.pool,
            Some(ehr_id),
            (target_vo_id, tag_target_tail(target_version)),
            &new_tags,
            if_match,
            |row| Self::stored_item_tag(ehr_id, row),
        )
        .await
    }

    /// Replaces the tags of `target`, a container or one of its versions, with
    /// `new_tags` in one recorded transaction on `pool`.
    ///
    /// Both domains replace a collection so: `scope` is the EHR, `None` for a
    /// party, and `item` reads a stored row as its `ITEM_TAG`.
    ///
    /// # Errors
    /// [`ServiceError::VersionConflict`] when `if_match` names another state of
    /// the collection than [`tags_state`] gives it, and a storage failure.
    pub(in crate::service) async fn replace_collection(
        &self,
        pool: &PgPool,
        scope: Option<EhrId>,
        (target, version): (VoId, Option<&str>),
        new_tags: &[NewTag<'_>],
        if_match: Option<&str>,
        item: impl Fn(&TagRow) -> Result<ItemTag, ServiceError> + Send,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let mut conn = self.recorded_conn(pool).await?;
        let mut tx = conn.begin().await?;
        if let Some(expected) = if_match {
            let standing =
                crate::storage::tag_repo::locked_tags(&mut tx, scope, target, version).await?;
            let standing = standing.iter().map(&item).collect::<Result<Vec<_>, _>>()?;
            ensure_state(expected, &standing)?;
        }
        // The replace RETURNS the stored collection (list order), so the
        // response never re-reads the rows the transaction just wrote.
        let stored =
            crate::storage::tag_repo::replace_tags(&mut tx, scope, target, version, new_tags)
                .await?;
        // Read before the commit, so nothing that fails here answers a stored list as an error.
        let stored = stored.iter().map(&item).collect::<Result<Vec<_>, _>>()?;
        self.commit_recorded(
            tx,
            &crate::system_log::recorder::WriteFacts::default(),
            Vec::new(),
        )
        .await?;
        Ok(stored)
    }

    /// Writes the item `tags` a direct write brought in its headers beside the
    /// version `committed` of it, in the write's own transaction `tx`: the
    /// `VERSIONED_OBJECT`'s collection and the VERSION's, each replaced whole.
    ///
    /// The version and its tags are then stored together or not at all. The target
    /// is the object the write just judged, so no guard reads it again.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] when a tag violates `Inv_key_valid` or
    /// `Inv_value_valid`, or a list holds one identity twice; the storage and
    /// identifier faults of the write.
    pub(in crate::service) async fn store_header_tags(
        &self,
        tx: &mut sqlx::PgConnection,
        (ehr_id, committed): (Option<EhrId>, &Committed),
        tags: &HeaderTags,
    ) -> Result<(), ServiceError> {
        if tags.is_empty() {
            return Ok(());
        }
        let owner = match ehr_id {
            Some(ehr_id) => ehr_owner_ref(ehr_id),
            None => party_owner_ref(&self.effective_system_id())?,
        };
        let (vo_id, kind) = (committed.vo_id, committed.kind.as_str());
        let version = version_id(vo_id, &committed.creating_system_id, committed.tree)?;
        for (target, list) in [(None, &tags.object), (Some(&version), &tags.version)] {
            let Some(list) = list else {
                continue;
            };
            let accepted = accepted_tags(list, kind, (vo_id, target), &owner)?;
            crate::storage::tag_repo::replace_tags(
                tx,
                ehr_id,
                vo_id,
                tag_target_tail(target),
                &accepted,
            )
            .await?;
        }
        Ok(())
    }

    /// The tag-target guard: the addressed versioned object must exist in
    /// THIS EHR ("Tag target values can only be within the same EHR" — RM ehr
    /// `ehr.adoc` `EHR.tags`), its stored kind must match the route family
    /// (a COMPOSITION route must not tag an `EHR_STATUS` container), and a
    /// VERSION-addressed target must name an existing version, which it answers
    /// under its stored identifier ([`tagged_version`]). The `item_tag` table is
    /// deliberately FK-less, so these checks live here.
    async fn ensure_tag_target(
        &self,
        ehr_id: EhrId,
        target_vo_id: VoId,
        target_version: Option<&ObjectVersionId>,
        target_type: &str,
    ) -> Result<Option<ObjectVersionId>, ServiceError> {
        let not_found = || {
            ServiceError::not_found(
                Missing::VersionedObject,
                format!(
                    "tag target {target_vo_id} does not exist in EHR {ehr_id} \
                     (tag targets can only be within the same EHR)"
                ),
            )
        };
        let Some((owner, kind, restricted)) =
            crate::storage::version_repo::meta::vo_owner_kind(&self.pool, target_vo_id).await?
        else {
            return Err(not_found());
        };
        if owner != Some(ehr_id) || kind != target_type {
            return Err(not_found());
        }
        // NOTE: GDPR Art. 18(2) (`docs/law/eu/gdpr/text.html`), the tags of an object are data
        // about it, read and written only while its processing is not restricted.
        if restricted {
            return Err(ServiceError::restricted(&format!(
                "versioned object {target_vo_id}"
            )));
        }
        let Some(addressed) = target_version else {
            return Ok(None);
        };
        let version = tagged_version(&self.pool, target_vo_id, addressed).await?;
        let refused = self.refused_targets(ehr_id, &[target_vo_id]).await?;
        if tag_target_tail(Some(&version)).is_some_and(|tail| refused.named(target_vo_id, tail)) {
            return Err(ServiceError::not_found(
                Missing::ObjectVersion,
                format!("tag target version {}", addressed.value()),
            ));
        }
        Ok(Some(version))
    }

    /// Delete a target collection's tags by key. The wire addresses tags by
    /// `key` alone while the `ITEM_TAG` identity is the (`key`, `target_path`)
    /// pair — so this is a SET delete: every tag under the key in the
    /// addressed collection goes (ITS-REST `Requests_and_responses.md`
    /// §item-tag headers; the Release-1.1.0 tag routes carry no path
    /// selector).
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when no such tag exists on the target;
    /// [`ServiceError::Restricted`] as [`refuse_tagging_others`];
    /// [`ServiceError::Database`] on a storage failure.
    pub(in crate::service) async fn delete_tag(
        &self,
        ehr_id: EhrId,
        target_vo_id: VoId,
        target_version: Option<&ObjectVersionId>,
        target_type: &str,
        key: &str,
    ) -> Result<(), ServiceError> {
        // The target guard runs on the DELETE too: the released 404 trigger
        // covers "when the `uid_based_id` does not exist", the collection is
        // EHR-scoped ("owned by EHR identified by `ehr_id`"), and the route
        // family is kind-checked — a composition-route DELETE must not touch
        // an EHR_STATUS container's tags (adjudicated).
        let target_version = self
            .ensure_tag_target(ehr_id, target_vo_id, target_version, target_type)
            .await?;
        refuse_tagging_others(
            &self.pool,
            target_vo_id,
            named_version(target_version.as_ref())?,
        )
        .await?;
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await?;
        let deleted = crate::storage::tag_repo::delete_tag(
            &mut tx,
            Some(ehr_id),
            target_vo_id,
            tag_target_tail(target_version.as_ref()),
            key,
        )
        .await?;
        self.commit_tag_delete(tx, deleted, key).await
    }

    /// Commit `tx`, the delete of the item tag `key` in either domain, or
    /// answer `404` when it deleted no tag (`item_tag.adoc`).
    ///
    /// # Errors
    /// [`ServiceError::not_found`] when no tag `key` was deleted, and the
    /// errors of [`Self::commit_recorded`].
    pub(in crate::service) async fn commit_tag_delete(
        &self,
        tx: crate::system_log::reservation::RecordedTx<'_>,
        deleted: bool,
        key: &str,
    ) -> Result<(), ServiceError> {
        if !deleted {
            return Err(ServiceError::not_found(
                Missing::VersionedObject,
                format!("item tag {key:?}"),
            ));
        }
        self.commit_recorded(
            tx,
            &crate::system_log::recorder::WriteFacts::default(),
            Vec::new(),
        )
        .await
    }

    /// One stored tag row as the RM `ITEM_TAG` it is (`item_tag.adoc`): `key`,
    /// optional `value`/`target_path`, `target` as a bare `UID_BASED_ID` — a
    /// `HIER_OBJECT_ID` for a container target, an `OBJECT_VERSION_ID` for a
    /// VERSION target ("may be a `VERSIONED_OBJECT<T>` or a `VERSION<T>`") —
    /// and `owner_id` as the RM's `OBJECT_REF` to the owning EHR. The served
    /// bytes are then the generated canonical-JSON encoding of this instance,
    /// produced at the protocol edge.
    ///
    /// NOTE: `_type: "ITEM_TAG"` is on the wire, since the released
    /// `ItemTag.yaml` discriminator names it, and `target` is the RM's bare
    /// `UID_BASED_ID`, not the OAS's `OBJECT_REF` wrapper: where the wire
    /// projection and the released model disagree, the model decides.
    fn stored_item_tag(ehr_id: EhrId, row: &TagRow) -> Result<ItemTag, ServiceError> {
        // A stored row that does not construct is storage corruption, not a
        // client fault.
        ItemTag::new(
            row.key.clone(),
            row.value.clone(),
            tag_target(row)?,
            row.target_path.clone(),
            ehr_owner_ref(ehr_id),
        )
        .map_err(|e| ServiceError::internal("stored ITEM_TAG row", e))
    }
}

/// The state of one target's tag collection, the opaque text of its `ETag`: a
/// digest over each tag's `key`, `target_path` and `value`, whatever the order
/// of `tags`. An empty collection has a state too.
///
/// NOTE: ITS-REST 1.1.0 overview, "`ETag` and Last-Modified", lets a server add an `ETag` of its
/// own; no openEHR spec gives a tag collection one, since a tag has no version: our own design.
#[must_use]
pub fn tags_state(tags: &[ItemTag]) -> String {
    let mut parts: Vec<_> = tags
        .iter()
        .map(|tag| (tag.key(), tag.target_path(), tag.value()))
        .collect();
    parts.sort_unstable();
    // `Debug` quotes and escapes each text, so no two collections are written alike.
    crate::digest::sha256_hex(&format!("{parts:?}"))
}

/// Refuses a write whose `If-Match` value `expected` is not the state of the
/// `standing` collection (ITS-REST 1.1.0 overview, "If-Match and accidental
/// overwrites": a false condition MUST be `412`). `*` holds for any state (RFC
/// 9110 §13.1.1).
///
/// # Errors
/// [`ServiceError::VersionConflict`] for another state.
fn ensure_state(expected: &str, standing: &[ItemTag]) -> Result<(), ServiceError> {
    if expected == "*" || expected == tags_state(standing) {
        return Ok(());
    }
    Err(ServiceError::version_conflict(
        "the item tags of this object changed since they were read, so nothing was written",
    ))
}

/// The `ITEM_TAG.target` identifier of a stored tag row: "Identifier of target,
/// which may be a `VERSIONED_OBJECT<T>` or a `VERSION<T>`" (RM common
/// `UML/classes/org.openehr.rm.common.item_tag.adoc` §Attributes) — a
/// version-scoped tag names the `OBJECT_VERSION_ID`, an object-scoped one the
/// container's `HIER_OBJECT_ID`. Shared with the demographic tag surface
/// (`crate::service::demographic::tags`), which tags the same rows under a
/// different owner.
///
/// # Errors
/// [`VersionIdError`] when the stored `target_version` tail does not compose
/// with the target key into a well-formed `OBJECT_VERSION_ID` (BASE
/// `master05-identification_package.adoc` §Syntaxes) — the identifier is
/// refused rather than served malformed.
pub(in crate::service) fn tag_target(row: &TagRow) -> Result<UidBasedId, VersionIdError> {
    let target_vo_id = row.target_vo_id;
    Ok(match &row.target_version {
        Some(tail) => {
            let raw = format!("{target_vo_id}::{tail}");
            UidBasedId::ObjectVersionId(
                ObjectVersionId::new(raw.clone())
                    .map_err(|source| VersionIdError::Malformed { raw, source })?,
            )
        }
        // A bare container key is a UUID by type, so the conversion is total
        // (BASE §Syntaxes: `uid = iso_oid | uuid | internet_id`).
        None => UidBasedId::HierObjectId(HierObjectId::from(target_vo_id.0)),
    })
}

/// The `ITEM_TAG.owner_id` of an EHR-scoped tag: the RM's `OBJECT_REF` to the
/// owning EHR ("Identifier of owner object, such as EHR", RM common
/// `UML/classes/org.openehr.rm.common.item_tag.adoc` §Attributes; RM ehr
/// `ehr.adoc` `EHR.tags` scopes tag targets to that same EHR). One function so
/// the shape a tag is VALIDATED under and the shape it is SERVED under can
/// never drift apart.
fn ehr_owner_ref(ehr_id: EhrId) -> ObjectRef {
    ObjectRef::ObjectRef(ObjectRefData {
        namespace: "local".to_owned(),
        r#type: "EHR".to_owned(),
        id: ObjectId::HierObjectId(HierObjectId::from(ehr_id.0)),
    })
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
pub(in crate::service) fn party_owner_ref(system_id: &str) -> Result<ObjectRef, VersionIdError> {
    Ok(ObjectRef::ObjectRef(ObjectRefData {
        namespace: "local".to_owned(),
        r#type: "SYSTEM".to_owned(),
        id: ObjectId::HierObjectId(hier_object_id(system_id)?),
    }))
}

/// `target_path: ""` normalizes to ABSENT — one identity, not two.
///
/// RM `target_path` is 0..1 with no non-empty invariant, while the released
/// `ItemTagOf<T>` examples write `""`; under the (`key`, `target_path`)
/// identity those would be two tags. Our own normalization, shared by the EHR
/// and demographic families.
fn normalized_target_path(raw: Option<&str>) -> Option<&str> {
    raw.filter(|p| !p.is_empty())
}

/// The posted `tags` as the rows a replace of `target`'s collection stores.
///
/// Each is first made the `ITEM_TAG` the write would store, with the server's
/// own `target` and `owner`, so the RM judges it.
///
/// # Errors
/// [`ServiceError::Unprocessable`] when a tag breaks an RM invariant, and the
/// refusal of [`refuse_repeated_tag`].
pub(in crate::service) fn accepted_tags<'a>(
    tags: &'a [UpdateItemTag],
    target_type: &'a str,
    (vo_id, version): (VoId, Option<&ObjectVersionId>),
    owner: &ObjectRef,
) -> Result<Vec<NewTag<'a>>, ServiceError> {
    refuse_repeated_tag(tags)?;
    // A bare container key is a UUID by type, so the conversion is total (BASE
    // `master05-identification_package.adoc` §Syntaxes: `uid = iso_oid | uuid |
    // internet_id`).
    let target = match version {
        Some(version) => UidBasedId::ObjectVersionId(version.clone()),
        None => UidBasedId::HierObjectId(HierObjectId::from(vo_id.0)),
    };
    tags.iter()
        .map(|tag| {
            let target_path = normalized_target_path(tag.target_path.as_deref());
            ItemTag::new(
                tag.key.clone(),
                tag.value.clone(),
                target.clone(),
                target_path.map(str::to_owned),
                owner.clone(),
            )
            .map_err(|e| item_tag_refusal(&e))?;
            Ok(NewTag {
                target_type,
                key: &tag.key,
                value: tag.value.as_deref(),
                target_path,
            })
        })
        .collect()
}

/// Refuses a tag list that holds one `ITEM_TAG` twice.
///
/// NOTE: ITS-REST overview `Requests_and_responses.md` §"openehr-item-tag and
/// openehr-version-item-tag": the tags of one target "are uniquely identified by
/// their `key` and `target_path` pair", so a list with one pair twice is of no target.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the repeated key.
pub fn refuse_repeated_tag(tags: &[UpdateItemTag]) -> Result<(), ServiceError> {
    let mut seen = BTreeSet::new();
    for tag in tags {
        let target_path = normalized_target_path(tag.target_path.as_deref());
        if !seen.insert((tag.key.as_str(), target_path)) {
            return Err(ServiceError::content_invalid(
                Violation::new(format!(
                    "holds the key {:?} twice for one target_path; the tags of a target are \
                     uniquely identified by their key and target_path",
                    tag.key
                ))
                .with_path("ITEM_TAG"),
            ));
        }
    }
    Ok(())
}

/// The creating system and the trunk and branch numbers of `version`; `None` for a
/// container target.
///
/// # Errors
/// [`VersionIdError`] for an id outside its form.
fn named_version(
    version: Option<&ObjectVersionId>,
) -> Result<Option<(&str, (i32, i32, i32))>, VersionIdError> {
    version
        .map(|version| {
            components(version).map(|(_, tree)| (version.creating_system_id_str(), tree.columns()))
        })
        .transpose()
}

/// The version `addressed` names of the object `vo_id`, under the identifier it
/// is stored with.
///
/// The three parts together identify a VERSION (ITS-REST overview
/// `Resources.md` §Identifier types), compared without regard to case (BASE
/// master05 §"Composite Identifiers and Case"), so a tag is kept under the one
/// spelling the version is served with.
///
/// # Errors
/// [`ServiceError::NotFound`] when the object has no such version, or it was
/// created by another system than the one named;
/// [`ServiceError::Database`] on a storage failure.
pub(in crate::service) async fn tagged_version(
    pool: &PgPool,
    vo_id: VoId,
    addressed: &ObjectVersionId,
) -> Result<ObjectVersionId, ServiceError> {
    let (_, tree) = components(addressed)?;
    let (trunk, branch_number, branch_version) = tree.columns();
    let creating_system_id = crate::storage::version_repo::meta::version_creating_system(
        pool,
        vo_id,
        trunk,
        branch_number,
        branch_version,
    )
    .await?
    .filter(|stored| composite_ids_equal(stored, addressed.creating_system_id_str()))
    .ok_or_else(|| {
        ServiceError::not_found(
            Missing::ObjectVersion,
            format!("tag target version {}", addressed.value()),
        )
    })?;
    Ok(version_id(vo_id, &creating_system_id, tree)?)
}

/// Maps an
/// [`ItemTagError`](openehr_rm::v1_2::common::tags::item_tag_impl::ItemTagError)
/// to the ITS-REST 422 shape.
fn item_tag_refusal(
    err: &openehr_rm::v1_2::common::tags::item_tag_impl::ItemTagError,
) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!("item tag violates its RM invariants: {err}"))
            .with_path("ITEM_TAG")
            .with_source(err.clone()),
    )
}

// ── The ITS-REST tags call surface ────────────────────────────────────────────

impl FerroEhrService {
    /// `GET …/{uid_based_id}/tags` — the tags on one target object.
    ///
    /// # Errors
    /// [`ServiceError`] for a missing EHR or target (404-equivalent) or a
    /// failing tag listing.
    pub async fn target_tags_get(
        &self,
        an_ehr_id: EhrId,
        target: UidAddress,
        target_type: &str,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let (vo_id, version) = (target.vo_id, target.version);
        // The released 404 trigger — "when the `uid_based_id` does not
        // exist" — plus the EHR scope and the route-kind discipline
        // (adjudicated): the guard runs on the GET too; an existing
        // target with no tags stays an empty 200 list.
        let version = self
            .ensure_tag_target(an_ehr_id, vo_id, version.as_ref(), target_type)
            .await?;
        self.target_tags(an_ehr_id, vo_id, tag_target_tail(version.as_ref()))
            .await
    }

    /// `PUT …/{uid_based_id}/tags` — full-collection replace of a target's
    /// tags, returning the collection after the write. With `if_match`, the
    /// value of the request header, only over the collection it names.
    ///
    /// # Errors
    /// [`ServiceError`] for a missing EHR or target
    /// (404-equivalent), an invalid tag (422-equivalent), a collection in
    /// another state (412-equivalent), or a storage failure.
    pub async fn target_tags_replace(
        &self,
        an_ehr_id: EhrId,
        target: UidAddress,
        target_type: &str,
        tags: Vec<UpdateItemTag>,
        if_match: Option<&str>,
    ) -> Result<Vec<ItemTag>, ServiceError> {
        let (vo_id, version) = (target.vo_id, target.version);
        let version = version.as_ref();
        self.replace_tags(an_ehr_id, vo_id, version, target_type, &tags, if_match)
            .await
    }

    /// `DELETE …/{uid_based_id}/tags/{key}` — delete one tag by key.
    ///
    /// # Errors
    /// [`ServiceError`] for a missing tag
    /// (404-equivalent), or a storage failure.
    pub async fn target_tag_delete(
        &self,
        an_ehr_id: EhrId,
        target: UidAddress,
        target_type: &str,
        key: String,
    ) -> Result<(), ServiceError> {
        let (vo_id, version) = (target.vo_id, target.version);
        self.delete_tag(an_ehr_id, vo_id, version.as_ref(), target_type, &key)
            .await?;
        Ok(())
    }
}

/// The stored tag-target version tail — `creating_system_id::version_tree_id`,
/// verbatim (`UID_BASED_ID.extension`, BASE master05) — for a
/// VERSION-addressed target, or `None` for a container-addressed one.
pub(in crate::service) fn tag_target_tail(version: Option<&ObjectVersionId>) -> Option<&str> {
    version.map(ObjectVersionId::extension)
}
