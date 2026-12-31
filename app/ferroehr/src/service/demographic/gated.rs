// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit of a direct party or relationship write (#6257): judged on one
//! gate read of the party pool and committed in one guarded statement after
//! its access record, with no lock: the version keys and the tip the gate read
//! found arbitrate, and a moved tip is judged again. The wire is the
//! Demographic API of ITS-REST Release-1.1.0, whose status, `ETag`,
//! `If-Match` and deleted-read semantics mirror the EHR group. No openEHR
//! spec governs how a commit is run against the database: our own design.

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::demographic::precondition::Precondition;
use crate::service::demographic::validate::Container;
use crate::service::response::{ResourceMeta, ServiceResponse};
use crate::service::version_update::{HeaderTags, WriteRequest};
use crate::service::write::{Materials, Resolved, first_attempt};
use crate::storage::version_repo::gate::{self, Prior, Target};
use crate::storage::version_repo::guarded::{Guard, PartySync};
use crate::storage::version_repo::placement::TipRow;
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::Body;
use crate::versioning::change::{Change, Committed, Write, WriteEnvelope};
use crate::versioning::lifecycle::state::DELETED;
use crate::versioning::object_version_id::object_version_id;

impl FerroEhrService {
    /// Commits the first version of a new demographic object of `kind` from
    /// `request`, as part of `container`; `description` is the audit's
    /// description and `change` builds the version from the body it stores
    /// and its envelope. The committed version and the body it serves, `None`
    /// when the commit rewrites it.
    ///
    /// # Errors
    /// The checks' refusals ([`Self::demographic_write_checks`]), the
    /// offload's and the commit's.
    pub(super) async fn commit_direct_create(
        &self,
        (kind, container): (Kind, Option<Container>),
        mut request: WriteRequest<Body>,
        description: &'static str,
        change: impl FnOnce(Body, WriteEnvelope) -> Change,
    ) -> Result<(Committed, Option<Body>), ServiceError> {
        let tags = std::mem::take(&mut request.tags);
        // The caller's request merges with the server rules, BOTH halves the
        // committal headers carry: the `UPDATE_AUDIT` attributes and the
        // VERSION `lifecycle_state` ("whatever is provided it MUST be merged
        // with the default VERSION and `VERSION.audit_details` attributes on
        // commit runtime", ITS-REST overview `Requests_and_responses.md`
        // §"openehr-version and openehr-audit-details").
        let Resolved {
            audit, envelope, ..
        } = self
            .demographic_write_checks(
                kind,
                &request,
                container,
                (change_type::CREATION, description),
            )
            .await?;
        // The large media go to the blob store before a connection is held.
        let (body, served) = self
            .demographic_stored((kind, None, true), request.data)
            .await?;
        // A create judged again can only follow a moved requirement of its own new
        // object, which nothing else writes, so it keeps no copy.
        let materials = Materials::once((change(body, envelope), audit));
        let materials = &materials;
        let committed = self
            .on_party_pool(self.commit_gated(&self.demographic_pool, tags, move || {
                async move |conn| {
                    let gate = gate::party(conn, None).await?;
                    self.ensure_party_gate_policy_held().await?;
                    let (now, revisions) = (gate.now, gate.revisions);
                    let (_, prior) = gate.split();
                    let (create, audit) = materials.take_first()?;
                    Ok(Write::new(None, create, audit)
                        .at(now)
                        .guarded(self.party_guard(None, prior, revisions)))
                }
            }))
            .await??;
        Ok((committed, served))
    }

