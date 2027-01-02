// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHR operations: EHR create (by id and minted), the subject lookup, the
//! EHR reads, and the folder-hierarchy reads the `EHR` wire body needs.
//!
//! Spec: arch-overview `master06-design_of_the_ehr.adoc` §The EHR (EHR root,
//! `system_id`, `EHR_ACCESS`, `EHR_STATUS`, directory, folders,
//! `time_created`) and RM ehr `master04-ehr_package.adoc` §EHR Creation /
//! §Folders. The EHR-table and folder-membership SQL is a storage seam
//! (no openEHR spec governs the schema — our own design).

use crate::error::refusal::Missing;
use crate::ids::EhrId;
use crate::service::response::{ResourceMeta, ServiceResponse};
use crate::service::version_update::WriteRequest;
use crate::system_log::event::{
    AccessDomain, AuditEvent, EventActionCode, EventOutcome, ObjectClass,
};
use openehr_base::prelude::{ArchetypeId, HierObjectId, ObjectId, ObjectRef, ObjectRefData};
use openehr_rm::prelude::{Archetyped, DvText, DvTextData, Ehr, EhrStatus, PartySelf};
use uuid::Uuid;

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::content::Content;
use crate::service::ehr::create_commit::Creating;
use crate::service::ehr::doubt::told;
use crate::service::ehr::read_ahead::EhrAhead;
use crate::service::write::Materials;
use crate::storage::access_facts::judges_each_version;
use crate::storage::ehr_repo::readable_folders_changed_at;
use crate::storage::version_repo::ehr_create::NewEhr;
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::Body;
use crate::versioning::object_version_id::hier_object_id;

