// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Groups of a SCIM client as the demographic store holds them.
//!
//! A Group's `displayName` is its `PARTY_IDENTITY` and its `externalId` a
//! `DV_IDENTIFIER` in `details` under the client's group issuer (RM
//! demographic `master02-demographic_package.adoc` §Names and Addresses,
//! §Party Identification). A membership is a relationship whose source is
//! the member, since "`PARTY_RELATIONSHIPs` are stored as part of the data of
//! the `PARTY` designated as the source" (§Party Relationships) and the names
//! source and target "are otherwise neutral", stored one by one as a
//! `PARTY_RELATIONSHIP` of its own (draft access control package, The
//! Relationship Store, AC-7), so a membership change creates or deletes one
//! relationship and versions neither the `PERSON` nor the `GROUP` (#5220,
//! #7192). The target is the `GROUP` and the member a `PERSON`, never a
//! `ROLE`, since a membership carries no credentials
//! (`org.openehr.rm.demographic.role.adoc`). A Group's members are read from
//! `binding_membership`, the index of those relationships by target, as
//! `PARTY.reverse_relationships()` is a function of the repository rather
//! than an attribute of the version (`party.adoc`), and its version is its
//! `GROUP` head with the membership revision, which moves with every
//! membership change (RFC 7644 §3.14). Every member is a User of
//! the same client, so a client can neither place another client's people in
//! its Groups nor learn that they exist, and a Group is never a member. No
//! openEHR spec governs SCIM: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the commit interior carries the canonical \
              fragment the seam produced once; stored-content serving"
)]

use std::collections::BTreeSet;

use openehr_rm::draft::access_control::terminology::{GroupKind, Term};
use serde_json::Value;

use crate::db::acquire::acquire;
use crate::error::{ServiceError, Violation};
use crate::ids::VoId;
use crate::party_binding::GroupMapping;
use crate::party_binding::grants::capabilities::Capabilities;
use crate::party_binding::grants::operation::Operation;
use crate::party_binding::policy_mark::{TERMINOLOGY, coded};
use crate::party_binding::provisioned::{self, GroupClient, GroupFilter, GroupRow};
use crate::party_binding::rows::HeldMembership;
use crate::service::FerroEhrService;
use crate::service::demographic::mapped_write::{clear_mapped_value, name_coded};
use crate::service::demographic::support;
use crate::service::demographic::types::PartyKind;
use crate::service::demographic::user_write::{ScimCommit, UserWriteError};
use crate::storage::version_repo;
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::decoded;
use crate::versioning::change::{Change, WriteEnvelope};
use crate::versioning::lifecycle::state;
use crate::versioning::object_version_id::TreeId;

/// A Group of a SCIM client: its side-table row and its `GROUP`'s head.
#[derive(Debug, Clone)]
pub struct ProvisionedGroup {
    /// The side-table row: the id, the `displayName`, the state and the
    /// `externalId`.
    pub row: GroupRow,
    /// The Group's version: the head version's `OBJECT_VERSION_ID` and the
    /// membership revision, as `<uid>+<revision>`.
    pub version_uid: String,
    /// When the first version was committed.
    pub created: jiff::Timestamp,
    /// When the head version or the last membership change was committed.
    pub last_modified: jiff::Timestamp,
    /// The members' `PERSON` containers, in the order they joined.
    pub members: Vec<VoId>,
    /// The head version's canonical body.
    pub body: Value,
    /// The head version's tree id, which the next version names as the one it
    /// follows.
    pub(super) tree: TreeId,
}

impl ProvisionedGroup {
    /// Whether the Group is a care team: its `GROUP`'s `name`, its type (RM
    /// demographic `party.adoc`, `Type_valid`), is the coded `care_team` of
    /// the access control terminology, never read by archetype or path
    /// (#5617).
    #[must_use]
    pub fn care_team(&self) -> bool {
        self.body.get("name").and_then(coded).as_deref() == Some(GroupKind::CareTeam.code())
    }
}

/// One page of a client's Groups.
#[derive(Debug, Clone)]
pub struct GroupPage {
    /// How many Groups match in all.
    pub total: u64,
    /// The Groups of the page.
    pub groups: Vec<ProvisionedGroup>,
}

/// What a Group holds after a write: its `displayName`, its `externalId` and
/// its members.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupState {
    /// The `displayName`.
    pub display_name: String,
    /// The `externalId`, issued by the client (RFC 7643 §3.1).
    pub external_id: Option<String>,
    /// The members' `PERSON` containers.
    pub members: Vec<VoId>,
    /// Whether the Group is a care team: its `GROUP` carries
    /// the coded `care_team` as its `name` and each membership `member_of`
    /// (#5617). Set at its creation and never changed.
    pub care_team: bool,
}

