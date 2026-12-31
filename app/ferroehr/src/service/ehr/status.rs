// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR_STATUS` operations: the five discrete mutators, plus two EHR-owned
//! commit hooks: the `is_modifiable` content-write guard and the promoted-subject
//! sync. The reads live in [`super::object`], shared with `EHR_ACCESS`.
//!
//! Spec: RM ehr `ehr_status.adoc` + `master04-ehr_package.adoc` §EHR Status /
//! §EHR Active Status; the versioned-object mechanics are RM common master06,
//! delegated to [`crate::versioning`]. `EHR_STATUS` "is always modifiable"
//! (master04 §EHR Active Status), so its own commits are never gated by the
//! content-write guard — that is how a deactivated EHR is flipped back on.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the commit interior carries the canonical \
              fragment the seam produced once; stored-content serving"
)]

use crate::access_eval::condition::RequestAccess;
use crate::access_eval::procedure::{Outcome, Verdict};
use crate::error::refusal::{Clash, Missing, Refusal};
use crate::ids::EhrId;
use crate::service::response::ResourceMeta;
use openehr_rm::prelude::EhrStatus;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::content::Content;
use crate::service::version_update::WriteRequest;
use crate::service::write::{Materials, Resolved, first_attempt};
use crate::storage::access_projection::EhrSubject;
use crate::storage::ehr_repo::{self, PromotedColumns};
use crate::storage::error::StorageError;
use crate::storage::version_repo::gate::{self, Ask, Shape};
use crate::storage::version_repo::guarded::{Guard, StatusSync};
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::Body;
use crate::versioning::change::precondition::{ensure_preceding, take_target};
use crate::versioning::change::{Change, Write};

impl FerroEhrService {
    /// Keeps the EHR's promoted subject columns in step with the `EHR_STATUS`
    /// being committed, inside the commit transaction of the EHR create, the
    /// `EHR_STATUS` update and the CONTRIBUTION path.
    ///
    /// The partial unique index `ehr_subject_uq` holds one EHR per subject (RM
    /// ehr master04 §EHR Status; ITS-REST `409_EHR.yaml`; CNF
    /// `create_ehr-two_ehrs_same_patient`). A status whose subject has no
    /// `external_ref` clears the columns, and one that states no subject leaves
    /// them ([`SubjectColumns`]). The columns are our own design.
    ///
    /// # Errors
    /// [`ServiceError::Conflict`] when the subject already owns another EHR
    /// (`uq_ehr_subject`); [`ServiceError::Database`] on any other SQL failure.
    pub(crate) async fn sync_ehr_subject(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        promoted: &SubjectColumns,
    ) -> Result<(), ServiceError> {
        // The same promoted-column extraction the EHR-create path folds into
        // its initial INSERT (single-sourced so both promote identical values).
        // The is_modifiable sync (the content-write guard, RM ehr master04
        // §EHR Active Status) rides this same UPDATE — zero extra statements.
        let digest = self.care_subject_digest(promoted.subject().as_ref());
        ehr_repo::update_promoted_columns(tx, ehr_id, promoted.columns(digest.as_deref()))
            .await
            .map_err(|e| match e {
                // NOTE: ITS-REST EHR API `409_EHR` refuses a second EHR for one subject
                // id and namespace pair; the status token is our own.
                StorageError::SubjectInUse(subject, namespace) => {
                    ServiceError::Conflict(Refusal::new(
                        Clash::EhrForSubject,
                        format!("an EHR already exists for subject {subject}@{namespace}"),
                    ))
                }
                other => ServiceError::Storage(other),
            })
    }

    /// The subject in force by the stored `EHR_STATUS` of `ehr_id`
    /// ([`Self::columns_in_force`]), read on the caller's transaction.
    ///
    /// # Errors
    /// The storage error of the read.
    pub(in crate::service) async fn named_subject(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
    ) -> Result<Option<EhrSubject>, ServiceError> {
        let columns = self.columns_in_force(tx, ehr_id).await?;
        Ok(columns.and_then(|columns| columns.subject()))
    }

