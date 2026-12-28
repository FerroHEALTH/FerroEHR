// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The change-set unit: `Change`, the version-tree placement **decision**,
//! and the shared commit engine `apply_change`.
//!
//! Spec: RM common `master06-change_control_package.adoc` §Version and its
//! Subtypes / §Version Lifecycle / §Distributed Versioning / §Logical Deletion.
//! Versioning owns the *decisions* — where a new version sits in the tree
//! (trunk continue / branch fork / lineage close), which lifecycle transition
//! is legal, and what to sign — and the *builders*; all `sqlx` execution is
//! delegated to `crate::storage::version_repo` (row I/O) and
//! `crate::storage::node_repo` (canonical decompose/reassemble). No openEHR
//! spec governs the SQL — our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 2): the serialized version envelope is the \
              signed artifact (RM common master06 §Digital Signature) — re-encoding breaks \
              verification"
)]

use openehr_base::prelude::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::lexical::composite_ids_equal;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{AllocatedVoId, EhrId, VoId};
use crate::storage::render::index::Rendered;
use crate::storage::version_repo::commit::{Folded, FoldedRows, commit_folded, outbox_envelope};
use crate::storage::version_repo::guarded::Guard;
use crate::versioning::attestation::{self, PendingAttest};
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::lifecycle::{
    reject_deleted_with_data, resolve_lifecycle, state, validate_transition,
};
use crate::versioning::notice::Notice;
use crate::versioning::object_version_id::{TreeId, VersionIdError, object_version_id};
use crate::versioning::{Kind, SigningCtx, restriction};

mod construct;
pub(crate) mod precondition;
mod prepared;
mod project;
pub(crate) mod ready;
pub(crate) mod resolve;
pub(crate) mod set;
mod sign;
mod written;

use precondition::Expected;
use resolve::{Content, Placing, resolve_create, resolve_delete, resolve_modify};
use written::{admit_written, root_archetype};

/// The outcome of a versioned-object write: the object id, the new version's
/// tree id, and the provenance carried into the event-outbox envelope.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_field_names,
    reason = "`time_committed` is the master06 domain term, not a suffix echo of \
              the struct name"
)]
pub struct Committed {
    /// The written object's id.
    pub vo_id: VoId,
    /// The per-vo storage commit ordinal of the written row (the node /
    /// attestation key) — NOT the wire version number.
    pub sys_version: i32,
    /// The new version's `VERSION_TREE_ID` (the wire version identity).
    pub tree: TreeId,
    /// The `creating_system_id` recorded for the new version.
    pub creating_system_id: String,
    /// Which kind of versioned object was written.
    pub kind: Kind,
    /// The numeric `audit_change_type` group code recorded for this version.
    pub change_type: String,
    /// The OPT `template_id` a COMPOSITION was committed against (`None`
    /// otherwise).
    pub template_id: Option<String>,
    /// The archetype id of the written version's root node, case-folded as the
    /// node table stores it; `None` for a logical delete, which writes no node.
    pub root_archetype: Option<String>,
    /// The server-computed commit instant (the audit `time_committed`,
    /// master06 §Committal and Audits) — the write response's `Last-Modified`, carried
    /// here so the service layer never re-reads the row it just wrote.
    pub time_committed: jiff::Timestamp,
    /// `true` when nothing was committed: the update's content equalled the
    /// current version's and `[record.versioning] idempotent_resend` answered
    /// with that version (#4415). The fields then name the existing version.
    pub skipped: bool,
    /// SHA-256 over the canonical body with the root `uid` removed
    /// (`version.content_digest`); `None` on a logical delete and on an
    /// attestation. On a skipped re-send it is the digest the content and the
    /// existing version share.
    pub content_digest: Option<[u8; 32]>,
    /// What the version a logical delete deleted held, as the delete's gate
    /// read found it (EHDS Annex II 3.2(c)); `None` for every other write.
    pub deleted: Option<crate::system_log::categories::ContentIds>,
    /// Whether an `EHR_STATUS` commit moved the EHR's subject, which the EHR's
    /// access copy is revised by; `false` for every other write.
    pub subject_moved: bool,
    /// How many codes of the version nobody could check
    /// ([`crate::versioning::notice`]).
    pub not_checked: usize,
}

/// The outcome of one CONTRIBUTION commit.
///
/// The commit instant is carried out with the id because the write response
/// needs both: ITS-REST `Requests_and_responses.md` §"`ETag` and `Last-Modified`"
/// asks for `Last-Modified` on any resource with a unique state identifier,
/// derived from the commit audit's `time_committed` — re-reading the row (or
/// taking a second clock reading) would risk an instant that is not the one
/// stored.
#[derive(Debug)]
pub struct CommittedContribution {
    /// The new CONTRIBUTION's `HIER_OBJECT_ID` uid (the `ETag`/`Location`
    /// value).
    pub id: Uuid,
    /// The CONTRIBUTION audit's server-set `time_committed` (RM common
    /// master06 §Committal and Audits) — one instant for the whole change set.
    pub time_committed: jiff::Timestamp,
    /// The versions the CONTRIBUTION landed, in commit order (attestation-only
    /// members last).
    pub versions: Vec<Committed>,
}

impl CommittedContribution {
    /// The `OBJECT_VERSION_ID` of the last version of `vo_id` the CONTRIBUTION
    /// landed; `None` when it wrote none.
    #[must_use]
    pub fn version_uid_of(&self, vo_id: VoId) -> Option<String> {
        self.versions
            .iter()
            .rfind(|version| version.vo_id == vo_id)
            .map(Committed::version_uid)
    }
}