/// The SCIM client a Group write is of.
#[derive(Debug, Clone, Copy)]
pub struct GroupWriter<'a> {
    /// The client, by its `binding_issuer`, with its group issuer.
    pub client: GroupClient<'a>,
    /// The `PARTY_REF.namespace` the `GROUP` and its members are named in.
    pub namespace: &'a str,
    /// The most members a Group holds (`[auth.scim] max_group_members`).
    pub max_members: usize,
}

impl FerroEhrService {
    /// The Group `id` of `client`, or `None` when the id names no live
    /// `GROUP` that client created.
    ///
    /// # Errors
    /// [`ServiceError`] on a storage failure.
    pub async fn provisioned_group(
        &self,
        client: GroupClient<'_>,
        id: VoId,
    ) -> Result<Option<ProvisionedGroup>, ServiceError> {
        let filter = GroupFilter {
            ids: vec![id.0],
            ..GroupFilter::default()
        };
        let page = self.provisioned_groups(client, &filter, 0, 1).await?;
        Ok(page.groups.into_iter().next())
    }

    /// The Groups of `client` matching `filter`, from the 0-based `offset`,
    /// at most `limit`, ordered by id.
    ///
    /// # Errors
    /// [`ServiceError`] on a storage failure, and an internal error when a
    /// Group's `GROUP` cannot be read back or the mapping names no group.
    pub async fn provisioned_groups(
        &self,
        client: GroupClient<'_>,
        filter: &GroupFilter,
        offset: u64,
        limit: u64,
    ) -> Result<GroupPage, ServiceError> {
        let page = (
            i64::try_from(offset).unwrap_or(i64::MAX),
            i64::try_from(limit).unwrap_or(i64::MAX),
        );
        let (total, rows) = {
            let mut conn = acquire(&self.demographic_pool).await?;
            provisioned::groups(&mut conn, client, filter, page).await?
        };
        let mut groups = Vec::with_capacity(rows.len());
        for row in rows {
            groups.push(self.group_of(row).await?);
        }
        Ok(GroupPage {
            total: total.unsigned_abs(),
            groups,
        })
    }

    /// Creates the Group `state` for the client of `writer`: one `GROUP` of
    /// the mapped group template, and a membership of each member, in one
    /// demographic CONTRIBUTION under the caller's committer, recorded as the
    /// client's.
    ///
    /// # Errors
    /// A `422` naming `members` when a member is no User of the client, is
    /// inactive or abandoned, or the members exceed `max_members`; the `422`
    /// of a body that does not fit its template even incomplete; the `409` of
    /// a `displayName` or `externalId` another Group holds; a storage failure.
    pub async fn provision_group(
        &self,
        writer: GroupWriter<'_>,
        state: GroupState,
    ) -> Result<ProvisionedGroup, ServiceError> {
        let mapping = self.scim_group_mapping()?;
        if state.care_team {
            require_care_writer()?;
        }
        let members = distinct(&state.members);
        if members.len() > writer.max_members {
            return Err(too_many(writer.max_members));
        }
        self.require_users(writer.client.binding_issuer, &members)
            .await?;
        let allocated = self.allocate_party_id();
        let id = allocated.id();
        let body = self.group_body(mapping, writer, None, &state).await?;
        let lifecycle = self.first_state(&body, mapping.template).await?;
        let body = decoded(Kind::Group, body, lifecycle == state::INCOMPLETE)?;
        let envelope = WriteEnvelope {
            lifecycle_state: Some(lifecycle),
            ..WriteEnvelope::default()
        };
        let mut changes = vec![Change::create_allocated(
            allocated,
            Kind::Group,
            body,
            envelope,
        )];
        if state.care_team {
            let organisation = acting_for()?;
            let membership = self
                .membership_body(
                    mapping.membership,
                    (("GROUP", id), ("ORGANISATION", organisation)),
                    writer.namespace,
                    true,
                )
                .await?;
            changes.push(membership_create(membership)?);
        }
        for member in &members {
            let change = self
                .membership_change(writer, (id, state.care_team), *member, true)
                .await?;
            changes.extend(change);
        }
        let commit = ScimCommit {
            created_group: Some(id),
            ..ScimCommit::new(writer.client.binding_issuer, change_type::CREATION)
        };
        self.commit_scim(commit, changes)
            .await
            .map_err(service_error)?;
        self.provisioned_group(writer.client, id)
            .await?
            .ok_or_else(|| {
                ServiceError::exception(format!(
                    "the Group {id} the SCIM client created is not found among its Groups"
                ))
            })
    }