    /// The columns the stored `EHR_STATUS` of `ehr_id` puts in force: those of
    /// its current version, and for what that one leaves out those of the latest
    /// version that states it ([`SubjectColumns`]). `None` without a current
    /// version.
    ///
    /// # Errors
    /// The storage error of the read.
    async fn columns_in_force(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
    ) -> Result<Option<SubjectColumns>, ServiceError> {
        let Some(status) = ehr_repo::current_status_root(tx, ehr_id).await? else {
            return Ok(None);
        };
        let mut columns = SubjectColumns::of_canonical(&status);
        if !columns.states_all() {
            for earlier in ehr_repo::status_roots(tx, ehr_id).await? {
                columns.fill_from(SubjectColumns::of_canonical(&earlier));
            }
        }
        // No version states a subject, so none is in force.
        columns.states_subject = true;
        Ok(Some(columns))
    }

    /// Re-promotes the `ehr` columns from the stored current `EHR_STATUS`, for
    /// the EHR Extract import and the admin archive load, which bypass the write
    /// hook.
    ///
    /// The current status root is read on the caller's transaction
    /// ([`ehr_repo::current_status_root`]) and handed to
    /// [`Self::sync_ehr_subject`]. A subject another EHR owns is refused first,
    /// without the id of that EHR; `uq_ehr_subject` remains the backstop for a holder this check
    /// cannot see. An EHR with no current `EHR_STATUS` keeps its defaults.
    /// What the current status leaves out is taken from the latest version that
    /// states it, as it is in force where the versions were committed
    /// ([`Self::columns_in_force`]). Returns the subject in force.
    ///
    /// # Errors
    /// [`ServiceError::Conflict`] when another EHR already owns the status's
    /// subject; [`ServiceError::Database`] on a storage failure.
    pub(in crate::service) async fn resync_promoted_columns(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
    ) -> Result<Option<EhrSubject>, ServiceError> {
        let Some(promoted) = self.columns_in_force(tx, ehr_id).await? else {
            return Ok(None);
        };
        if let Some((subject_id, namespace)) = promoted.subject.as_ref()
            && let Some(owner) =
                ehr_repo::ehr_id_by_subject(&mut *tx, subject_id, namespace).await?
            && owner != ehr_id
        {
            // NOTE: ITS-REST EHR API `409_EHR` refuses a second EHR for one subject
            // id and namespace pair; the status token is our own.
            return Err(ServiceError::Conflict(Refusal::new(
                Clash::EhrForSubject,
                format!(
                    "EHR {ehr_id} names subject {subject_id}@{namespace}, which another EHR \
                     already holds (one EHR per subject)"
                ),
            )));
        }
        self.sync_ehr_subject(tx, ehr_id, &promoted).await?;
        Ok(promoted.subject())
    }

    /// Whether the running request, which `verdict` admits to the EHR
    /// `ehr_id`, may not read its `EHR_STATUS`, noting the refusal for the
    /// request's access record. The store is read only where the verdict
    /// depends on the object.
    ///
    /// # Errors
    /// The storage error of the read.
    pub(super) async fn ehr_status_hidden(
        &self,
        access: &RequestAccess,
        ehr_id: EhrId,
        verdict: &Verdict,
    ) -> Result<bool, ServiceError> {
        if !verdict.item_dependent() {
            return Ok(false);
        }
        let mut conn = crate::db::acquire::acquire(&self.pool).await?;
        let Some(status) = crate::storage::access_facts::of_ehr_status(&mut conn, ehr_id).await?
        else {
            return Ok(false);
        };
        let hidden = verdict.outcome(&status.item()) != Outcome::Admit;
        if hidden {
            access.note(ehr_id, verdict, &status.item());
        }
        Ok(hidden)
    }
}