impl Committed {
    /// The identifiers the access record classifies this write by (EHDS Annex
    /// II 3.2(c), #3621): a logical delete's are those of the version it
    /// deleted, when its gate read found them; `None` for a version that
    /// carries no content otherwise.
    #[must_use]
    pub fn content_ids(&self) -> Option<crate::system_log::categories::ContentIds> {
        if let Some(deleted) = &self.deleted {
            return Some(deleted.clone());
        }
        let ids = crate::system_log::categories::ContentIds::of_kind(
            self.kind.as_str(),
            self.template_id.clone(),
            self.root_archetype.clone(),
        );
        (ids.resource_kind.is_some() || ids.template_id.is_some() || ids.archetype_id.is_some())
            .then_some(ids)
    }

    /// The committed version's full `OBJECT_VERSION_ID` (`ETag`/`Location`
    /// value — RM common master06 §Version Identification).
    #[must_use]
    pub fn version_uid(&self) -> String {
        object_version_id(self.vo_id, &self.creating_system_id, self.tree)
    }

    /// The per-version entry for the PHI-free event-outbox envelope: identity +
    /// provenance metadata only, never clinical content.
    ///
    /// NOTE: no openEHR spec governs eventing — our own extension. The
    /// outbox row is written inside the commit transaction by storage; this
    /// only builds the payload (README cross-ruling: extensions build payloads).
    pub(crate) fn envelope_entry(&self) -> Value {
        crate::storage::version_repo::commit::outbox_version(
            self.vo_id.0,
            self.kind.as_str(),
            self.sys_version,
            &self.tree.to_string(),
            &self.change_type,
            self.template_id.as_deref(),
        )
    }
}

/// Meter a just-committed version on the
/// [`COMPOSITIONS_COMMITTED`](crate::telemetry::metrics::COMPOSITIONS_COMMITTED)
/// counter, kinds other than COMPOSITION ignored, and count it towards the
/// next refresh of the planner statistics
/// ([`COMMITTED`](crate::db::parent_statistics::COMMITTED)).
///
/// Every commit route calls this after its transaction has committed, so a
/// rolled-back write is never counted; the increment therefore cannot live in
/// [`apply_change`], which runs inside the commit transaction.
///
/// NOTE: no openEHR spec governs telemetry — our own design/extension. The
/// `change_type` label carries the numeric `audit_change_type` group code the RM
/// stores (`AUDIT_DETAILS.Change_type_valid`, RM common master04 §Audit
/// Details), so the series survives terminology display-text changes.
pub(crate) fn meter_committed(committed: &Committed) {
    crate::db::parent_statistics::COMMITTED.count();
    if committed.kind == Kind::Composition {
        crate::telemetry::metrics::metrics()
            .compositions_committed
            .add(
                1,
                &[opentelemetry::KeyValue::new(
                    "change_type",
                    committed.change_type.clone(),
                )],
            );
    }
}

/// One change applied within a CONTRIBUTION — the openEHR change-set unit
/// (RM common master06 §Contributions).
///
/// `signature` carries a client-supplied `UPDATE_VERSION.signature` (master06
/// §Digital Signature): present, it is stored verbatim and the server does not
/// re-sign; absent, the server signs the assembled `ORIGINAL_VERSION` if signing
/// is enabled. The direct endpoints always pass `None`.
///
/// `lifecycle_state` on `Create`/`Modify` carries the client-supplied
/// `version_lifecycle_state` (master06 §Version Lifecycle); `None` defaults to
/// `532|complete|`, and `523|deleted|` is reserved to [`Change::Delete`].
/// [`apply_change`] checks its legality against the preceding version's state.
pub(crate) enum Change {
    /// Create a new versioned object.
    Create {
        /// The id allocated before the commit; `None` mints one at the commit.
        allocated: Option<AllocatedVoId>,
        kind: Kind,
        body: Body,
        template_id: Option<String>,
        signature: Option<String>,
        lifecycle_state: Option<String>,
        /// Wire `UPDATE_VERSION.attestations` committed with this version
        /// (master06 §Attestation "Signing content at committal").
        attestations: Vec<attestation::AttestationInput>,
        /// What the commit accepts without anyone checking it.
        notices: Vec<Notice>,
        /// `ORIGINAL_VERSION.other_input_version_uids` (master06 §Version Merging).
        other_input_version_uids: Vec<String>,
    },
    /// Commit a new version of an existing object.
    Modify {
        vo_id: VoId,
        kind: Kind,
        body: Body,
        expected: Option<Expected>,
        template_id: Option<String>,
        signature: Option<String>,
        lifecycle_state: Option<String>,
        attestations: Vec<attestation::AttestationInput>,
        notices: Vec<Notice>,
        other_input_version_uids: Vec<String>,
    },
    /// Logically delete an object (a content-less `deleted` version — master06
    /// §Logical Deletion).
    Delete {
        vo_id: VoId,
        kind: Kind,
        expected: Option<Expected>,
        signature: Option<String>,
        /// As on a [`Change::Create`]: a deletion is committed "in the normal
        /// way" (master06 §Logical Deletion).
        attestations: Vec<attestation::AttestationInput>,
        other_input_version_uids: Vec<String>,
    },
}

impl Change {
    /// The versioned object this change writes to, when it already exists.
    ///
    /// `None` on a create: the object is minted by the change itself, so the
    /// only mark that can reach it is the EHR's.
    pub(crate) fn target_vo_id(&self) -> Option<VoId> {
        match *self {
            Change::Create { .. } => None,
            Change::Modify { vo_id, .. } | Change::Delete { vo_id, .. } => Some(vo_id),
        }
    }

    /// The versioned-object [`Kind`] this change writes.
    pub(crate) fn kind(&self) -> Kind {
        match *self {
            Change::Create { kind, .. }
            | Change::Modify { kind, .. }
            | Change::Delete { kind, .. } => kind,
        }
    }
}