impl FerroEhrService {
    /// Create an EHR (with the given id), its initial `EHR_STATUS`, and its
    /// `EHR_ACCESS`, all committed under **one** CONTRIBUTION — RM ehr master04
    /// §EHR Creation: "the result should be a root EHR object, an EHR Status
    /// object, and an EHR Access object … created and committed in a
    /// Contribution". Shared by `POST /ehr` and `PUT /ehr/{ehr_id}`.
    ///
    /// `request` carries the client's `openehr-version` and
    /// `openehr-audit-details` request-header metadata: EHR creation commits
    /// change-controlled content, so the ITS-REST merge MUST applies exactly as
    /// it does to a COMPOSITION write (overview `Requests_and_responses.md`
    /// §"openehr-version and openehr-audit-details").
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] when the supplied `EHR_STATUS` is
    /// structurally invalid, or a committal `change_type`/`lifecycle_state`
    /// is outside its openEHR terminology group;
    /// [`ServiceError::BadRequest`] when a committal `change_type` is a legal
    /// group code that contradicts a creation (only `249|creation|` commits a
    /// first version); [`ServiceError::Conflict`] when the EHR already
    /// exists or the subject already owns another EHR (`ehr_subject_uq`, kept
    /// in sync by [`Self::sync_ehr_subject`] → 409, ITS-REST `409_EHR.yaml`;
    /// CNF `create_ehr-two_ehrs_same_patient`); `access-refreshing` for a
    /// moved policy or a raised access fence; `service_overloaded` when the
    /// access decision on the new EHR cannot read the party store or every
    /// attempt found what it was judged on moved;
    /// [`ServiceError::Database`] on a storage failure.
    pub(in crate::service) async fn commit_new_ehr(
        &self,
        ehr_id: EhrId,
        request: WriteRequest<Body>,
    ) -> Result<ServiceResponse<Ehr>, ServiceError> {
        // The supplied EHR_STATUS must be a structurally valid RM instance
        // before the EHR is created (CNF master06 §Test Data Sets INVALID
        // class 2); one in a draft state may lack values (RM common master06
        // §Incomplete Content). A valid status's large media go to the blob
        // store before a connection is held.
        let incomplete = request.may_lack_values();
        let mut stored_status = request.data;
        let promoted = super::status::SubjectColumns::of_body(&stored_status)?;
        self.accept_body(
            Kind::EhrStatus,
            (None, None),
            &mut stored_status,
            incomplete,
        )
        .await??;

        // The creation commit's AUDIT_DETAILS, built BEFORE the transaction so
        // an illegal client `change_type` refuses without a storage round trip.
        // `from_update` constrains the code to `249|creation|`: a create commits
        // a first version (RM common master06 §Contributions).
        let audit = self.commit_audit(
            request.audit.as_ref(),
            change_type::CREATION,
            "EHR creation",
        )?;

        let subject = promoted.subject();
        self.judge_created_ahead(ehr_id, subject.as_ref()).await?;
        let committed = self
            .commit_created(Creating {
                ehr_id,
                audit: &audit,
                new_ehr: NewEhr {
                    // NOTE: arch master06 §System Identity, EHR.system_id is recorded at creation
                    // and immutable thereafter, so the stored value is the configuration's now.
                    system_id: self.effective_system_id(),
                    columns: promoted.sync(self.care_subject_digest(subject.as_ref())),
                },
                subject: subject.clone(),
                materials: Materials::new(
                    (
                        stored_status,
                        request.lifecycle_state,
                        request.lifecycle_text,
                    ),
                    true,
                ),
            })
            .await?;
        let time_created = committed.time_committed;

        // The EHR is created with the settings-less default EHR_ACCESS
        // (default-open); seed the access cache so the first EHR-scoped request
        // is a hit, not a DB miss (the access gate runs on every such request).
        self.prewarm_ehr_access_open(ehr_id, subject).await;

        // The RM `EHR` wire body is built from the commit results rather than
        // re-read through `ehr_read`: the version identities are in
        // `Committed`, `time_created` came back from the INSERT, and a fresh EHR
        // indexes no folder hierarchy. It is stashed so a
        // `Prefer: return=representation` response needs no re-read.
        let body = self.ehr_object_from_committed(ehr_id, time_created, &committed.versions)?;
        self.created_ehr_repr.insert(ehr_id, body.clone()).await;
        let meta = ResourceMeta::new(ehr_id.to_string(), ehr_id.to_string())
            .with_last_modified(time_created);
        Ok(ServiceResponse::new(body, meta))
    }

    /// Assembles the RM `EHR` wire body for a just-created EHR from the
    /// CONTRIBUTION commit results, with no storage reads.
    ///
    /// The status and access version identities come from the
    /// [`Committed`](crate::versioning::change::Committed) rows (RM ehr master04
    /// §EHR Creation), the status ref carries its `OBJECT_VERSION_ID` (master06
    /// §Distributed Versioning), and a fresh EHR has no `directory` or `folders`
    /// (RM ehr master04 §Folders, 0..1). Both this and [`Self::ehr_read`] go
    /// through [`ehr_object`], so they cannot drift apart.
    ///
    /// # Errors
    /// [`ServiceError::Internal`] when the commit results carry no `EHR_STATUS`
    /// or no `EHR_ACCESS` version — both are 1..1 on `EHR` (see [`ehr_object`]),
    /// and EHR creation commits both, so this cannot happen on the create path.
    fn ehr_object_from_committed(
        &self,
        ehr_id: EhrId,
        time_created: jiff::Timestamp,
        committed: &[crate::versioning::change::Committed],
    ) -> Result<Ehr, ServiceError> {
        let vo_of = |kind: Kind| committed.iter().find(|c| c.kind == kind).map(|c| c.vo_id.0);
        ehr_object(
            &self.effective_system_id(),
            ehr_id,
            vo_of(Kind::EhrStatus),
            vo_of(Kind::EhrAccess),
            time_created,
            &[],
        )
    }

    /// [`Self::ehr_read`] for the EHR `found` by a subject of `namespace`
    /// ([`Self::ehr_id_for_subject`]), which the caller judges first.
    ///
    /// # Errors
    /// [`ServiceError`] when no EHR was found (404-equivalent) or a read fails.
    pub async fn ehr_read_for_subject(
        &self,
        found: Option<EhrId>,
        namespace: &str,
    ) -> Result<ServiceResponse<Ehr>, ServiceError> {
        // NOTE: no openEHR spec governs this message, our own design: the subject
        // id is an external patient identifier, so the refusal names only its namespace.
        let unknown = || {
            ServiceError::not_found(
                Missing::Ehr,
                format!("no EHR names the requested subject in namespace {namespace}"),
            )
        };
        match self.ehr_read(found.ok_or_else(unknown)?).await {
            // NOTE: our own design (#6106), an EHR that is gone since the look-up found it
            // answers as one that was never there, and its id is not told.
            Err(ServiceError::NotFound(_)) => Err(unknown()),
            read => read,
        }
    }

    /// The id of the EHR whose `EHR_STATUS.subject.external_ref` names
    /// `(subject_id, namespace)`, or `None`, recorded as a subject resolution
    /// on the access log.
    ///
    /// An EHR under a whole-EHR access restriction is not found while the
    /// request enforces it, and neither is one whose `EHR_STATUS`, which holds the subject, the
    /// request may not read (draft access control decision procedure, Refusals).
    ///
    /// # Errors
    /// [`ServiceError::Database`] on a storage failure, and the access-record
    /// refusal of a record that cannot be written.
    pub async fn ehr_id_for_subject(
        &self,
        subject_id: &str,
        namespace: &str,
    ) -> Result<Option<EhrId>, ServiceError> {
        let found =
            crate::storage::ehr_repo::ehr_id_shown_by_subject(&self.pool, subject_id, namespace)
                .await?;
        // NOTE: EHDS Art. 8 and Art. 10 (`docs/law/eu/ehds/text.html`), an EHR the request
        // reads as absent under a restriction or an opt-out is not found by its subject.
        let found = match found {
            Some(id) if self.ehr_hidden_from_lookup(id).await? => None,
            other => other,
        };
        self.emit_subject_resolution(namespace, found).await?;
        Ok(found)
    }

    /// Record one subject-to-EHR resolution on the access log.
    ///
    /// The record names the subject NAMESPACE and never the subject id: the id
    /// is a pseudonym by policy, but a deployment that declares no
    /// `[privacy] subject_namespaces` can still carry a real identifier there,
    /// and an access log is the last place that should be the copy that
    /// outlives it. A miss is recorded like a hit — it says someone asked
    /// whether this deployment holds a record for that subject.
    async fn emit_subject_resolution(
        &self,
        namespace: &str,
        resolved: Option<EhrId>,
    ) -> Result<(), ServiceError> {
        self.emit_resolution(namespace, resolved, u64::from(resolved.is_some()))
            .await
    }

    /// Record one resolution of subject references under `namespace` on the
    /// access log, as [`Self::emit_subject_resolution`] does: the EHR it found
    /// when it found one, and `count`, how many it served.
    ///
    /// # Errors
    /// [`ServiceError`] when the access record cannot be written.
    pub(in crate::service) async fn emit_resolution(
        &self,
        namespace: &str,
        resolved: Option<EhrId>,
        count: u64,
    ) -> Result<(), ServiceError> {
        if !self.audit_enabled() {
            return Ok(());
        }
        let mut event = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Ehr,
            EventOutcome::Success,
        );
        event.domain = AccessDomain::Linkage;
        event.object_id = Some(format!("subject-namespace:{namespace}"));
        event.ehr_id = resolved.map(|id| id.to_string());
        event.result_count = Some(count);
        event.request_id = crate::system_log::access_context::current_origin().request_id;
        self.record_committer_access(event).await
    }

    /// The canonical RM `EHR` wire object with its [`ResourceMeta`]: the
    /// `ehr_id` and the instant of the latest change to the served object.
    ///
    /// # Errors
    /// [`ServiceError::Restricted`] when the whole EHR is under a restriction
    /// of processing (GDPR Art. 18);
    /// [`ServiceError`] when the EHR or its current `EHR_STATUS` does not exist, or
    /// a read fails.
    pub async fn ehr_read(&self, ehr_id: EhrId) -> Result<ServiceResponse<Ehr>, ServiceError> {
        self.ehr_read_ahead(ehr_id).await.served(self, ehr_id).await
    }

    /// The one statement of [`Self::ehr_read`], made before the request's
    /// access decision is final; it records and returns nothing (#5959).
    pub async fn ehr_read_ahead(&self, ehr_id: EhrId) -> EhrAhead {
        // ONE statement for the whole representation — header, EHR_STATUS
        // identity, EHR_ACCESS ref and folder hierarchies.
        EhrAhead(
            crate::storage::ehr_repo::ehr_summary_read(&self.pool, ehr_id)
                .await
                .map_err(ServiceError::from),
        )
    }
}

