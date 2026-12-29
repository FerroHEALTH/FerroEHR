// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit of an EHR create (#6836): one gate read, the access records
//! held first, and one guarded statement writing the EHR row, its
//! `EHR_STATUS` and `EHR_ACCESS` and the outbox row, judged again when what
//! the gate read judged moved before it ran. RM ehr master04 §EHR Creation
//! fixes what a create commits; no openEHR spec governs how it is run
//! against the database: our own design.

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::{Clash, Refusal};
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::write::{ATTEMPTS, Contended, MOVED, Materials};
use crate::storage::access_projection::{EhrSubject, Revision};
use crate::storage::erasure;
use crate::storage::error::StorageError;
use crate::storage::version_repo::ehr_create::NewEhr;
use crate::storage::version_repo::gate::{self, Ask, Shape};
use crate::storage::version_repo::guarded::Guard;
use crate::storage::version_repo::stated::Stated;
use crate::system_log::event::{EventActionCode, EventOutcome};
use crate::system_log::recorder::WriteFacts;
use crate::system_log::reservation::Created;
use crate::system_log::sender::ResolvedSubject;
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::change::set::{Listed, Member, Set, prepare_guarded_set};
use crate::versioning::change::{Change, CommittedContribution};
use crate::versioning::restriction;

/// The register the access record of a refusal for the id of an erased EHR names.
const ERASED_ID: &str = "erased-ehr-id";

/// What an EHR create commits, judged before its first attempt.
pub(super) struct Creating<'a> {
    /// The new EHR.
    pub(super) ehr_id: EhrId,
    /// The creation's audit, of the CONTRIBUTION and of both versions.
    pub(super) audit: &'a AuditInput,
    /// The row its statement inserts.
    pub(super) new_ehr: NewEhr,
    /// The subject its `EHR_STATUS` names.
    pub(super) subject: Option<EhrSubject>,
    /// The `EHR_STATUS` body and its client-supplied lifecycle state, kept
    /// for an attempt after one that found what it was judged on moved.
    pub(super) materials: Materials<StatedStatus>,
}

/// The `EHR_STATUS` body of a create, the lifecycle state its request states and
/// the text beside that code.
pub(super) type StatedStatus = (Body, Option<String>, Option<Stated>);

impl FerroEhrService {
    /// `refused`, the refusal of a new EHR `ehr_id`. When the EHR of that id was
    /// physically deleted, the server's log and the access log say so, which the answer
    /// does not.
    ///
    /// The failure to read the register or to write the record is answered in its place.
    pub(in crate::service) async fn id_refused(
        &self,
        ehr_id: EhrId,
        refused: ServiceError,
    ) -> ServiceError {
        match &refused {
            ServiceError::Conflict(clash) if clash.kind == Clash::DuplicateEhrId => {}
            _ => return refused,
        }
        match self.erased_id_noted(ehr_id).await {
            Ok(()) => refused,
            Err(error) => error,
        }
    }

    /// Notes that a new EHR was refused for the id of the erased EHR `ehr_id`, if it is one.
    ///
    /// # Errors
    /// A failure of the store, and [`ServiceError::Unrecorded`].
    async fn erased_id_noted(&self, ehr_id: EhrId) -> Result<(), ServiceError> {
        let known = erasure::existence(&mut *acquire(&self.pool).await?, &[ehr_id]).await?;
        if !matches!(known.first(), Some((_, false, Some(_), _))) {
            return Ok(());
        }
        tracing::warn!(%ehr_id, "a new EHR was refused: the EHR of this id was erased here");
        if !self.audit_enabled() {
            return Ok(());
        }
        let mut record = self.mark_record(EventActionCode::Create, ehr_id, None, ERASED_ID);
        record.outcome = EventOutcome::MinorFailure;
        record.result_count = None;
        crate::system_log::stamp_origin(&mut record);
        Box::pin(self.record_access(record)).await
    }