/// The caller's `UPDATE_VERSION` envelope pieces a direct write threads into
/// the commit (ITS-REST committal-header merge — the attributes "MUST be
/// merged … on commit runtime"): the lifecycle state, a verbatim client
/// signature, and accompanying attestations. `Default` = the plain server
/// commit (532|complete|, server-signed, none).
#[derive(Debug, Default, Clone)]
pub(crate) struct WriteEnvelope {
    /// `UPDATE_VERSION.lifecycle_state` (None → 532|complete|).
    pub(crate) lifecycle_state: Option<String>,
    /// A client-supplied `VERSION.signature`, stored verbatim (master06
    /// §Digital Signature).
    pub(crate) signature: Option<String>,
    /// `UPDATE_VERSION.attestations` committed with the version.
    pub(crate) attestations: Vec<attestation::AttestationInput>,
    /// What the validation accepted without anyone checking it.
    pub(crate) notices: Vec<Notice>,
}

/// The preceding lineage tip read for a tree-placement decision — mapped from
/// the storage row (`crate::storage::version_repo::placement::next_placement`).
#[derive(Debug, Clone)]
struct PrecedingTip {
    ehr_id: Option<EhrId>,
    kind: Kind,
    tree: TreeId,
    creating_system_id: String,
    /// Whether it was copied from another system.
    imported: bool,
    /// The preceding version's lifecycle state — the "from" state of the
    /// transition.
    lifecycle_state: String,
    /// Whether this version is still the tip of its own lineage.
    open: bool,
    /// The tip's storage ordinal.
    sys_version: i32,
    /// The tip's commit instant.
    committed_at: jiff::Timestamp,
    /// The tip's content digest, `None` when it has no content to share.
    content_digest: Option<Vec<u8>>,
    /// The version whose rows hold the tip's content (#4415).
    content_key: i32,
}

/// Map a storage tip row onto the versioning value contract ([`PrecedingTip`]).
fn preceding_tip(
    row: crate::storage::version_repo::placement::TipRow,
) -> Result<PrecedingTip, ServiceError> {
    let kind = Kind::from_type(&row.kind).ok_or_else(|| {
        ServiceError::exception(format!("unknown versioned-object kind {:?}", row.kind))
    })?;
    Ok(PrecedingTip {
        ehr_id: row.ehr_id,
        kind,
        tree: TreeId::from_columns(row.trunk_version, row.branch_number, row.branch_version),
        creating_system_id: row.creating_system_id,
        imported: row.imported,
        lifecycle_state: row.lifecycle_state,
        open: row.open,
        sys_version: row.sys_version,
        committed_at: row.committed_at,
        content_digest: row.content_digest,
        content_key: row.content_key,
    })
}

/// The preceding tip a modify was placed after, as the shared-content rule
/// and the opt-in re-send answer need it (#4415).
#[derive(Debug, Clone)]
pub(super) struct Preceding {
    pub(super) sys_version: i32,
    pub(super) tree: TreeId,
    pub(super) creating_system_id: String,
    pub(super) committed_at: jiff::Timestamp,
    /// The tip's lifecycle state; `None` for one outside the group, which no write
    /// repeats.
    pub(super) lifecycle_state: Option<&'static str>,
    /// The tip's `content_digest`; `None` when it carries no content.
    pub(super) content_digest: Option<Vec<u8>>,
    /// The tip's `content_key`: the version whose node rows hold its content.
    pub(super) content_key: i32,
}

/// What a Modify or Delete holds of its placement before it resolves.
pub(super) enum Placed {
    /// The placement a guarded write's gate read already read under the lock.
    Read(crate::storage::version_repo::placement::Placement),
    /// The object's advisory lock, which a CONTRIBUTION takes for every target.
    Locked,
    /// Neither: the lock and the read both run in [`next_version`].
    Unlocked,
}

impl From<Option<crate::storage::version_repo::placement::Placement>> for Placed {
    fn from(placement: Option<crate::storage::version_repo::placement::Placement>) -> Self {
        placement.map_or(Self::Unlocked, Self::Read)
    }
}

/// The resolved placement of a new version in the version tree.
struct NextVersion {
    ordinal: i32,
    tree: TreeId,
    /// The `preceding_version_uid` to store.
    preceding_uid: String,
    /// The preceding version's lifecycle state (the transition "from" state).
    preceding_lifecycle: String,
    /// The preceding version's place in the version tree.
    preceding_tree: TreeId,
    /// The preceding tip's identity and content key ([`Preceding`]), boxed
    /// so the placement's future stays small.
    preceding: Box<Preceding>,
    /// The transaction timestamp — the commit instant every row of this
    /// transaction stamps, carried by the merged placement read so the
    /// signature is computable before any insert.
    now: jiff::Timestamp,
}