    /// Commits `request` as a new version of the demographic object `vo_id`
    /// of `kind`, as part of `container`: a missing object or one of another
    /// kind is `404`, then `precondition` is judged against the tip, then a
    /// deleted tip is `404`, then the body checks; `description` is the
    /// audit's description. The committed version and the body it serves,
    /// `None` when the commit rewrites it.
    ///
    /// # Errors
    /// The refusals in that order, the offload's and the commit's.
    pub(super) async fn commit_direct_update(
        &self,
        ((kind, vo_id), container): ((Kind, VoId), Option<Container>),
        precondition: Precondition,
        mut request: WriteRequest<Body>,
        description: &'static str,
    ) -> Result<(Committed, Option<Body>), ServiceError> {
        let tags = std::mem::take(&mut request.tags);
        let checked = self
            .demographic_write_checks(
                kind,
                &request,
                container,
                (change_type::MODIFICATION, description),
            )
            .await;
        // A valid body's large media go to the blob store before a connection is held.
        let (body, served) = self
            .demographic_stored((kind, Some(vo_id), checked.is_ok()), request.data)
            .await?;
        let (resolved, unchecked) = checked.map_or_else(
            |error| (None, Some(error)),
            |resolved| (Some(resolved), None),
        );
        // An update a later attempt judges again commits on the new tip only when it
        // names no preceding version, so only such a one keeps a copy.
        let materials = Materials::new((body, resolved), precondition.names_none());
        let unchecked = std::sync::Mutex::new(unchecked);
        let (materials, unchecked, precondition) = (&materials, &unchecked, &precondition);
        let committed = self
            .on_party_pool(self.commit_gated(&self.demographic_pool, tags, move || {
                async move |conn| {
                    let (target, prior, revisions) =
                        judged(conn, (kind, vo_id), precondition).await?;
                    self.ensure_party_gate_policy_held().await?;
                    live_tip(&target, (kind, vo_id), precondition)?;
                    if let Some(error) = first_attempt(unchecked) {
                        return Err(error);
                    }
                    let (
                        body,
                        Some(Resolved {
                            audit, envelope, ..
                        }),
                    ) = materials.take()?
                    else {
                        return Err(ServiceError::exception(format!(
                            "an unchecked {} update reached its write",
                            kind.as_str()
                        )));
                    };
                    let change = Change::modify(vo_id, kind, body, None, None, envelope);
                    let write = Write::new(None, change, audit);
                    Ok(self.guarded(write, target, (prior, revisions)))
                }
            }))
            .await??;
        Ok((committed, served))
    }

    /// The tip of the demographic object `vo_id` of `kind` an update under
    /// `precondition` follows, judged on one gate read as
    /// [`Self::commit_direct_update`] judges it: a missing object or one of
    /// another kind is `404`, then the precondition, then a deleted tip is
    /// `404`.
    ///
    /// # Errors
    /// The refusals in that order, and the read's storage error.
    pub(super) async fn update_tip(
        &self,
        (kind, vo_id): (Kind, VoId),
        precondition: &Precondition,
    ) -> Result<TipRow, ServiceError> {
        let (target, ..) = self
            .on_party_pool(async {
                let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
                judged(&mut conn, (kind, vo_id), precondition).await
            })
            .await??;
        self.ensure_party_gate_policy_held().await?;
        live_tip(&target, (kind, vo_id), precondition).cloned()
    }

    /// Commits the logical delete of the demographic object `vo_id` of
    /// `kind` as a new `523|deleted|` version (RM common master06 §Logical
    /// Deletion); `precondition` (the `If-Match`, else the path version) is
    /// judged against the tip, and `description` is the audit's
    /// description. The deleted version's `ETag`/`Location` metadata.
    ///
    /// # Errors
    /// `404` for a missing object or one of another kind, the precondition's
    /// refusal, the refusal of a tip already deleted, and the commit's.
    pub(super) async fn commit_direct_delete(
        &self,
        (kind, vo_id): (Kind, VoId),
        precondition: Precondition,
        request: WriteRequest,
        description: &'static str,
    ) -> Result<ServiceResponse, ServiceError> {
        Box::pin(self.commit_delete((kind, vo_id), precondition, request, (description, false)))
            .await
    }

    /// Commits the logical delete of the party `vo_id` of `kind`, with the
    /// delete of each standalone relationship whose source it is in the same
    /// CONTRIBUTION (#7251): the gate read finds them, so a party with none is
    /// deleted as [`Self::commit_direct_delete`] deletes it.
    ///
    /// # Errors
    /// As [`Self::commit_direct_delete`].
    pub(super) async fn commit_party_delete(
        &self,
        (kind, vo_id): (Kind, VoId),
        precondition: Precondition,
        request: WriteRequest,
    ) -> Result<ServiceResponse, ServiceError> {
        Box::pin(self.commit_delete((kind, vo_id), precondition, request, ("PARTY delete", true)))
            .await
    }