    /// Commit the create `creating`, at most [`ATTEMPTS`] times.
    ///
    /// # Errors
    /// The `409` of an id or a subject another EHR holds, `access-refreshing`
    /// for a moved policy or a raised access fence, the refusals of the
    /// versions' resolution, `service_overloaded` once the attempts are
    /// spent, and a failed acquire, statement or record.
    pub(super) async fn commit_created(
        &self,
        creating: Creating<'_>,
    ) -> Result<CommittedContribution, ServiceError> {
        let Creating {
            ehr_id,
            audit,
            new_ehr,
            subject,
            materials,
        } = creating;
        // NOTE: our own design (#6836), the records name the subject the statement inserts,
        // which `id_free` proves the committed row holds; a create that does not commit
        // discards them, so nothing is read or memoized before the commit.
        let created: Created = (
            ehr_id.to_string(),
            new_ehr
                .columns
                .subject_id
                .clone()
                .map(|id| ResolvedSubject {
                    id,
                    namespace: new_ehr.columns.subject_namespace.clone(),
                }),
        );
        let signing_ctx = self.signing_ctx();
        for _ in 0..ATTEMPTS {
            let mut conn = self.guarded_conn(&self.pool).await?;
            let ask = Ask {
                ehr_id,
                targets: &[],
                shape: Shape::Plain,
                addressed: None,
            };
            let gate = gate::read(&mut conn, ask).await?;
            self.ensure_gate_policy_held().await?;
            // NOTE: our own design (#6838, #7104), a create that rides confirms the snapshot its
            // decision rests on in its gate read, so the fences are taken after it.
            let fence = self.fence_to_check().await?.map(Box::new);
            if gate.is_modifiable.is_some() {
                return Err(id_taken(ehr_id));
            }
            // NOTE: our own design (#6836), the new EHR's restriction and settings revision are
            // the row its statement inserts, unrestricted and with no settings, which `id_free`
            // proves is the row committed, so the gate decides on that insert and reads nothing.
            let known = restriction::Known {
                now: Some(gate.now),
                restriction: Some(Some((
                    false,
                    Revision {
                        settings: None,
                        subject: subject.clone(),
                    },
                ))),
                object_restricted: None,
            };
            let set = Set {
                ehr_id,
                supplied_uid: None,
                audit,
                now: gate.now,
                guard: Guard {
                    policy: gate.policy,
                    definitions: gate.definitions,
                    fence: fence.clone(),
                    ehr: Some(Box::new(new_ehr.clone())),
                    ..Guard::default()
                },
            };
            let members = created_members(audit, &known, materials.take()?, self.spec_profile.rm());
            let ready = Box::pin(prepare_guarded_set(
                &mut conn,
                set,
                (members, &Listed::default()),
                &signing_ctx,
            ))
            .await?;
            let facts = WriteFacts {
                ehr_id: Some(ehr_id.to_string()),
                object_id: Some(ehr_id.to_string()),
                ..WriteFacts::default()
            };
            // NOTE: our own design (#5747, #5986, #6256), the records are durable before the
            // statement that creates the EHR inserts their reservation beside it.
            let held = self
                .hold_records(&mut conn, (&facts, Some(&created)))
                .await?;
            crate::policy_register::observed::wrote();
            let outcome = self
                .commit_ready_set(
                    &mut conn,
                    ready,
                    (
                        &signing_ctx,
                        held.as_ref()
                            .map_or_default(crate::system_log::reservation::Held::recording),
                    ),
                    fence.as_deref(),
                )
                .await
                .map_err(|error| conflict(error, ehr_id, &new_ehr));
            if let Some(committed) = self.settle_held(&mut conn, held, outcome).await? {
                return Ok(committed);
            }
        }
        Err(ServiceError::overloaded(MOVED, Contended))
    }
}

/// The members an EHR create commits under `audit`, judged on `known`: its
/// `EHR_STATUS` with `body`, and the default `EHR_ACCESS` (RM ehr master04
/// §EHR Creation).
fn created_members(
    audit: &AuditInput,
    known: &restriction::Known,
    (body, lifecycle_state, lifecycle_text): StatedStatus,
    rm: openehr_rm::Generation,
) -> Vec<Member> {
    let member = |change| Member {
        audit: audit.clone(),
        change,
        placement: None,
        head: None,
        known: known.clone(),
        deleted: None,
    };
    vec![
        member(Change::Create {
            allocated: None,
            kind: Kind::EhrStatus,
            body,
            template_id: None,
            signature: None,
            // A client-supplied `openehr-version: lifecycle_state.code_string=…`
            // targets the content THIS request carried, the bootstrap EHR_STATUS.
            // NOTE: no released text governs a create committing two versions, our own
            // design: the generated EHR_ACCESS keeps the default `532|complete|`.
            lifecycle_state,
            lifecycle_text,
            attestations: Vec::new(),
            notices: Vec::new(),
            other_input_version_uids: Vec::new(),
        }),
        member(super::access::initial_ehr_access_change(rm)),
    ]
}

/// The `409` of a new EHR whose id another EHR has, or had before it was physically
/// deleted. It never says which: who was erased is for the controller alone, as in
/// [`crate::service::admin::existence`].
pub(in crate::service) fn id_taken(ehr_id: EhrId) -> ServiceError {
    // NOTE: ITS-REST EHR API `409_EHR_with_id` names an existing EHR; that the id of an erased
    // one stays taken, and the status token, are our own design.
    ServiceError::Conflict(Refusal::new(
        Clash::DuplicateEhrId,
        format!("the EHR id {ehr_id} cannot be used for a new EHR here"),
    ))
}

/// `error` as the `409` of an EHR create whose statement found the id or
/// the subject of `new` held by another EHR at its snapshot; any other
/// error, a moved requirement included, as it is.
fn conflict(error: ServiceError, ehr_id: EhrId, new: &NewEhr) -> ServiceError {
    let ServiceError::Storage(StorageError::GuardMoved(flags)) = &error else {
        return error;
    };
    if !flags.id_free {
        return id_taken(ehr_id);
    }
    if !flags.subject_free {
        let id = new.columns.subject_id.as_deref().unwrap_or_default();
        let ns = new.columns.subject_namespace.as_deref().unwrap_or_default();
        // NOTE: ITS-REST EHR API `409_EHR` refuses a second EHR for one subject
        // id and namespace pair; the status token is our own.
        return ServiceError::Conflict(Refusal::new(
            Clash::EhrForSubject,
            format!("an EHR already exists for subject {id}@{ns}"),
        ));
    }
    error
}