/// Validates an update or delete target and resolves where the new version
/// sits (RM common master06 §The 'Virtual Version Tree', §Distributed
/// Versioning).
///
/// The preceding version is the one the head row names, or the open lineage tip `expected`
/// names. One committed here, or imported but created here, is continued on its
/// lineage; one copied from another system forks a new branch
/// `t.(max_branch+1).1` (master06 §Subsequent Local Modifications). `creating_system_id` compares
/// case-insensitively (BASE master05 §Composite Identifiers and Case).
///
/// # Errors
/// - [`ServiceError::NotFound`] when the object does not exist, or its stored
///   owner/kind do not match the addressed `(ehr_id, kind)`;
/// - [`ServiceError::VersionConflict`] when `expected` names a version that
///   does not exist, one of another creating system included, or has been
///   superseded (a closed lineage tip).
async fn next_version(
    tx: &mut PgConnection,
    ehr_id: Option<EhrId>,
    vo_id: VoId,
    kind: Kind,
    expected: Option<&Expected>,
    local_system_id: &str,
    preplaced: Placed,
) -> Result<NextVersion, ServiceError> {
    // The caller may already have read the placement in a guarded write's gate
    // read; otherwise the read, and the lock unless the caller holds it, run here.
    let placement = if let Placed::Read(placement) = preplaced {
        placement
    } else {
        // Serialize concurrent writers of the same object; a multi-object
        // CONTRIBUTION took the lock of every target before its first change.
        if matches!(preplaced, Placed::Unlocked) {
            crate::storage::version_repo::commit::advisory_lock(tx, vo_id).await?;
        }

        // ONE statement: preceding tip + next ordinal + the transaction
        // timestamp (the commit instant every row of this transaction stamps).
        crate::storage::version_repo::placement::next_placement(
            tx,
            vo_id,
            expected.map(|expected| expected.tree.columns()),
        )
        .await?
    };
    let ordinal = placement.next_ordinal;
    let now = placement.now;
    let tip = placement.tip.map(preceding_tip).transpose()?;
    let Some(tip) = tip else {
        // The object may exist with the expectation naming no stored version —
        // distinguish "no such object" (404) from "wrong version" (409): the
        // latest version is the lineage tip with no expectation.
        let current = crate::storage::version_repo::placement::next_placement(tx, vo_id, None)
            .await?
            .tip
            .map(preceding_tip)
            .transpose()?;
        return match (expected, current) {
            (Some(expected), Some(current)) => Err(ServiceError::version_conflict(format!(
                "expected version {}, which does not exist (current is {})",
                expected.tree, current.tree
            ))),
            _ => Err(ServiceError::not_found(
                Missing::VersionedObject,
                format!("{} {vo_id} in EHR {ehr_id:?}", kind.as_str()),
            )),
        };
    };
    // For an EHR-scoped object the stored owner must match; for a demographic
    // party both stored and expected owner are `None`, which compares equal.
    if tip.ehr_id != ehr_id || tip.kind != kind {
        return Err(ServiceError::not_found(
            Missing::VersionedObject,
            format!("{} {vo_id} in EHR {ehr_id:?}", kind.as_str()),
        ));
    }
    if !tip.open {
        return Err(ServiceError::version_conflict(format!(
            "expected version {} has been superseded",
            tip.tree
        )));
    }
    let preceding_uid = object_version_id(vo_id, &tip.creating_system_id, tip.tree);
    if expected.is_some_and(|expected| !expected.is_of(&tip.creating_system_id)) {
        return Err(ServiceError::version_conflict(format!(
            "the preceding version named was created by another system than {preceding_uid}"
        )));
    }

    // NOTE: master06 §Moving Version Containers, a version committed here is no copy whatever id
    // this system had then, so its line goes on under the id of today.
    let ours = !tip.imported || composite_ids_equal(&tip.creating_system_id, local_system_id);
    let tree = if ours {
        // Continue the lineage this system owns; the preceding tip is
        // superseded by the head row advancing past it.
        match tip.tree.branch {
            None => TreeId::trunk(tip.tree.trunk + 1),
            Some((b, v)) => TreeId::branch(tip.tree.trunk, b, v + 1),
        }
    } else {
        // Local modification of a version copied from elsewhere: fork a branch
        // at the preceding version's trunk fork point (master06 §Distributed
        // Versioning); the copied version itself stays valid.
        // NOTE: master06 §Copying branches and §Moving Version Containers goes on on the trunk
        // over the same identifiers; the mark of an import says which of the two holds.
        let next_branch =
            crate::storage::version_repo::placement::next_branch_number(tx, vo_id, tip.tree.trunk)
                .await?;
        TreeId::branch(tip.tree.trunk, next_branch, 1)
    };
    Ok(NextVersion {
        ordinal,
        tree,
        preceding_uid,
        preceding: Box::new(Preceding {
            sys_version: tip.sys_version,
            tree: tip.tree,
            creating_system_id: tip.creating_system_id,
            committed_at: tip.committed_at,
            lifecycle_state: state::known(&tip.lifecycle_state),
            content_digest: tip.content_digest,
            content_key: tip.content_key,
        }),
        preceding_lifecycle: tip.lifecycle_state,
        preceding_tree: tip.tree,
        now,
    })
}

/// How the enclosing CONTRIBUTION is supplied to [`apply_change`].
enum ContributionCtx {
    /// A standalone single-object write (create/update/delete): the CONTRIBUTION
    /// is created in the same commit, sharing the version's `commit_audit` (a
    /// direct write is one CONTRIBUTION of one change — master06 §Committal and
    /// Audits), guarded by what its gate read judged when it carries a guard.
    New(Option<Guard>),
    /// A change within a multi-change CONTRIBUTION already opened by
    /// [`commit_contribution`]; the version's own `commit_audit` is written here,
    /// referencing this existing `contribution_id`.
    Existing(Uuid),
}