    /// The delete of [`Self::commit_direct_delete`], whose gate read finds the
    /// relationships the delete retires when `retiring`.
    async fn commit_delete(
        &self,
        (kind, vo_id): (Kind, VoId),
        precondition: Precondition,
        request: WriteRequest,
        (description, retiring): (&'static str, bool),
    ) -> Result<ServiceResponse, ServiceError> {
        let found: std::sync::OnceLock<Vec<VoId>> = std::sync::OnceLock::new();
        let (request_ref, precondition_ref) = (&request, &precondition);
        let found_ref = &found;
        let committed = self
            .on_party_pool(self.commit_gated(
                &self.demographic_pool,
                HeaderTags::default(),
                move || {
                    async move |conn| {
                        let (request, precondition) = (request_ref, precondition_ref);
                        let (target, prior, revisions) = if retiring {
                            let (gate, sourced) =
                                gate::party_statement::party_retiring(conn, vo_id).await?;
                            if !sourced.is_empty() {
                                // NOTE: our own design (#7251), a party with relationships of its own is
                                // deleted with them in a set, so this single write stops here.
                                found_ref.get_or_init(|| sourced);
                                return Err(ServiceError::exception(
                                    "a party delete found relationships to retire with it",
                                ));
                            }
                            split_judged(gate, (kind, vo_id), precondition)?
                        } else {
                            judged(conn, (kind, vo_id), precondition).await?
                        };
                        self.ensure_party_gate_policy_held().await?;
                        deletable(&target, (kind, vo_id), precondition)?;
                        let audit = self.commit_audit(
                            request.audit.as_ref(),
                            change_type::DELETED,
                            description,
                        )?;
                        let change = Change::delete(vo_id, kind, None)
                            .stated(request.lifecycle_text.as_ref());
                        let write = Write::new(None, change, audit);
                        Ok(self.guarded(write, target, (prior, revisions)))
                    }
                },
            ))
            .await?;
        let sourced = found.into_inner().unwrap_or_default();
        let committed = match committed {
            Err(_) if !sourced.is_empty() => {
                return Box::pin(self.commit_retiring_delete(
                    (kind, vo_id),
                    precondition,
                    request,
                    sourced,
                ))
                .await;
            }
            other => other?,
        };
        Ok(ServiceResponse::deleted(ResourceMeta::new(
            String::new(),
            object_version_id(vo_id, &committed.creating_system_id, committed.tree),
        )))
    }

    /// Commits the logical delete of the party `vo_id` of `kind` with the
    /// delete of each of `retired`, the standalone relationships whose source
    /// it is, in one CONTRIBUTION (#7251); `precondition` is judged against
    /// the tip as [`Self::commit_direct_delete`] judges it.
    ///
    /// # Errors
    /// As [`Self::commit_direct_delete`].
    pub(super) async fn commit_retiring_delete(
        &self,
        (kind, vo_id): (Kind, VoId),
        precondition: Precondition,
        request: WriteRequest,
        retired: Vec<VoId>,
    ) -> Result<ServiceResponse, ServiceError> {
        let (target, ..) = self
            .on_party_pool(async {
                let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
                judged(&mut conn, (kind, vo_id), &precondition).await
            })
            .await??;
        self.ensure_party_gate_policy_held().await?;
        let tip = deletable(&target, (kind, vo_id), &precondition)?;
        let tree = crate::versioning::object_version_id::TreeId::from_columns(
            tip.trunk_version,
            tip.branch_number,
            tip.branch_version,
        );
        let audit =
            self.commit_audit(request.audit.as_ref(), change_type::DELETED, "PARTY delete")?;
        let relationship = self.commit_audit(
            request.audit.as_ref(),
            change_type::DELETED,
            "PARTY_RELATIONSHIP delete",
        )?;
        let text = request.lifecycle_text.as_ref();
        let mut set = vec![(
            audit.clone(),
            Change::delete(vo_id, kind, Some(tree)).stated(text),
        )];
        set.extend(retired.into_iter().map(|container| {
            (
                relationship.clone(),
                Change::delete(container, Kind::PartyRelationship, None).stated(text),
            )
        }));
        let committed = crate::party_binding::protect::retire::retiring(
            vec![vo_id.0],
            self.commit_party_set(&audit, set, Vec::new(), None),
        )
        .await?;
        let version = committed
            .versions
            .iter()
            .find(|version| version.vo_id == vo_id)
            .ok_or_else(|| {
                ServiceError::exception(format!(
                    "the CONTRIBUTION of a {} delete landed no version of it",
                    kind.as_str()
                ))
            })?;
        Ok(ServiceResponse::deleted(ResourceMeta::new(
            String::new(),
            object_version_id(vo_id, &version.creating_system_id, version.tree),
        )))
    }

    /// The deletion of each live standalone relationship whose source is the
    /// party `vo_id`, for the deletion of that party by a SCIM client.
    ///
    /// A policy relationship, such as one naming whom the party acts for, stays
    /// ([`Self::without_policy`]). It gives nobody access: it is reached through the
    /// party's login key, which the deletion retires.
    ///
    /// # Errors
    /// A storage failure.
    pub(super) async fn relationships_ended(
        &self,
        vo_id: VoId,
    ) -> Result<Vec<Change>, ServiceError> {
        let sourced: Vec<VoId> = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            crate::storage::party_source::relationships_of(&mut conn, vo_id, None, true)
                .await?
                .into_iter()
                .map(|held| held.container)
                .collect()
        };
        Ok(self
            .without_policy(vo_id, sourced)
            .await?
            .into_iter()
            .map(|relationship| Change::delete(relationship, Kind::PartyRelationship, None))
            .collect())
    }