/// The promoted `ehr`-table columns of an `EHR_STATUS`: the subject
/// `(id, namespace)` — only a COMPLETE `external_ref` pair identifies a subject
/// (RM ehr master04 §EHR Status; an anonymous `PARTY_SELF` yields none) — and
/// the two 1..1 Boolean status flags `is_queryable` (RM ehr master04 §EHR
/// Status) and `is_modifiable` (RM ehr master04 §EHR Active Status). Shared by the EHR-create path's
/// folded INSERT and the update/contribution
/// [`FerroEhrService::sync_ehr_subject`] hook so both promote identical values.
/// No openEHR spec governs the promoted columns — our own storage design.
///
/// NOTE: RM common master06 §Incomplete Content lets a draft leave a flag or the subject out, and
/// no text says what holds then: our own design keeps what is in force, so a draft opens no closed
/// EHR and unlinks no patient. A new EHR takes `true` flags, the `default` of `EhrStatus.yaml`.
#[derive(Debug, Clone)]
pub(crate) struct SubjectColumns {
    /// The subject's `(id, namespace)`.
    pub(crate) subject: Option<(String, String)>,
    /// Whether the status states its subject: a named one, or a `PARTY_SELF`
    /// without an `external_ref`. An `external_ref` that lacks its id or its
    /// namespace, as a draft's may, states none.
    pub(crate) states_subject: bool,
    /// `EHR_STATUS.is_queryable`, when the status states it.
    pub(crate) is_queryable: Option<bool>,
    /// `EHR_STATUS.is_modifiable`, when the status states it.
    pub(crate) is_modifiable: Option<bool>,
}

impl SubjectColumns {
    /// The columns of a typed `EHR_STATUS`.
    fn of_typed(status: &EhrStatus) -> Self {
        let subject = status.subject.external_ref.as_deref().map(|external| {
            let id = crate::validation::versioned::object_id_value(&external.id).to_owned();
            (id, external.namespace.clone())
        });
        Self {
            subject,
            states_subject: true,
            is_queryable: Some(status.is_queryable),
            is_modifiable: Some(status.is_modifiable),
        }
    }

    /// The columns of an `EHR_STATUS` canonical value.
    pub(crate) fn of_canonical(canonical: &Value) -> Self {
        let stated = |pointer: &str| canonical.pointer(pointer).filter(|v| !v.is_null());
        let text = |pointer: &str| canonical.pointer(pointer).and_then(Value::as_str);
        let subject = text("/subject/external_ref/id/value")
            .zip(text("/subject/external_ref/namespace"))
            .map(|(id, ns)| (id.to_owned(), ns.to_owned()));
        let anonymous = stated("/subject").is_some() && stated("/subject/external_ref").is_none();
        let flag = |pointer: &str| canonical.pointer(pointer).and_then(Value::as_bool);
        Self {
            states_subject: subject.is_some() || anonymous,
            subject,
            is_queryable: flag("/is_queryable"),
            is_modifiable: flag("/is_modifiable"),
        }
    }

    /// Whether the status states every column.
    const fn states_all(&self) -> bool {
        self.states_subject && self.is_queryable.is_some() && self.is_modifiable.is_some()
    }

    /// Takes what these columns leave open from those of an `earlier` version.
    fn fill_from(&mut self, earlier: Self) {
        if !self.states_subject {
            self.subject = earlier.subject;
            self.states_subject = earlier.states_subject;
        }
        self.is_queryable = self.is_queryable.or(earlier.is_queryable);
        self.is_modifiable = self.is_modifiable.or(earlier.is_modifiable);
    }

    /// The columns of an `EHR_STATUS` commit body.
    ///
    /// # Errors
    /// [`ServiceError::Internal`] for the body of another kind.
    pub(crate) fn of_body(body: &Body) -> Result<Self, ServiceError> {
        match body {
            Body::EhrStatus(status) => Ok(Self::of_typed(status)),
            Body::Canonical(canonical) => Ok(Self::of_canonical(canonical)),
            _ => Err(ServiceError::exception(
                "the body of an EHR_STATUS version is of another kind",
            )),
        }
    }

    /// The subject the access projection keys care relationships by.
    pub(crate) fn subject(&self) -> Option<EhrSubject> {
        let (id, namespace) = self.subject.clone().unzip();
        EhrSubject::stored(namespace, id)
    }

    /// The columns as an `EHR_STATUS` commit's guarded statement writes them,
    /// with the subject digest `digest` (#6257).
    pub(crate) fn sync(&self, digest: Option<Vec<u8>>) -> StatusSync {
        let (subject_id, subject_namespace) = self.subject.clone().unzip();
        StatusSync {
            subject_id,
            subject_namespace,
            keeps_subject: !self.states_subject,
            is_queryable: self.is_queryable,
            is_modifiable: self.is_modifiable,
            subject_digest: digest,
        }
    }