/// A [`Change`] resolved to the concrete `version` placement + content — the
/// output of the per-arm decision (offload, lifecycle, decompose, version-tree
/// placement) and the input to the shared write ([`commit_resolved`]).
struct ResolvedWrite {
    kind: Kind,
    vo_id: VoId,
    ehr_id: Option<EhrId>,
    /// The per-vo storage commit ordinal.
    ordinal: i32,
    tree: TreeId,
    /// The `version_lifecycle_state` code (master06 §Version Lifecycle).
    lifecycle: String,
    /// `ORIGINAL_VERSION.preceding_version_uid` (`None` for a first version).
    preceding_uid: Option<String>,
    /// `ORIGINAL_VERSION.other_input_version_uids` (empty when not a merge).
    other_input_version_uids: Vec<String>,
    template_id: Option<String>,
    /// A client-supplied `UPDATE_VERSION.signature`, stored verbatim (master06
    /// §Digital Signature); `None` on the direct endpoints.
    client_signature: Option<String>,
    /// The accepted, uid-stamped body, decomposed into node rows only by the
    /// write (#5759); `None` for a logical delete (data Void).
    body: Option<Body>,
    /// The one rendering of the accepted, uid-stamped body: the stored
    /// `version.body` text a point read serves verbatim, and the index the
    /// node rows are read off. `None` for a logical delete.
    rendered: Option<Rendered>,
    /// Whether the RELEASED generation set can express this body — the
    /// commit-time `version.stable_compatible` stamp
    /// ([`crate::versioning::profile::stable_compatible`]).
    stable_compatible: bool,
    /// The distinct origins of the body, derived at commit
    /// ([`crate::versioning::origins`]); empty on a logical delete.
    origins: Vec<String>,
    /// The episodes a COMPOSITION is placed in ([`super::episode::placed`]);
    /// empty when unplaced, on a logical delete and for every other kind.
    episodes: Vec<super::episode::EpisodeKey>,
    /// `UPDATE_VERSION.attestations` committed with this version.
    attestations: Vec<attestation::AttestationInput>,
    /// What the commit accepts without anyone checking it.
    notices: Vec<Notice>,
    /// SHA-256 over the canonical body with the root `uid` removed
    /// (`version.content_digest`); `None` on a logical delete.
    content_digest: Option<[u8; 32]>,
    /// What a party body holds that the binding hooks read, derived before
    /// the body was decomposed (#5220); `None` for a logical delete and for
    /// every kind but a party.
    party_facts: Option<Box<crate::party_binding::derive::Facts>>,
    /// The party references the body carries ([`super::party_refs::of_body`]).
    party_refs: Vec<super::party_refs::Reference>,
    /// The version whose node rows this one reads when its content equals the
    /// preceding tip's (`version.content_sys_version`, #4415); the body is
    /// then signed and not decomposed.
    shared_from: Option<i32>,
    /// The preceding tip of a modify, which the opt-in re-send answer names
    /// instead of committing.
    preceding: Option<Box<Preceding>>,
    /// A newly created FOLDER hierarchy that joins `EHR.folders` (create only).
    is_first_folder: bool,
    /// The transaction timestamp — the commit instant this transaction stamps
    /// on every row, read before any insert so the `VERSION.signature` is
    /// computable up front (RM common master06 §Digital Signature).
    time_committed: jiff::Timestamp,
}

/// Parses the version's own `OBJECT_VERSION_ID` for the commit to stamp into
/// the body's root `uid`.
///
/// It is stamped before decompose and sign, so the stored, signed and
/// served bytes all carry it (RM common `master03-archetyped_package.adoc` §Unique Node Identification;
/// ITS-REST `Resources.md` §Identifier types). The full three-part form is BASE
/// `architecture_overview` master09 §Levels of Identification, "populated with a
/// copy of the `OBJECT_VERSION_ID` from the containing `VERSION<X>` object".
///
/// NOTE: a client-supplied create-body `uid` is overwritten, no released
/// operation stating a body-uid semantic for the content-object creates and the
/// identifier naming a version that does not exist until this commit mints it.
///
/// The EHR Extract import path does not run through here; foreign versions keep
/// their carried bytes verbatim.
///
/// # Errors
/// [`VersionIdError`] when `version_uid` is not a well-formed
/// `OBJECT_VERSION_ID` — the stamped identity goes through the BASE
/// construction door, so a malformed one is refused before it is written,
/// signed and served.
pub(crate) fn version_uid(version_uid: &str) -> Result<ObjectVersionId, VersionIdError> {
    ObjectVersionId::new(version_uid).map_err(|source| VersionIdError::Malformed {
        raw: version_uid.to_owned(),
        source,
    })
}

/// Stamps `uid` into the root `uid` of the canonical value `canonical`, at
/// the position the codec writes it, so the value serializes to the bytes the
/// typed value with the same `uid` does.
pub(crate) fn stamp_uid_value(canonical: &mut Value, uid: &ObjectVersionId) {
    let Value::Object(map) = canonical else {
        return;
    };
    let value = openehr_its::json::to_canonical_value(uid);
    if map.contains_key("uid") {
        // Replacing keeps the key's existing position.
        map.insert("uid".to_owned(), value);
        return;
    }
    // The RM BMM declares LOCATABLE as (name, archetype_node_id, uid, …), and
    // the stored body is served byte-verbatim, so a fresh uid must land after
    // `archetype_node_id` rather than at the map's end.
    let anchor = ["archetype_node_id", "name", "_type"]
        .iter()
        .find_map(|k| map.keys().position(|key| key == k));
    let at = anchor.map_or(0, |i| i + 1);
    let original_len = map.len();
    let mut rebuilt = serde_json::Map::with_capacity(original_len + 1);
    for (i, (k, v)) in std::mem::take(map).into_iter().enumerate() {
        if i == at {
            rebuilt.insert("uid".to_owned(), value.clone());
        }
        rebuilt.insert(k, v);
    }
    if rebuilt.len() == original_len {
        // `at` sat past the last entry (the anchor was last, or the map was
        // empty): the uid closes the map instead.
        rebuilt.insert("uid".to_owned(), value);
    }
    *map = rebuilt;
}

/// Everything that is fixed for the enclosing commit act, as one value:
/// [`apply_change`] varies only in the [`Change`] it applies, so the rest —
/// the EHR scope, the enclosing CONTRIBUTION, the audits, the signing context
/// and the shared transaction timestamp — travels together.
///
/// A single-object write builds one of these per call
/// ([`ContributionCtx::New`], nothing `known`); a CONTRIBUTION commit builds it
/// once and applies every change of the set under it, which is what makes the
/// whole set share one contribution id and one commit instant (RM common
/// `master06-change_control_package.adoc` §Committal and Audits).
struct CommitScope<'a> {
    /// The owning EHR, or `None` for an ehr-less object (a demographic party).
    ehr_id: Option<EhrId>,
    /// How the enclosing CONTRIBUTION is supplied.
    contribution: ContributionCtx,
    /// This version's own `commit_audit`.
    audit: &'a AuditInput,
    /// System id, signer, multimedia engine and outbox switch for the write.
    ctx: &'a SigningCtx<'a>,
    /// What the caller already read: the transaction timestamp (the CONTRIBUTION
    /// path reads `now()` once for the whole set) and the EHR's restriction;
    /// what it did not, this change reads.
    known: restriction::Known,
    /// A placement the caller already read under the advisory lock it already
    /// holds (the composition-update mega-read); `None` makes the Modify /
    /// Delete arm take the lock and read its own.
    preplaced: Option<crate::storage::version_repo::placement::Placement>,
}