impl EhrAhead {
    /// Whether this read found the `EHR_STATUS` under a restriction of
    /// processing, so nothing names whose record it is.
    pub(super) fn status_restricted(&self) -> bool {
        matches!(&self.0, Ok(Some(read)) if read.status_restricted)
    }

    /// [`FerroEhrService::ehr_read`]'s answer from this read of `ehr_id`,
    /// judged against the verdict the request holds.
    ///
    /// # Errors
    /// As [`FerroEhrService::ehr_read`].
    pub async fn served(
        self,
        service: &FerroEhrService,
        ehr_id: EhrId,
    ) -> Result<ServiceResponse<Ehr>, ServiceError> {
        // NOTE: arch master06 §System Identity, EHR.system_id is immutable after creation, so the
        // stored per-EHR value is served, never the live configuration.
        let read = self
            .0?
            .ok_or_else(|| ServiceError::not_found(Missing::Ehr, format!("EHR {ehr_id}")))?;
        // NOTE: our own design (#5589), a verdict judged on settings older than the row
        // this statement read is refused, as an absent EHR is.
        if crate::access_eval::condition::stale(ehr_id, &read.access_revision) {
            return Err(ServiceError::not_found(
                Missing::Ehr,
                format!("EHR {ehr_id}"),
            ));
        }
        // NOTE: GDPR Art. 18(2) (`docs/law/eu/gdpr/text.html`), storage is the only processing a
        // restriction admits, and the EHR object names the record, its age and its parts.
        if read.restricted {
            return Err(ServiceError::restricted(&format!("EHR {ehr_id}")));
        }
        let time_created = read.time_created;
        let status_vo = read.status_vo.ok_or_else(|| {
            ServiceError::not_found(Missing::Ehr, format!("EHR_STATUS for EHR {ehr_id}"))
        })?;
        let body = ehr_object(
            &read.system_id,
            ehr_id,
            Some(status_vo),
            read.access_vo,
            time_created,
            &read.folders,
        )?;
        // NOTE: `Requests_and_responses.md` §ETag and Last-Modified: the served EHR changes
        // when its creation or its `folders` membership does, so the later of the two dates it.
        // NOTE: our own design under Regulation (EU) 2025/327 Art. 8, a hierarchy begins with the
        // first version its reader may read; where no rule reads an object, the read above says it.
        let folders_changed_at = match read.folders_changed_at {
            Some(_) if judges_each_version(Some(ehr_id)) => {
                readable_folders_changed_at(&service.pool, ehr_id).await?
            }
            changed => changed,
        };
        let last_modified =
            folders_changed_at.map_or(time_created, |changed| changed.max(time_created));
        let meta = ResourceMeta::new(ehr_id.to_string(), ehr_id.to_string())
            .with_last_modified(last_modified)
            .with_notices(told(ehr_id, read.notices));
        Ok(ServiceResponse::new(body, meta))
    }
}