    /// The change that adds (`join`) a membership of the `PERSON` `member` in
    /// the `GROUP` `group`, carrying `member_of` when the group is a care team
    /// (`care_team`), or deletes (`!join`) each it holds; none when it
    /// already holds what is asked. A deactivated `PERSON` keeps its care
    /// memberships, so a drop from it deletes them as from any other.
    ///
    /// RM common `master06-change_control_package.adoc` §Version Lifecycle
    /// draws no update of an `inactive` or `abandoned` version, so such a
    /// `PERSON` takes no membership.
    ///
    /// # Errors
    /// A `422` naming `members` for a join of a `PERSON` that is not
    /// `complete` or `incomplete`; a storage failure.
    pub(super) async fn membership_change(
        &self,
        writer: GroupWriter<'_>,
        (group, care_team): (VoId, bool),
        member: VoId,
        join: bool,
    ) -> Result<Vec<Change>, ServiceError> {
        let mapping = self.scim_group_mapping()?;
        let Some(current) = self.party_current(PartyKind::Person, member).await? else {
            return Ok(Vec::new());
        };
        if current.deleted {
            return Ok(Vec::new());
        }
        let lifecycle = self.head_lifecycle(member).await?;
        if join && !matches!(lifecycle.as_str(), state::COMPLETE | state::INCOMPLETE) {
            return Err(ServiceError::content_invalid(
                Violation::new(format!(
                    "the member {member} is not active: reactivate the User first, with active \
                     = true"
                ))
                .with_path("members"),
            ));
        }
        let held: Vec<VoId> = self
            .memberships_held(member, mapping.membership)
            .await?
            .into_iter()
            .filter(|held| held.group == group.0)
            .map(|held| held.relationship)
            .collect();
        if join {
            if !held.is_empty() {
                return Ok(Vec::new());
            }
            let membership = self
                .membership_body(
                    mapping.membership,
                    (("PERSON", member), ("GROUP", group)),
                    writer.namespace,
                    care_team,
                )
                .await?;
            return Ok(vec![membership_create(membership)?]);
        }
        Ok(held
            .into_iter()
            .map(|relationship| Change::delete(relationship, Kind::PartyRelationship, None))
            .collect())
    }

    /// The live memberships of the canonical membership `archetype` whose
    /// source is the party `member`.
    pub(super) async fn memberships_held(
        &self,
        member: VoId,
        archetype: &str,
    ) -> Result<Vec<HeldMembership>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(crate::party_binding::rows::memberships_of(&mut conn, member, archetype).await?)
    }

    /// The group mapping SCIM writes with.
    pub(super) fn scim_group_mapping(&self) -> Result<GroupMapping<'_>, ServiceError> {
        self.binding.group_mapping().ok_or_else(|| {
            ServiceError::exception(
                "the party mapping names no group template with its displayName and no \
                 membership archetype",
            )
        })
    }

    /// Refuses `members` unless each is a User of the client of
    /// `binding_issuer`: an unknown id, a Group and another client's User get
    /// the same answer.
    pub(super) async fn require_users(
        &self,
        binding_issuer: &str,
        members: &[VoId],
    ) -> Result<(), ServiceError> {
        if members.is_empty() {
            return Ok(());
        }
        let ids: Vec<uuid::Uuid> = members.iter().map(|member| member.0).collect();
        let today = crate::party_binding::source::today();
        let found: BTreeSet<uuid::Uuid> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            provisioned::users_among(&mut conn, binding_issuer, &ids, &today)
                .await?
                .into_iter()
                .collect()
        };
        match ids.iter().find(|id| !found.contains(id)) {
            Some(id) => Err(ServiceError::content_invalid(
                Violation::new(format!(
                    "the member {id} is no User of this client: a member is a User the same \
                     client provisioned, never a Group"
                ))
                .with_path("members"),
            )),
            None => Ok(()),
        }
    }

    /// The body of the `GROUP` holding the `displayName` and `externalId` of
    /// `state`: `head` (a new `GROUP` when `None`) with both written and
    /// everything else left as it is.
    pub(super) async fn group_body(
        &self,
        mapping: GroupMapping<'_>,
        writer: GroupWriter<'_>,
        head: Option<&Value>,
        state: &GroupState,
    ) -> Result<Value, ServiceError> {
        let template = mapping.template;
        let (display, external) = (mapping.display_name.path(), mapping.external_id.path());
        let issued = (
            writer.client.group_issuer,
            mapping.external_id.identifier_type(),
        );
        let mut values = vec![(
            display.to_owned(),
            self.mapped_text_value(template, display, &state.display_name, issued)
                .await?,
        )];
        if let Some(external_id) = &state.external_id {
            values.push((
                external.to_owned(),
                self.mapped_text_value(template, external, external_id, issued)
                    .await?,
            ));
        }
        let mut body = self.mapped_party_body(head, template, &values).await?;
        if state.external_id.is_none() {
            clear_mapped_value(&mut body, external, Some((issued.1, issued.0)));
        }
        if head.is_none() && state.care_team {
            name_coded(&mut body, GroupKind::CareTeam, "care team");
        }
        Ok(body)
    }

    /// The Group the side-table row `row` names, read from its `GROUP` and
    /// its live memberships.
    async fn group_of(&self, mut row: GroupRow) -> Result<ProvisionedGroup, ServiceError> {
        let version = self
            .load_party_version(PartyKind::Group, row.party, None, None)
            .await?;
        // The state is that of the body read, which may be newer than the row.
        row.lifecycle_state.clone_from(&version.lifecycle_state);
        let tree = version.tree;
        let read = support::live_response(row.party, version)?;
        let meta = read.meta.ok_or_else(|| {
            ServiceError::exception(format!("the GROUP {} has no current version", row.party))
        })?;
        let committed = meta.last_modified.ok_or_else(|| {
            ServiceError::exception(format!("the GROUP {} has no commit time", row.party))
        })?;
        let created = version_repo::meta::time_created(&self.demographic_pool, row.party)
            .await?
            .ok_or_else(|| {
                ServiceError::exception(format!("the GROUP {} has no first version", row.party))
            })?;
        let (members, revision) = {
            let mut conn = acquire(&self.demographic_pool).await?;
            (
                provisioned::group_members(&mut conn, row.party).await?,
                provisioned::group_revision(&mut conn, row.party).await?,
            )
        };
        let (revision, last_modified) = match revision {
            Some((revision, revised_at)) => (revision, committed.max(revised_at)),
            None => (0, committed),
        };
        Ok(ProvisionedGroup {
            members,
            row,
            version_uid: format!("{}+{revision}", meta.uid),
            created,
            last_modified,
            tree,
            body: read.body,
        })
    }

    /// The `version_lifecycle_state` code of the head of the party `id`.
    pub(super) async fn head_lifecycle(&self, id: VoId) -> Result<String, ServiceError> {
        version_repo::meta::current_demographic_meta(&self.demographic_pool, id)
            .await?
            .map(|meta| meta.lifecycle_state)
            .ok_or_else(|| ServiceError::exception(format!("the party {id} has no head")))
    }
}