/// Resolve `change` to the version it writes, before anything is written:
/// the restriction gates on what the caller `known`, the placement (the one
/// `preplaced`, or one read here), the lifecycle, the content and its
/// signature inputs, and the access evaluator's verdict of the content.
///
/// # Errors
/// The restriction refusals, the placement errors (`NotFound` /
/// `VersionConflict`), the lifecycle and content refusals, and the access
/// evaluator's refusal of the content.
async fn resolve_change(
    tx: &mut PgConnection,
    (ehr_id, ctx): (Option<EhrId>, &SigningCtx<'_>),
    known: &restriction::Known,
    preplaced: Placed,
    change: Change,
) -> Result<
    (
        ResolvedWrite,
        Option<crate::service::ehr::access_projection::AccessCommit>,
    ),
    ServiceError,
> {
    let target = change.target_vo_id();
    let gate = restriction::ensure_not_restricted_tx(tx, ehr_id, target, known).await?;
    let at = Placing {
        ehr_id,
        known_now: known.now,
        preplaced,
    };
    let access = crate::service::ehr::access_projection::AccessCommit::of(&change);
    let resolved = match change {
        Change::Create {
            allocated,
            kind,
            body,
            template_id,
            signature,
            lifecycle_state,
            attestations,
            notices,
            other_input_version_uids,
        } => {
            let content = Content {
                allocated,
                kind,
                body,
                lifecycle_state,
                template_id,
                signature,
                attestations,
                notices,
                other_input_version_uids,
            };
            Box::pin(resolve_create(tx, ctx, at, content)).await?
        }
        Change::Modify {
            vo_id,
            kind,
            body,
            expected,
            template_id,
            signature,
            lifecycle_state,
            attestations,
            notices,
            other_input_version_uids,
        } => {
            let content = Content {
                allocated: None,
                kind,
                body,
                lifecycle_state,
                template_id,
                signature,
                attestations,
                notices,
                other_input_version_uids,
            };
            Box::pin(resolve_modify(tx, ctx, at, vo_id, expected, content)).await?
        }
        Change::Delete {
            vo_id,
            kind,
            expected,
            signature,
            attestations,
            other_input_version_uids,
        } => {
            Box::pin(resolve_delete(
                tx,
                ctx,
                at,
                vo_id,
                kind,
                expected,
                signature,
                attestations,
                other_input_version_uids,
            ))
            .await?
        }
    };
    admit_written(gate.as_ref(), &resolved)?;
    Ok((resolved, access))
}

/// The core write path shared by single-object writes and CONTRIBUTION
/// commits: resolves one [`Change`] to its version-tree placement and content,
/// signs the assembled `ORIGINAL_VERSION` (RM common master06 §Digital
/// Signature) and commits it under the supplied [`ContributionCtx`], returning
/// the [`Committed`] outcome and the enclosing `contribution_id`.
///
/// # Errors
/// The [`next_version`] placement errors (`NotFound` / `VersionConflict`) on
/// modify/delete; [`ServiceError::Unprocessable`] for an out-of-group or
/// illegal lifecycle transition, or a `523|deleted|` state on a data-carrying
/// commit ([`reject_deleted_with_data`]); [`ServiceError::Internal`] on a
/// multimedia offload failure; plus the storage/signing errors of
/// [`commit_resolved`].
async fn apply_change(
    tx: &mut PgConnection,
    scope: CommitScope<'_>,
    change: Change,
    skip_identical: bool,
) -> Result<(Committed, Uuid, Vec<super::party_refs::Reference>), ServiceError> {
    let CommitScope {
        ehr_id,
        contribution,
        audit,
        ctx,
        known,
        preplaced,
    } = scope;
    let placed = match (preplaced, &contribution) {
        (None, ContributionCtx::Existing(_)) => Placed::Locked,
        (preplaced, _) => Placed::from(preplaced),
    };
    let (mut resolved, access) =
        Box::pin(resolve_change(tx, (ehr_id, ctx), &known, placed, change)).await?;
    let references = std::mem::take(&mut resolved.party_refs);
    if skip_identical && let Some(existing) = skipped_resend(&resolved, audit) {
        return Ok((existing, Uuid::nil(), references));
    }
    let party_facts = resolved.party_facts.take();
    let held = contribution_held(tx, &contribution, &resolved).await?;
    // Boxed: the resolved write and the folded commit hold the whole version in their state,
    // which would otherwise put every caller's future over the size the lint allows.
    let (committed, id) = Box::pin(commit_resolved(tx, ctx, audit, contribution, resolved)).await?;
    let facts = party_facts.as_deref();
    Box::pin(project::committed(
        tx, ctx, ehr_id, &committed, facts, access, held,
    ))
    .await?;
    Ok((committed, id, references))
}

/// What the binding hooks of the party change `resolved` of a CONTRIBUTION
/// hold of the versions before it, read here in one statement so each hook
/// reads none of them (#7253): nothing for a create, whose object has no
/// version yet. A standalone write's gate read carries its own.
async fn contribution_held(
    tx: &mut PgConnection,
    contribution: &ContributionCtx,
    resolved: &ResolvedWrite,
) -> Result<crate::party_binding::store::Held, ServiceError> {
    use crate::storage::version_repo::gate::{Prior, party_statement::prior};
    if !matches!(contribution, ContributionCtx::Existing(_)) || !resolved.kind.is_demographic() {
        return Ok(crate::party_binding::store::Held::default());
    }
    let prior = match resolved.preceding_uid {
        None => Prior::default(),
        Some(_) => prior(tx, resolved.vo_id).await?,
    };
    Ok(crate::party_binding::store::Held::of_prior(prior))
}

/// Commits a [`ResolvedWrite`]: computes the `VERSION.signature`, writes the
/// `commit_audit`, the `contribution` of a standalone write, the `version`
/// row and the head row in one data-modifying CTE, then the node rows, the
/// folder membership and the attestations.
///
/// The signature covers the `ORIGINAL_VERSION` with its `time_committed` and
/// `contribution_id` (RM common master06 §Digital Signature), both known
/// before any statement: the instant is the transaction timestamp
/// ([`tx_now`](crate::storage::version_repo::placement::tx_now)). No openEHR
/// spec governs statement batching: our own design.
///
/// # Errors
/// [`ServiceError::Signing`] when the canonical form cannot be produced or the
/// signer fails; the storage errors of the folded insert and the node /
/// attestation writes; the attestation-completion `Unprocessable` rejections.
async fn commit_resolved(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    audit: &AuditInput,
    contribution: ContributionCtx,
    r: ResolvedWrite,
) -> Result<(Committed, Uuid), ServiceError> {
    // The enclosing CONTRIBUTION id: pre-existing for a multi-change commit,
    // generated here for a standalone write — known before the signature.
    let contribution_id = match contribution {
        ContributionCtx::New(_) => ctx.stamp.mint(),
        ContributionCtx::Existing(cid) => cid,
    };
    let prepared = prepared::prepare(ctx, audit, contribution_id, r)?;
    let mut committed = prepared.committed.clone();
    // The folded statements BIND the instant the signature was computed over
    // as the audit time and the version row's own `committed_at`, so stored ==
    // signed holds by construction.
    let statement = folded_shape(
        contribution,
        contribution_id,
        prepared.folded(),
        ctx,
        &committed,
    );
    committed.time_committed = commit_folded(tx, &audit.row(ctx.audit_shares), statement)
        .await?
        .time_committed;
    prepared.finish(tx).await?;
    Ok((committed, contribution_id))
}

/// The folded statement of `version` under `contribution`: a guarded one
/// carrying `committed`'s outbox row when eventing is enabled, a standalone
/// one, or one into an existing CONTRIBUTION.
fn folded_shape<'a>(
    contribution: ContributionCtx,
    contribution_id: Uuid,
    version: crate::storage::version_repo::commit::FoldedVersion<'a>,
    ctx: &SigningCtx<'_>,
    committed: &Committed,
) -> Folded<'a> {
    match contribution {
        ContributionCtx::New(Some(guard)) => Folded::Guarded {
            id: contribution_id,
            guard: Box::new(Guard {
                outbox: ctx.outbox_enabled.then(|| {
                    let entry = [committed.envelope_entry()];
                    outbox_envelope(
                        contribution_id,
                        version.ehr_id,
                        committed.time_committed,
                        &entry,
                    )
                }),
                ..guard
            }),
            version,
        },
        ContributionCtx::New(None) => Folded::Standalone {
            id: contribution_id,
            version,
        },
        ContributionCtx::Existing(id) => Folded::Into { id, version },
    }
}