    /// `parties`, which the end of the access of the party `vo_id` ends too, without
    /// the policy parties among them: those are an administrator's to end, so each
    /// stays as it is and is reported.
    ///
    /// # Errors
    /// A storage failure.
    pub(super) async fn without_policy(
        &self,
        vo_id: VoId,
        mut parties: Vec<VoId>,
    ) -> Result<Vec<VoId>, ServiceError> {
        if parties.is_empty() || !self.binding.names_policy() {
            return Ok(parties);
        }
        let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
        for kept in crate::party_binding::policy_mark::marked_among(&mut conn, &parties).await? {
            parties.retain(|party| *party != kept);
            tracing::warn!(
                party = %vo_id,
                %kept,
                "the access of a party ended, and it keeps a policy party that only an \
                 administrator ends"
            );
        }
        Ok(parties)
    }

    /// `write` of the existing `target` guarded, placed and marked as its
    /// gate read found it, with `prior`, what it found of the versions before,
    /// and the policy and definition revisions it read.
    fn guarded(
        &self,
        write: Write,
        target: Target,
        (prior, revisions): (Prior, Option<(i64, i64)>),
    ) -> Write {
        write
            .guarded(self.party_guard(target.head, prior, revisions))
            .object_marked(target.restricted)
            .placed(target.placement)
    }

    /// What a direct write's guarded statement requires and takes: the head
    /// `head` its gate read found (`None` for a create), the key-space gate
    /// when a binding mapping is configured, and the policy and definition
    /// `revisions` it read through the clinical door, unchanged (#6252);
    /// `prior` is what the gate read found of the versions before it.
    fn party_guard(&self, head: Option<i32>, prior: Prior, revisions: Option<(i64, i64)>) -> Guard {
        Guard {
            expected_head: head,
            policy: revisions.map(|(policy, _)| policy),
            definitions: revisions.map(|(_, definitions)| definitions),
            party: Some(Box::new(PartySync {
                key_space: !self.binding.is_empty(),
                reverse: None,
                prior,
            })),
            ..Guard::default()
        }
    }
}