/// An `OBJECT_REF` to a version CONTAINER held in this system.
///
/// The referenced object IS the container, so its `id` is the container's
/// `HIER_OBJECT_ID` (BASE `base_types` `master05-identification_package.adoc`
/// §References: `OBJECT_REF.id` is the "Globally unique id of an object"), and
/// `namespace` is `"local"` (same section: `"local"` is the namespace of the
/// containing system). A container id is a UUID by type, so the
/// `HIER_OBJECT_ID` is total (BASE `master05-identification_package.adoc`
/// §Syntaxes: `uid = iso_oid | uuid | internet_id`).
fn container_ref(rm_type: &str, vo_id: Uuid) -> ObjectRef {
    ObjectRef::ObjectRef(ObjectRefData {
        namespace: "local".to_owned(),
        r#type: rm_type.to_owned(),
        id: ObjectId::HierObjectId(HierObjectId::from(vo_id)),
    })
}

/// Assembles the canonical RM `EHR` wire body, the one builder of the create
/// path ([`FerroEhrService::ehr_object_from_committed`]) and the read path
/// ([`FerroEhrService::ehr_read`]).
///
/// The generated [`Ehr`] makes the 1..1 `EHR_STATUS` and `EHR_ACCESS`
/// references structural (RM ehr `ehr.adoc` `Ehr_status_valid`,
/// `Ehr_access_valid`). `contributions` and `compositions` stay empty, which
/// the codec omits; `directory` is derived as `folders.item(1)`
/// (`Directory_in_folders`).
///
/// # Errors
/// [`ServiceError::Internal`] when `status_vo` or `access_vo` is absent — an
/// EHR without either is RM-invalid and cannot be represented; a
/// [`VersionIdError`](crate::versioning::object_version_id::VersionIdError)-derived
/// error when the stored `system_id` is not a well-formed BASE identifier.
fn ehr_object(
    system_id: &str,
    ehr_id: EhrId,
    status_vo: Option<Uuid>,
    access_vo: Option<Uuid>,
    time_created: jiff::Timestamp,
    folder_vos: &[Uuid],
) -> Result<Ehr, ServiceError> {
    // NOTE: the `ehr_status` ref names the version CONTAINER, per the normative
    // `Ehr_status_valid: ehr_status.type.is_equal("VERSIONED_EHR_STATUS")` (RM
    // ehr `ehr.adoc`), which wins over the non-normative ITS-REST example.
    let ehr_status = status_vo.map(|vo| container_ref("VERSIONED_EHR_STATUS", vo));
    let ehr_access = access_vo.map(|vo| container_ref("VERSIONED_EHR_ACCESS", vo));
    let (Some(ehr_status), Some(ehr_access)) = (ehr_status, ehr_access) else {
        return Err(ServiceError::exception(format!(
            "EHR {ehr_id} has no EHR_STATUS or no EHR_ACCESS version; both are \
             mandatory on the RM EHR class"
        )));
    };
    // EHR.folders (0..1): the LIVE hierarchies in rank order, each an
    // OBJECT_REF to a VERSIONED_FOLDER (RM ehr `ehr.adoc` invariant
    // `Folders_valid`; RM ehr master04 §Folders).
    let folders: Vec<ObjectRef> = folder_vos
        .iter()
        .map(|vo| container_ref("VERSIONED_FOLDER", *vo))
        .collect();
    let ehr = Ehr {
        system_id: hier_object_id(system_id)?,
        // The EHR id is a UUID by type, so the conversion is total.
        ehr_id: HierObjectId::from(ehr_id.0),
        contributions: openehr_base::containers::present(Vec::new()),
        ehr_status,
        ehr_access,
        compositions: openehr_base::containers::present(Vec::new()),
        directory: folders.first().cloned().map(Box::new),
        time_created: crate::versioning::audit::dv_date_time(&time_created),
        folders: openehr_base::containers::present(folders),
        tags: openehr_base::containers::present(Vec::new()),
    };
    Ok(ehr)
}