/// The opt-in answer to an identical re-send (#4415): the existing version
/// `r` shares its content with, and no commit; `None` for any other write.
///
/// A re-send is a modify with the content and lifecycle state of the tip the
/// `If-Match` names, and with no signature or attestation.
///
/// RM common master06 §Version Lifecycle: "any transition requires the commit of a
/// _new version_, even if the content is otherwise unchanged". No text governs
/// skipping an identical commit: our own design.
fn skipped_resend(r: &ResolvedWrite, audit: &AuditInput) -> Option<Committed> {
    let (Some(preceding), Some(_)) = (&r.preceding, r.shared_from) else {
        return None;
    };
    if preceding.lifecycle_state != Some(r.lifecycle.as_str())
        || r.client_signature.is_some()
        || !r.attestations.is_empty()
    {
        return None;
    }
    Some(Committed {
        vo_id: r.vo_id,
        sys_version: preceding.sys_version,
        tree: preceding.tree,
        creating_system_id: preceding.creating_system_id.clone(),
        kind: r.kind,
        change_type: audit.change_type.clone(),
        template_id: r.template_id.clone(),
        root_archetype: root_archetype(r.body.as_ref()),
        time_committed: preceding.committed_at,
        skipped: true,
        content_digest: r.content_digest,
        deleted: None,
        subject_moved: false,
        not_checked: 0,
    })
}

/// One single-object write under its own CONTRIBUTION.
pub(crate) struct Write {
    /// The owning EHR, or `None` for an ehr-less object (a demographic party).
    pub(crate) ehr_id: Option<EhrId>,
    /// What the write commits.
    pub(crate) change: Change,
    /// This version's own `commit_audit`.
    pub(crate) audit: AuditInput,
    /// What the caller already read of the commit instant and the EHR.
    pub(crate) known: restriction::Known,
    /// A placement the caller already read in a guarded write's gate read;
    /// `None` makes the write take the lock and read its own.
    pub(crate) placement: Option<crate::storage::version_repo::placement::Placement>,
    /// What the version a logical delete deletes holds ([`Committed::deleted`]).
    pub(crate) deleted: Option<crate::system_log::categories::ContentIds>,
    /// What the write's gate read judged, which its one statement requires
    /// still holds (#6256); `None` commits unguarded.
    pub(crate) guard: Option<Guard>,
}