/// The target of a direct write of the object `vo_id` of `kind`, read on
/// `conn` with what its gate read found of the versions before it and the
/// revisions it read through the clinical door, once `precondition` names its
/// tip in full.
///
/// # Errors
/// [`ServiceError::NotFound`] as [`addressed`], the precondition's refusal
/// and the read's storage error.
async fn judged(
    conn: &mut sqlx::PgConnection,
    (kind, vo_id): (Kind, VoId),
    precondition: &Precondition,
) -> Result<Judged, ServiceError> {
    split_judged(
        gate::party(conn, Some(vo_id)).await?,
        (kind, vo_id),
        precondition,
    )
}

/// What a direct write's gate read found: its target, the versions before and
/// the revisions it read through the clinical door.
type Judged = (Target, Prior, Option<(i64, i64)>);

/// What [`judged`] makes of the gate read `gate`.
///
/// # Errors
/// As [`judged`].
fn split_judged(
    gate: gate::PartyGate,
    (kind, vo_id): (Kind, VoId),
    precondition: &Precondition,
) -> Result<Judged, ServiceError> {
    let revisions = gate.revisions;
    let (target, prior) = gate.split();
    let target = addressed(target, kind, vo_id)?;
    if let Some(tip) = target.placement.tip.as_ref() {
        precondition.check_full(vo_id, tip)?;
    }
    Ok((target, prior, revisions))
}

/// The target of a direct write of `kind` its gate read found, when it is
/// an object of that kind belonging to no EHR.
///
/// # Errors
/// [`ServiceError::NotFound`] when the object holds no version, is of
/// another kind or belongs to an EHR.
fn addressed(target: Option<Target>, kind: Kind, vo_id: VoId) -> Result<Target, ServiceError> {
    target
        .filter(|target| {
            target
                .placement
                .tip
                .as_ref()
                .is_some_and(|tip| tip.ehr_id.is_none() && tip.kind == kind.as_str())
        })
        .ok_or_else(|| missing(kind, vo_id))
}

/// The tip of `target`, the object `vo_id` of `kind`, an update under
/// `precondition` follows.
///
/// # Errors
/// [`ServiceError::NotFound`] when the object holds no version or its tip is
/// deleted, and the precondition's refusal.
fn live_tip<'t>(
    target: &'t Target,
    (kind, vo_id): (Kind, VoId),
    precondition: &Precondition,
) -> Result<&'t TipRow, ServiceError> {
    let tip = target
        .placement
        .tip
        .as_ref()
        .ok_or_else(|| missing(kind, vo_id))?;
    precondition.check_tree(tip)?;
    if tip.lifecycle_state == DELETED {
        return Err(ServiceError::not_found(
            Missing::VersionedObject,
            format!("{} {vo_id} is deleted", kind.as_str()),
        ));
    }
    Ok(tip)
}

/// The tip of `target`, the object `vo_id` of `kind`, that a delete under
/// `precondition` supersedes.
///
/// # Errors
/// The `404` of no such object, the `400` of one already deleted, and
/// [`ServiceError::VersionConflict`] when the tip is at another version.
fn deletable<'t>(
    target: &'t Target,
    (kind, vo_id): (Kind, VoId),
    precondition: &Precondition,
) -> Result<&'t TipRow, ServiceError> {
    let tip = target
        .placement
        .tip
        .as_ref()
        .ok_or_else(|| missing(kind, vo_id))?;
    if tip.lifecycle_state == DELETED {
        return Err(ServiceError::precondition(format!(
            "{} {vo_id} is already deleted",
            kind.as_str()
        )));
    }
    // A stale preceding version is a VERSION MISMATCH: the wire arm answers
    // `409` and echoes the latest `version_uid` in `ETag`
    // (`responses/409_PERSON_with_uid_based_id.yaml`).
    precondition.check_tree(tip)?;
    Ok(tip)
}

/// The `404` of a direct write whose target is no object of `kind`.
pub(super) fn missing(kind: Kind, vo_id: VoId) -> ServiceError {
    ServiceError::not_found(
        Missing::VersionedObject,
        format!("{} {vo_id}", kind.as_str()),
    )
}