/// Builds the `EHR_STATUS` a new EHR starts with (queryable, modifiable,
/// `PARTY_SELF`) — RM ehr master04 §EHR Creation.
///
/// `archetype_details` is mandatory here: `EHR_STATUS` is unconditionally an
/// archetype root (RM ehr `ehr_status.adoc` invariant `Is_archetype_root`),
/// and RM common `locatable.adoc` `Archetyped_valid: is_archetype_root xor
/// archetype_details = Void` makes a root without `archetype_details`
/// RM-invalid; at a root, `archetype_node_id` "is always the stringified
/// form of the `archetype_id` found in the `archetype_details` object"
/// (`locatable.adoc` §`archetype_node_id`).
pub(in crate::service) fn initial_ehr_status(rm: openehr_rm::Generation) -> EhrStatus {
    EhrStatus {
        name: DvText::DvText(DvTextData {
            value: "EHR Status".to_owned(),
            hyperlink: None,
            formatting: None,
            mappings: None,
            language: None,
            encoding: None,
        }),
        archetype_node_id: DEFAULT_EHR_STATUS_ARCHETYPE.to_owned(),
        uid: None,
        links: None,
        archetype_details: Some(Box::new(archetyped(DEFAULT_EHR_STATUS_ARCHETYPE, rm))),
        feeder_audit: None,
        subject: PartySelf { external_ref: None },
        is_queryable: true,
        is_modifiable: true,
        other_details: None,
    }
}