    /// The columns, with the subject digest `digest`.
    pub(crate) fn columns<'a>(&'a self, digest: Option<&'a [u8]>) -> PromotedColumns<'a> {
        PromotedColumns {
            subject_id: self.subject.as_ref().map(|(id, _)| id.as_str()),
            subject_namespace: self.subject.as_ref().map(|(_, ns)| ns.as_str()),
            keeps_subject: !self.states_subject,
            is_queryable: self.is_queryable,
            is_modifiable: self.is_modifiable,
            subject_digest: digest,
        }
    }
}

/// The EHR's `EHR_STATUS` as its gate read found it, with the uid of its
/// tip.
///
/// # Errors
/// [`ServiceError::NotFound`] when the EHR or its `EHR_STATUS` does not exist.
fn status_target(
    gate: &mut gate::Gate,
    ehr_id: EhrId,
) -> Result<(gate::Target, String), ServiceError> {
    take_target(gate, ehr_id).ok_or_else(|| {
        ServiceError::not_found(Missing::Ehr, format!("EHR_STATUS for EHR {ehr_id}"))
    })
}

impl FerroEhrService {
    /// Replace the whole `EHR_STATUS` in one commit (`PUT …/ehr_status`),
    /// returning the committed version's [`ResourceMeta`] (uid + commit
    /// instant).
    ///
    /// # Errors
    /// [`ServiceError`] when the EHR has no current `EHR_STATUS` (404-equivalent),
    /// the `preceding_version_uid` mismatches the current latest
    /// (412-equivalent), the body fails structural validation
    /// (422-equivalent), the caller may not change the subject the status
    /// names (403-equivalent, `check_subject_writer`), or the commit fails.
    pub async fn replace_ehr_status(
        &self,
        an_ehr_id: EhrId,
        request: WriteRequest<EhrStatus>,
    ) -> Result<ResourceMeta, ServiceError> {
        self.replace_ehr_status_content(an_ehr_id, request.map(Content::Read))
            .await
    }