/// Refuses a care-team Group's creation unless the caller holds the
/// `write_care_relationship` grant in force, which each of its memberships
/// needs too (#5617). Our own design.
pub(super) fn require_care_writer() -> Result<(), ServiceError> {
    if Capabilities::current().holds(Operation::WriteCareRelationship) {
        return Ok(());
    }
    Err(ServiceError::not_permitted(format!(
        "a care-team Group carries {TERMINOLOGY}::{} and makes each membership a care \
         relationship: only a client holding the {} grant creates one",
        GroupKind::CareTeam.code(),
        Operation::WriteCareRelationship
    )))
}

/// The `ORGANISATION` the caller's client acts for, which a care-team Group
/// it creates belongs to, so the memberships of the Group are written for
/// that provider (draft access control decision procedure, Writing
/// Relationships). Our own design.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) when the client acts for none.
fn acting_for() -> Result<VoId, ServiceError> {
    Capabilities::current()
        .client()
        .and_then(|client| client.provider.as_ref())
        .map(|provider| VoId(provider.party))
        .ok_or_else(|| {
            ServiceError::not_permitted(format!(
                "a care-team Group belongs to the provider its client acts for, and this client's \
                 ACTOR names none by an {} relationship",
                crate::party_binding::policy_mark::ACTS_FOR
            ))
        })
}

/// The first version of the membership `body`, a `PARTY_RELATIONSHIP` of its
/// own.
///
/// # Errors
/// The decode's refusal of a body that is no `PARTY_RELATIONSHIP`.
pub(super) fn membership_create(body: Value) -> Result<Change, ServiceError> {
    let body = decoded(Kind::PartyRelationship, body, false)?;
    Ok(Change::create(
        Kind::PartyRelationship,
        body,
        None,
        WriteEnvelope::default(),
    ))
}

/// `members` without repeats, in their first order.
pub(super) fn distinct(members: &[VoId]) -> Vec<VoId> {
    let mut seen = BTreeSet::new();
    members
        .iter()
        .copied()
        .filter(|member| seen.insert(*member))
        .collect()
}

/// The refusal of a Group past `max` members.
pub(super) fn too_many(max: usize) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!(
            "a Group holds at most {max} members ([auth.scim] max_group_members)"
        ))
        .with_path("members"),
    )
}

/// The service error a SCIM commit of a Group fails with: a Group write
/// counts against no deactivation bound.
pub(super) fn service_error(error: UserWriteError) -> ServiceError {
    match error {
        UserWriteError::Service(error) => error,
        limited @ UserWriteError::Limited { .. } => ServiceError::exception(limited.to_string()),
    }
}