/// The archetype a server-minted default `EHR_STATUS` declares.
const DEFAULT_EHR_STATUS_ARCHETYPE: &str = "openEHR-EHR-EHR_STATUS.generic.v1";

/// A root `ARCHETYPED` block for a server-minted LOCATABLE (RM common
/// `archetyped.adoc`: `archetype_id` 1..1, `rm_version` 1..1 — the RM
/// release this server implements, `rm` of the active `spec_profile`).
pub(crate) fn archetyped(archetype_id: &str, rm: openehr_rm::Generation) -> Archetyped {
    Archetyped {
        archetype_id: ArchetypeId {
            value: archetype_id.to_owned(),
        },
        template_id: None,
        rm_version: rm.spec_version().to_owned(),
    }
}

// ── The EHR call surface ──────────────────────────────────────────────────────

impl FerroEhrService {
    /// The RM `EHR` wire object for a just-created EHR — the
    /// `Prefer: return=representation` body of `POST /ehr` / `PUT /ehr/{id}`.
    ///
    /// # Errors
    /// [`ServiceError`] when the fallback full read finds no such EHR, or a read
    /// fails.
    pub async fn ehr_created_object(&self, an_ehr_id: EhrId) -> Result<Ehr, ServiceError> {
        // Serve the create-time representation from the stash the commit path
        // populated (built from `Committed`, no re-read); a popped entry cannot
        // be reused. Fall back to a full read when the entry has been evicted
        // (short TTL) or the EHR was created off this path (import/clone).
        if let Some(body) = self.created_ehr_repr.remove(&an_ehr_id).await {
            return Ok(body);
        }
        Ok(self.ehr_read(an_ehr_id).await?.body)
    }
}

// ── The EHR creates ───────────────────────────────────────────────────────────
//
// ITS-REST `Requests_and_responses.md` §"`ETag` and Last-Modified" mandates both
// headers on a create, the `ETag` being `EHR.ehr_id.value` and `Last-Modified`
// the creating CONTRIBUTION's commit time, so the creates return the new EHR's
// [`ResourceMeta`] (no openEHR spec governs the envelope — our own design).