/// Commit one change under its own contribution, with its event-outbox row.
///
/// # Errors
/// [`ServiceError::NotFound`] when a modify or delete does not address a stored
/// object; [`ServiceError::VersionConflict`] when `expected` is not the open
/// lineage tip; [`ServiceError::BadRequest`] when a delete's preceding version
/// is already deleted; [`ServiceError::Unprocessable`] for an illegal lifecycle
/// state; plus the [`commit_resolved`] storage/signing errors.
pub(crate) async fn commit(
    tx: &mut PgConnection,
    write: Write,
    ctx: &SigningCtx<'_>,
) -> Result<Committed, ServiceError> {
    let Write {
        ehr_id,
        change,
        audit,
        known,
        placement,
        deleted,
        guard,
    } = write;
    // The guarded statement writes the outbox row itself.
    let outbox = guard.is_none();
    let (mut committed, contribution_id, references) = apply_change(
        tx,
        CommitScope {
            ehr_id,
            contribution: ContributionCtx::New(guard),
            audit: &audit,
            ctx,
            known,
            preplaced: placement,
        },
        change,
        ctx.skip_identical_resend,
    )
    .await?;
    committed.deleted = deleted;
    let references: Vec<_> = references.into_iter().map(|r| (None, r)).collect();
    crate::versioning::party_refs::check(tx, &references).await?;
    crate::party_binding::grants::caller::subject::settle(tx, [committed.kind]).await?;
    if !committed.skipped && outbox {
        project::write_single_outbox(tx, ctx, contribution_id, ehr_id, &committed).await?;
    }
    Ok(committed)
}

/// Record a committed single-object write: the database-transaction counter
/// and [`meter_committed`]. Called after the transaction commits, so a
/// rolled-back write is never counted.
pub(crate) fn record_commit(committed: &Committed) {
    crate::telemetry::metrics::metrics()
        .db_transactions
        .add(1, &[opentelemetry::KeyValue::new("outcome", "commit")]);
    meter_committed(committed);
}

/// Commits a set of changes atomically under one CONTRIBUTION (RM common
/// master06 §Committal and Audits).
///
/// `contribution_audit` is the CONTRIBUTION's audit, and each change carries
/// its own; `attests` are `666|attestation|` items on existing versions;
/// `restriction` is the EHR's restriction and settings revision when the
/// caller read them on this transaction; `listed` is where each change stands
/// in the request, which its refusal names.
/// Every audit takes the one commit instant this function reads, and keeps
/// its own committer. The locks of the existing objects are taken first in
/// ascending `vo_id` order, as an import takes them
/// ([`crate::storage::version_repo::import::lock_containers`]), so two
/// writers queue instead of deadlocking.
///
/// # Errors
/// The per-change [`apply_change`] errors; the `409` of two `PERSON`s
/// declaring one record subject; the attestation-completion
/// `Unprocessable` rejections and the `NotFound` of a missing attestation
/// target; the storage errors of the contribution/outbox writes.
pub(crate) async fn commit_contribution(
    tx: &mut PgConnection,
    ehr_id: Option<EhrId>,
    supplied_uid: Option<Uuid>,
    contribution_audit: &AuditInput,
    (changes, listed): (Vec<(AuditInput, Change)>, &set::Listed),
    (attests, restriction): (
        Vec<PendingAttest>,
        Option<crate::storage::ehr_repo::Restriction>,
    ),
    ctx: &SigningCtx<'_>,
) -> Result<CommittedContribution, ServiceError> {
    crate::storage::version_repo::import::lock_containers(
        tx,
        changes
            .iter()
            .filter_map(|(_, change)| change.target_vo_id()),
    )
    .await?;
    // The CONTRIBUTION's own audit and contribution rows in one round trip; a
    // uid the client did not supply is minted and stamped here.
    let uid = supplied_uid.unwrap_or_else(|| ctx.stamp.mint());
    let FoldedRows {
        contribution_id,
        time_committed: contribution_time,
        ..
    } = commit_folded(
        tx,
        &contribution_audit.row(ctx.audit_shares),
        Folded::Contribution { id: uid, ehr_id },
    )
    .await?;
    let mut references = Vec::new();
    let mut committed = Vec::with_capacity(changes.len() + attests.len());
    for (index, (version_audit, change)) in changes.into_iter().enumerate() {
        let place = listed.place(index);
        let mut known = restriction::Known::at(contribution_time);
        known.restriction.clone_from(&restriction);
        // Each change writes its own `commit_audit` and `version` under the shared
        // contribution, at its one `now()`, so the signature is computable up front.
        let (change_committed, _cid, change_references) = apply_change(
            tx,
            CommitScope {
                ehr_id,
                contribution: ContributionCtx::Existing(contribution_id),
                audit: &version_audit,
                ctx,
                known,
                preplaced: None,
            },
            change,
            false,
        )
        .await
        .map_err(|error| error.at_place(place))?;
        let member = place.or(Some(index));
        references.extend(change_references.into_iter().map(|r| (member, r)));
        committed.push(change_committed);
    }
    crate::versioning::party_refs::check(tx, &references).await?;
    let kinds = committed.iter().map(|c| c.kind);
    crate::party_binding::grants::caller::subject::settle(tx, kinds).await?;
    // Standalone 666 attestations of existing versions, at the commit-act time.
    for item in attests {
        restriction::ensure_not_restricted_tx(
            tx,
            ehr_id,
            Some(item.vo_id),
            &restriction::Known::default(),
        )
        .await?;
        let full =
            attestation::complete_attestation(&item.partial, &item.system_id, contribution_time);
        committed.push(
            attestation::attest(
                tx,
                ehr_id,
                item.vo_id,
                item.kind,
                &item.expected,
                &full,
                contribution_id,
                contribution_time,
            )
            .await?,
        );
    }
    // One PHI-free outbox event for the whole CONTRIBUTION, skipped with no
    // eventing consumer (our own extension; no openEHR spec governs it).
    if ctx.outbox_enabled {
        let versions = committed.iter().map(Committed::envelope_entry).collect();
        crate::storage::version_repo::commit::write_outbox(
            tx,
            contribution_id,
            ehr_id,
            contribution_time,
            versions,
        )
        .await?;
    }
    Ok(CommittedContribution {
        id: contribution_id,
        time_committed: contribution_time,
        versions: committed,
    })
}