    /// [`Self::replace_ehr_status`] of the content its door read, which a draft
    /// may lack mandatory values of.
    ///
    /// # Errors
    /// As [`Self::replace_ehr_status`].
    pub async fn replace_ehr_status_content(
        &self,
        an_ehr_id: EhrId,
        request: WriteRequest<Content<EhrStatus>>,
    ) -> Result<ResourceMeta, ServiceError> {
        let mut request = request.into_body(Kind::EhrStatus, self.spec_profile)?;
        let tags = std::mem::take(&mut request.tags);
        // NOTE: the ITS-REST wire replaces the whole EHR_STATUS in one PUT; a
        // mismatch → 412.

        // Request resolution and validation run before any connection is held, and
        // their refusals surface after the `If-Match` check, in pre-check order.
        let mut resolved =
            self.resolve_write(&request, change_type::MODIFICATION, "EHR_STATUS update");
        let preceding = request.preceding;
        let held = super::accept::object_of(preceding.as_ref());
        let mut content = request.data;
        let promoted = SubjectColumns::of_body(&content)?;
        let subject = promoted.subject();
        let digest = self.care_subject_digest(subject.as_ref());
        // A valid body's large media go to the blob store before a connection is held.
        let validated = match &mut resolved {
            Ok(parts) => Some(
                self.accept_body(
                    Kind::EhrStatus,
                    (Some(an_ehr_id), held),
                    &mut content,
                    parts.incomplete,
                )
                .await?
                .map(|told| parts.envelope.notices = told),
            ),
            Err(_) => None,
        };
        // A status a later attempt judges again commits on the new tip only when it
        // names no preceding version, so only such a one keeps a copy.
        let (resolved, unresolved) = resolved.map_or_else(
            |error| (None, Some(error)),
            |resolved| (Some(resolved), None),
        );
        let materials = Materials::new((content, resolved), preceding.is_none());
        let unresolved = std::sync::Mutex::new(unresolved);
        let validated = std::sync::Mutex::new(validated);
        let sync = promoted.sync(digest);
        let (materials, unresolved, validated) = (&materials, &unresolved, &validated);
        let (preceding, sync, subject) = (&preceding, &sync, subject.as_ref());
        let states_subject = promoted.states_subject;
        let committed = self
            .commit_gated(&self.pool, tags, move || {
                async move |conn| {
                    // The EHR, its EHR_STATUS found by kind and its tip in ONE statement
                    // (#6257); the guarded commit requires them unchanged.
                    let mut gate = gate::read(
                        &mut *conn,
                        Ask {
                            ehr_id: an_ehr_id,
                            targets: &[],
                            shape: Shape::Status,
                            addressed: None,
                        },
                    )
                    .await?;
                    self.ensure_gate_policy_held().await?;
                    let (target, latest) = status_target(&mut gate, an_ehr_id)?;
                    let vo_id = target.vo_id;
                    ensure_preceding(&latest, preceding.as_ref())?;
                    if let Some(error) = first_attempt(unresolved) {
                        return Err(error);
                    }
                    let (
                        content,
                        Some(Resolved {
                            audit, envelope, ..
                        }),
                    ) = materials.take()?
                    else {
                        return Err(ServiceError::exception(
                            "an unresolved EHR_STATUS update reached its write",
                        ));
                    };
                    if let Some(validation) = first_attempt(validated) {
                        validation?;
                    }
                    let named = gate.restriction.as_ref();
                    let named = named.and_then(|(_, seen)| seen.subject.as_ref());
                    if states_subject {
                        self.check_subject_writer(conn, an_ehr_id, named, subject)
                            .await?;
                    }
                    Ok(Write::new(
                        Some(an_ehr_id),
                        Change::modify(vo_id, Kind::EhrStatus, content, None, None, envelope),
                        audit,
                    )
                    .guarded(Guard {
                        status: Some(Box::new(sync.clone())),
                        ..super::composition::guard_of(&gate, target.head)
                    })
                    .placed(target.placement)
                    .gated(gate.restriction.clone())
                    .object_marked(target.restricted))
                }
            })
            .await
            .map_err(ServiceError::flattened)?;
        // NOTE: our own design (#5589, #5879, #6238), the copy is revised by the subject alone
        // (`access_revision_of`), so only a moved subject drops it, with no connection held.
        if committed.subject_moved {
            self.invalidate_ehr_access(an_ehr_id).await;
        }
        Ok(self
            .version_meta(
                an_ehr_id,
                committed.vo_id,
                &committed.creating_system_id,
                committed.tree,
                committed.time_committed,
            )
            .with_noticed([&committed]))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The subject id and the flags the versions `newest_first` put in force.
    fn in_force(newest_first: &[Value]) -> (Option<String>, Option<bool>, Option<bool>) {
        let mut versions = newest_first.iter().map(SubjectColumns::of_canonical);
        let mut columns = versions.next().expect("a current version");
        versions.for_each(|earlier| columns.fill_from(earlier));
        (
            columns.subject.map(|(id, _)| id),
            columns.is_queryable,
            columns.is_modifiable,
        )
    }

    fn naming(id: &str) -> Value {
        json!({ "external_ref": { "id": { "value": id }, "namespace": "patients" } })
    }

    /// RM common master06 §Incomplete Content: what a draft leaves out is in
    /// force as the latest version that states it gave it.
    #[test]
    fn what_a_draft_leaves_out_stays_as_it_was_stated_last() {
        let first = json!({ "subject": naming("a"), "is_queryable": false, "is_modifiable": true });
        let moved = json!({ "subject": naming("b"), "is_queryable": true, "is_modifiable": true });
        let half = json!({ "subject": { "external_ref": { "namespace": "patients" } } });
        let anonymous = json!({ "subject": { "_type": "PARTY_SELF" } });
        let b = Some("b".to_owned());
        for draft in [json!({}), json!({ "subject": null }), half] {
            assert_eq!(
                in_force(&[draft.clone(), moved.clone(), first.clone()]),
                (b.clone(), Some(true), Some(true)),
                "{draft}"
            );
        }
        assert_eq!(
            in_force(&[json!({}), anonymous, moved, first]),
            (None, Some(true), Some(true)),
            "a subject without a reference is stated"
        );
    }
}