impl FerroEhrService {
    /// Create an EHR with a server-assigned id and the given (or default)
    /// `EHR_STATUS` (`POST /ehr`), returning the new `ehr_id` together with
    /// the created EHR's [`ResourceMeta`] (the `ETag`/`Location` id + the
    /// creation instant).
    ///
    /// # Errors
    /// [`ServiceError`] when the status is structurally invalid (422-equivalent),
    /// a committal `change_type`/`lifecycle_state` is illegal for a creation
    /// (400/422-equivalent), the subject already owns an EHR
    /// (409-equivalent), or storage fails.
    pub async fn create_ehr_meta(
        &self,
        request: WriteRequest<Option<EhrStatus>>,
    ) -> Result<(EhrId, ResourceMeta), ServiceError> {
        self.create_ehr_content(request.map(|status| status.map(Content::Read)))
            .await
    }

    /// [`Self::create_ehr_meta`] of the `EHR_STATUS` its door read, which a
    /// draft may lack mandatory values of.
    ///
    /// # Errors
    /// As [`Self::create_ehr_meta`].
    pub async fn create_ehr_content(
        &self,
        request: WriteRequest<Option<Content<EhrStatus>>>,
    ) -> Result<(EhrId, ResourceMeta), ServiceError> {
        let ehr_id = EhrId::minted(self.stamp());
        let meta = Box::pin(self.create_ehr_with_id_content(ehr_id, request)).await?;
        Ok((ehr_id, meta))
    }

    /// Create an EHR under the caller-supplied id (`PUT /ehr/{ehr_id}`) with
    /// the given (or default) `EHR_STATUS`, returning the created EHR's
    /// [`ResourceMeta`].
    ///
    /// # Errors
    /// [`ServiceError`] when the EHR already exists (409-equivalent), the status is
    /// invalid, a committal `change_type`/`lifecycle_state` is illegal for a
    /// creation (400/422-equivalent), the subject already owns an EHR, or
    /// storage fails.
    pub async fn create_ehr_with_id_meta(
        &self,
        an_ehr_id: EhrId,
        request: WriteRequest<Option<EhrStatus>>,
    ) -> Result<ResourceMeta, ServiceError> {
        self.create_ehr_with_id_content(an_ehr_id, request.map(|status| status.map(Content::Read)))
            .await
    }

    /// [`Self::create_ehr_with_id_meta`] of the `EHR_STATUS` its door read,
    /// which a draft may lack mandatory values of.
    ///
    /// # Errors
    /// As [`Self::create_ehr_with_id_meta`].
    pub async fn create_ehr_with_id_content(
        &self,
        an_ehr_id: EhrId,
        request: WriteRequest<Option<Content<EhrStatus>>>,
    ) -> Result<ResourceMeta, ServiceError> {
        // NOTE: ITS-REST EHR API `POST /ehr` accepts an optional EHR_STATUS
        // body, so a subject-bearing status is accepted here.
        let request = request
            .map(|status| {
                status.unwrap_or_else(|| Content::Read(initial_ehr_status(self.spec_profile.rm())))
            })
            .into_body(Kind::EhrStatus, self.spec_profile)?;
        let created = self
            .commit_new_ehr(an_ehr_id, request)
            .await
            .map_err(ServiceError::flattened)?;
        created
            .meta
            .ok_or_else(|| ServiceError::fault("an EHR was created without resource metadata"))
    }
}

#[cfg(test)]
mod tests {
    use super::initial_ehr_status;

    /// The default `EHR_STATUS` must be a valid structure root for the storage
    /// codec (one root node — the decomposition granularity of
    /// `crate::storage::codec::decompose`).
    #[test]
    fn default_status_decomposes() {
        let rows = crate::storage::codec::decompose(openehr_its::json::to_canonical_value(
            &initial_ehr_status(openehr_rm::Generation::default()),
        ))
        .expect("decompose");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].rm_type, "EHR_STATUS");
    }
}
