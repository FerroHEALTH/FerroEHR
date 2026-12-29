// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CONTRIBUTION version set: its decode, parsing and classification, and
//! its retrieval.
//!
//! Spec: RM common `master06-change_control_package.adoc` §Contributions,
//! §Committal and Audits + `master08-versioning.adoc` §Managing Changes. A
//! CONTRIBUTION is the change-set unit — `uid` + a `versions` list + an
//! `audit`; every change is a CONTRIBUTION, committed as a nested transaction
//! (all versions/attestations commit or none). Each version's storage action
//! **and** its preserved audit change-type code come from [`classify`]: the
//! client `commit_audit.change_type` is validated against the full openEHR
//! `audit_change_type` group and stored **verbatim** (never narrowed), while
//! the storage branch collapses to create / modify / delete / attest. The
//! commit that validates and writes the planned set is
//! [`crate::service::contribution`].

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 2): the serialized version envelope is the \
              signed artifact (RM common master06 §Digital Signature) — re-encoding breaks \
              verification"
)]

use openehr_base::prelude::{HierObjectId, ObjectVersionId};
use openehr_its::rest::generated::common::{UpdateAudit, UpdateVersion};
use openehr_rm::prelude::DvCodedText;
use serde_json::Value;
use uuid::Uuid;

use crate::error::refusal::Missing;
use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::storage::version_repo::content::ServedContent;
use crate::storage::version_repo::stated::Stated;
use crate::versioning::attestation::{AttestationInput, PendingAttest};
use crate::versioning::audit::{AuditInput, change_type, plain_audit, validate_commit_audit};
use crate::versioning::change::Change;
use crate::versioning::change::precondition::Expected;
use crate::versioning::coded::{CHANGE_TYPE, LIFECYCLE_STATE};
use crate::versioning::envelope::{Member, MemberData};
use crate::versioning::lifecycle::{lifecycle_rubric, state};
use crate::versioning::object_version_id::{self, TreeId};
use crate::versioning::signature::signer::Signer;
use crate::versioning::wire::version_envelope;
use crate::versioning::{Kind, read};

/// The storage branch an incoming VERSION maps to. Deliberately narrower than
/// the `audit_change_type` group: many change kinds (amendment, modification,
/// synthesis, …) are all "commit a new content version"; the audited change
/// type is carried separately, verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Create,
    Modify,
    Delete,
    /// Attach an `ATTESTATION` to an existing `ORIGINAL_VERSION`
    /// (`666|attestation|`) — no new version (master06 §Contributions).
    Attest,
}

/// Classifies one VERSION of a contribution: resolves its
/// `commit_audit.change_type` to the `audit_change_type` code and derives the
/// storage [`Action`] (RM common master06 §Contributions).
///
/// - `249|creation|`: a new `VERSIONED_OBJECT`, with no preceding version.
/// - `523|deleted|`: a new version with no data.
/// - `250` to `253`, `816` and `817`: content against an existing object.
/// - `666|attestation|`: attaches to an existing `ORIGINAL_VERSION`, with no
///   data.
///
/// # Errors
/// [`ServiceError::BadRequest`] for a change-control mismatch the ITS-REST
/// `400_CONTRIBUTION` scope covers (`249` with a preceding; `666` without one);
/// [`ServiceError::Unprocessable`] for an out-of-group token or a data/preceding
/// combination the spec forbids (data on `523`/`666`, missing data on a
/// content commit, missing preceding on a non-creation).
fn classify(
    change_type: &DvCodedText,
    has_preceding: bool,
    has_data: bool,
) -> Result<(Action, String), ServiceError> {
    // `change_type` is required on every audit (ITS-REST `UpdateAudit.yaml`), so no code is
    // ever inferred.
    let code = CHANGE_TYPE.code(change_type)?.to_owned();
    match code.as_str() {
        change_type::CREATION => classify_creation(code, has_preceding, has_data),
        change_type::DELETED => classify_deletion(code, has_preceding, has_data),
        change_type::ATTESTATION => classify_attestation(code, has_preceding, has_data),
        // amendment 250 / modification 251 / synthesis 252 / unknown 253 /
        // restoration 816 / format conversion 817: a content-carrying new
        // version of an existing object; the code is preserved verbatim.
        _ => classify_modification(code, has_preceding, has_data),
    }
}

/// Checks a `249|creation|` version: it commits a NEW `VERSIONED_OBJECT`, so it
/// carries data and no preceding version.
///
/// # Errors
/// [`ServiceError::Unprocessable`] for a preceding version, the released
/// `400_CONTRIBUTION` trigger being directional ("first version of a
/// MODIFICATION") and not covering this mirror case, or for missing data.
fn classify_creation(
    code: String,
    has_preceding: bool,
    has_data: bool,
) -> Result<(Action, String), ServiceError> {
    if has_preceding {
        return Err(ServiceError::content_invalid(
            Violation::new(
                "249|creation| is invalid for an existing object \
                 (preceding_version_uid present); creation commits a new \
                 VERSIONED_OBJECT",
            )
            .with_path("change_type")
            .with_invariant("RM change_control §Contributions"),
        ));
    }
    if !has_data {
        return Err(ServiceError::content_invalid(
            Violation::new("is required on a creation version").with_path("data"),
        ));
    }
    Ok((Action::Create, code))
}

/// Checks a `523|deleted|` version: a new version of an existing object whose
/// data attribute is set to Void.
///
/// # Errors
/// [`ServiceError::BadRequest`] without a preceding version — a non-creation
/// change type as a FIRST version is the released `400_CONTRIBUTION` trigger
/// family ("the modification type does not match the operation - i.e. first
/// version of a MODIFICATION"); [`ServiceError::Unprocessable`] when it
/// carries data.
fn classify_deletion(
    code: String,
    has_preceding: bool,
    has_data: bool,
) -> Result<(Action, String), ServiceError> {
    if !has_preceding {
        return Err(ServiceError::precondition(
            "deleted (523) version requires preceding_version_uid — a first \
             version's change type is 249|creation| (ITS-REST contribution \
             400: the modification type does not match the operation)"
                .to_owned(),
        ));
    }
    if has_data {
        return Err(ServiceError::content_invalid(
            Violation::new(
                "must not be set on a deleted (523) version — its data attribute \
                 is set to Void",
            )
            .with_path("data")
            .with_invariant("RM change_control §Contributions"),
        ));
    }
    Ok((Action::Delete, code))
}

/// Checks a `666|attestation|` version: it attaches to an existing
/// `ORIGINAL_VERSION` identified by `preceding_version_uid` and commits no new
/// version (master06 §Contributions;
/// `VERSIONED_OBJECT.commit_attestation` pre `has_version_id`).
///
/// NOTE: the same §Contributions row spells the code's home
/// `ATTESTATION._commit_audit_._change_type_`, a path `ATTESTATION` cannot
/// have; the repaired reading `ATTESTATION.change_type` is used.
///
/// # Errors
/// [`ServiceError::BadRequest`] without a preceding version — the request
/// cannot name its target, so it is a 400 rather than a 422;
/// [`ServiceError::Unprocessable`] when it carries data.
fn classify_attestation(
    code: String,
    has_preceding: bool,
    has_data: bool,
) -> Result<(Action, String), ServiceError> {
    if !has_preceding {
        return Err(ServiceError::precondition(
            "change_type 666|attestation| requires preceding_version_uid to \
             identify the ORIGINAL_VERSION being attested (RM change_control \
             §Contributions; VERSIONED_OBJECT.commit_attestation pre \
             has_version_id)"
                .to_owned(),
        ));
    }
    if has_data {
        return Err(ServiceError::content_invalid(
            Violation::new(
                "must not be set on a 666 attestation version — attesting an \
                 existing item adds no content",
            )
            .with_path("data")
            .with_invariant("RM change_control §Contributions"),
        ));
    }
    Ok((Action::Attest, code))
}

/// Checks a content-carrying modification version.
///
/// # Errors
/// [`ServiceError::BadRequest`] without a preceding version — THE released
/// assignment: `400_CONTRIBUTION`, "the modification type does not match the
/// operation - i.e. first version of a MODIFICATION";
/// [`ServiceError::Unprocessable`] when it carries no data.
fn classify_modification(
    code: String,
    has_preceding: bool,
    has_data: bool,
) -> Result<(Action, String), ServiceError> {
    if !has_preceding {
        return Err(ServiceError::precondition(format!(
            "change_type {code} requires preceding_version_uid — a first \
             version's change type is 249|creation| (ITS-REST contribution \
             400: the modification type does not match the operation; RM \
             change_control §Contributions)"
        )));
    }
    if !has_data {
        return Err(ServiceError::content_invalid(
            Violation::new(format!("is required on a change_type {code} version"))
                .with_path("data"),
        ));
    }
    Ok((Action::Modify, code))
}

/// One parsed `UPDATE_VERSION` of a CONTRIBUTION commit — the single-pass plan
/// entry (see the parse pass in [`commit_version_set`](crate::service::contribution::commit_version_set)).
pub(crate) struct PlannedVersion {
    /// The member's position in the submitted `versions` array — every
    /// member-scoped refusal names it.
    pub(crate) index: usize,
    pub(crate) action: Action,
    /// The parsed `preceding_version_uid` target (modify/delete/attest).
    pub(crate) target: Option<(VoId, Expected)>,
    /// `data` (`null` ≙ absent — the deleted-version shape), with its root
    /// read.
    pub(crate) data: Option<Member>,
    pub(crate) audit: AuditInput,
    /// The `lifecycle_state` code the member states (`UPDATE_VERSION.lifecycle_state`,
    /// a required `DV_CODED_TEXT`).
    pub(crate) lifecycle_state: String,
    /// The text the member states beside that code, where it is not openEHR's
    /// rubric.
    pub(crate) lifecycle_text: Option<Stated>,
    pub(crate) incomplete: bool,
    pub(crate) signature: Option<String>,
    /// `UPDATE_VERSION.attestations`: committed WITH the new version on a
    /// content member, attached to the existing version on a
    /// `666|attestation|` member.
    pub(crate) attestations: Vec<AttestationInput>,
    /// `ORIGINAL_VERSION.other_input_version_uids`, the merge provenance the
    /// member states (empty when it merges nothing).
    pub(crate) other_input_version_uids: Vec<String>,
}

/// The `_type` self-tags a CONTRIBUTION version member may carry: the class the
/// released commit wire titles (`UPDATE_VERSION`) and the RM class that member
/// becomes when committed (`ORIGINAL_VERSION`).
///
/// Both names denote the same wire shape, the commit-wire partial of six
/// properties (ITS-REST `schemas/ehr/UpdateVersion.yaml`, the only member schema
/// `schemas/ehr/NewContribution.yaml` types `versions` items as). Admitting
/// `ORIGINAL_VERSION` names the class the member becomes, per the `_type` rule
/// of `specifications/docs/overview/Resources.md` §Resource representation; the
/// server still assigns the version identity, so
/// [`read_undeclared_members`] refuses a member-borne `uid` under either
/// tag.
const COMMITTABLE_MEMBER_TYPES: [&str; 2] = ["UPDATE_VERSION", "ORIGINAL_VERSION"];

/// Refuses a CONTRIBUTION version member that states an attribute the server
/// assigns or self-tags as a class this wire does not commit, and reads its
/// merge provenance.
///
/// ITS-REST `schemas/ehr/UpdateVersion.yaml` leaves the object open, so an
/// undeclared member with no meaning on a local `ORIGINAL_VERSION` is
/// ignored. `uid` and `contribution` are the server's to assign (RM common
/// `master06-change_control_package.adoc` §Version Identification, §Version
/// and its Subtypes) and refused by name. `other_input_version_uids` is
/// recorded ([`object_version_id::parse_merge_inputs`]).
///
/// NOTE: `_type` must name "the uppercase class name from the RM specification"
/// (ITS-REST `specifications/docs/overview/Resources.md` §Resource
/// representation), so only a class this wire commits passes.
///
/// # Errors
/// [`ServiceError::BadRequest`] naming the offending key;
/// [`ServiceError::Unprocessable`] for malformed merge provenance.
fn read_undeclared_members(
    undeclared: &std::collections::BTreeMap<String, Value>,
    index: usize,
) -> Result<Vec<String>, ServiceError> {
    for (key, assigned) in [
        (
            "uid",
            "its identity (RM common master06 §Version Identification)",
        ),
        (
            "contribution",
            "the CONTRIBUTION this commit creates (RM common master06 §Version and its Subtypes)",
        ),
    ] {
        if undeclared.contains_key(key) {
            return Err(ServiceError::precondition(format!(
                "versions[{index}]/{key} is not carried on a CONTRIBUTION version member: \
                 this repository assigns a committed version {assigned} and serves the \
                 ORIGINAL_VERSION with it, whichever of UPDATE_VERSION / ORIGINAL_VERSION \
                 the member self-tags as. A version whose identity comes from elsewhere \
                 is an IMPORTED_VERSION (RM common master06 §Copying), which the \
                 EHR-Extract import route commits"
            )));
        }
    }
    match undeclared.get("_type") {
        None => {}
        Some(Value::String(name)) if COMMITTABLE_MEMBER_TYPES.contains(&name.as_str()) => {}
        Some(other) => {
            return Err(ServiceError::precondition(format!(
                "versions[{index}]/_type {other} does not name a class the CONTRIBUTION \
                 commit wire commits: a member self-tags as UPDATE_VERSION or \
                 ORIGINAL_VERSION or not at all (ITS-REST Resources.md: the value \"MUST \
                 be the uppercase class name from the RM specification\"; \
                 UpdateVersion.yaml is the only member schema NewContribution declares). \
                 An IMPORTED_VERSION member has no released shape; the EHR-Extract import \
                 route carries foreign versions instead (RM common master06 §Copying)"
            )));
        }
    }
    undeclared
        .get("other_input_version_uids")
        .map_or(Ok(Vec::new()), object_version_id::parse_merge_inputs)
        .map_err(|e| e.for_member(index))
}

/// Decodes a CONTRIBUTION commit body through the generated `NewContribution`
/// of its API group (`T`), for both the EHR and the demographic commit
/// paths.
///
/// A body the generated envelope cannot read (`schemas/ehr/NewContribution.yaml`)
/// is "syntactically invalid content" (ITS-REST overview
/// `Requests_and_responses.md`), the `400` of
/// `responses/400_CONTRIBUTION.yaml`: an absent `audit` or `change_type`, a
/// `lifecycle_state` that is no `DV_CODED_TEXT`, a `description` that is no
/// `DV_TEXT`, or an audit `_type` outside the generated set.
///
/// # Errors
/// [`ServiceError::BadRequest`] naming the JSON path the generated decoder
/// refused.
pub(crate) fn decode_new_contribution<T: serde::de::DeserializeOwned>(
    body: &Value,
) -> Result<T, ServiceError> {
    openehr_its::json::from_canonical_value::<T>(body).map_err(|e| {
        ServiceError::bad_request(
            format!(
                "the body is not a NewContribution ({e}): the released commit schema \
                 (ITS-REST schemas/ehr/NewContribution.yaml, UpdateVersion.yaml, \
                 schemas/common/UpdateAudit.yaml) refuses it, so it is syntactically \
                 invalid content (responses/400_CONTRIBUTION.yaml)"
            ),
            e,
        )
    })
}

/// The client-supplied CONTRIBUTION `uid`, honoured when unused and rejected
/// when malformed (ITS-REST `contribution_create`; master06 §CONTRIBUTION
/// `uid`).
///
/// # Errors
/// [`ServiceError::Unprocessable`] when the supplied value is not a
/// `HIER_OBJECT_ID` UUID.
pub(crate) fn parse_supplied_uid(uid: Option<&HierObjectId>) -> Result<Option<Uuid>, ServiceError> {
    let Some(raw) = uid.map(HierObjectId::value) else {
        return Ok(None);
    };
    #[expect(
        clippy::map_err_ignore,
        reason = "the mapped error already echoes the rejected token; the \
                  discarded `uuid::Error` adds only its own wording, which \
                  is not part of the wire contract"
    )]
    let uid = raw.parse::<Uuid>().map_err(|_| {
        ServiceError::content_invalid(
            Violation::new(format!("{raw:?} is not a valid HIER_OBJECT_ID UUID"))
                .with_path("CONTRIBUTION.uid"),
        )
    })?;
    Ok(Some(uid))
}

/// Parses the CONTRIBUTION's own audit and validates it as an RM instance.
///
/// The generated envelope already required the audit, its change type and its
/// committer (`schemas/ehr/NewContribution.yaml` `required: [versions, audit]`,
/// `schemas/common/UpdateAudit.yaml` `required: [change_type, committer]`), so
/// a body missing any of them never reaches here. An omitted `system_id` is the
/// server's own (`UpdateAudit.yaml`: "when omitted the server sets its own
/// value"), and every member audit that omits one takes this value (RM common
/// master06 §Committal and Audits). `time_committed` is never read from the
/// body: the commit sets it once for the whole set.
///
/// # Errors
/// [`ServiceError::BadRequest`] when the audit is an `UPDATE_ATTESTATION`
/// ([`plain_audit`]); [`ServiceError::Unprocessable`] when the change type is
/// not a code of the openEHR `audit_change_type` group or the audit fails its
/// RM invariants.
pub(crate) fn parse_contribution_audit(
    audit: &UpdateAudit,
    system_id: &str,
) -> Result<AuditInput, ServiceError> {
    let audit = plain_audit(audit, "CONTRIBUTION.audit")?;
    let code = CHANGE_TYPE.code(&audit.change_type)?.to_owned();
    let mut audit = AuditInput::from_commit_audit(audit, code, system_id);
    validate_commit_audit(&mut audit)?;
    Ok(audit)
}

/// Reads one submitted `UPDATE_VERSION` into a typed plan entry.
///
/// This is the only pass over the member: it classifies the change (master06
/// §Change Type), parses the preceding target, reads the member's own
/// `commit_audit` (the CONTRIBUTION audit's `system_id` when it states none)
/// and captures the lifecycle/signature/attestation envelope. The generated
/// `UpdateVersion` already required `lifecycle_state` as a `DV_CODED_TEXT` and
/// a `commit_audit` with its `change_type` and `committer`.
///
/// # Errors
/// [`ServiceError::Unprocessable`] for an unclassifiable change type, an
/// unparsable preceding target, an attestation failing its RM invariants, or
/// a `lifecycle_state` that is no code of the openEHR
/// `version_lifecycle_state` group; [`ServiceError::precondition`] for an
/// member-borne `uid`, `contribution` or foreign `_type` ([`read_undeclared_members`]) or a
/// `commit_audit` that is an `UPDATE_ATTESTATION` ([`plain_audit`]).
pub(crate) fn plan_version<D: Into<MemberData>>(
    version: UpdateVersion<D>,
    index: usize,
    contrib_system_id: &str,
) -> Result<PlannedVersion, ServiceError> {
    let other_input_version_uids = read_undeclared_members(&version.additional_properties, index)?;
    let UpdateVersion {
        preceding_version_uid,
        signature,
        lifecycle_state,
        attestations,
        data,
        commit_audit,
        additional_properties: _,
    } = version;
    let member_audit =
        plain_audit(&commit_audit, "commit_audit").map_err(|e| e.for_member(index))?;
    let (action, code) = classify(
        &member_audit.change_type,
        preceding_version_uid.is_some(),
        data.is_some(),
    )
    .map_err(|e| e.for_member(index))?;

    let target = if action == Action::Create {
        None
    } else {
        Some(parse_preceding(preceding_version_uid).map_err(|e| e.for_member(index))?)
    };
    let audit = AuditInput::from_commit_audit(member_audit, code, contrib_system_id);
    // NOTE: no openEHR spec governs the meaning of lifecycle_state on a member that creates no
    // version, so a 666 member's state is checked against its group here and never stored.
    let stated = lifecycle_state;
    let lifecycle_state = LIFECYCLE_STATE
        .code(&stated)
        .map_err(|e| e.for_member(index))?
        .to_owned();
    let lifecycle_text = LIFECYCLE_STATE.stated(&lifecycle_state, &stated);
    if action == Action::Attest && !other_input_version_uids.is_empty() {
        return Err(ServiceError::content_invalid(
            Violation::new("names merge inputs, but a 666|attestation| member commits no version")
                .with_path("other_input_version_uids"),
        )
        .for_member(index));
    }
    if action == Action::Delete {
        reject_contradictory_delete_lifecycle(&lifecycle_state).map_err(|e| e.for_member(index))?;
    }
    let incomplete = state::may_lack_values(&lifecycle_state);
    // Every supplied attestation is converted — never a `filter_map` that
    // would drop one silently.
    let attestations = attestations
        .iter()
        .flatten()
        .map(AttestationInput::from_update)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.for_member(index))?;
    let data = data
        .map(|data| Member::read(data.into()))
        .transpose()
        .map_err(|e| e.for_member(index))?;
    Ok(PlannedVersion {
        index,
        action,
        target,
        data,
        audit,
        lifecycle_state,
        lifecycle_text,
        incomplete,
        // A client UPDATE_VERSION.signature is stored verbatim; absent, the
        // server signs (master06 §Digital Signature).
        signature,
        attestations,
        other_input_version_uids,
    })
}

/// The stored kind of a body-referenced modification target.
///
/// Every target reached here is body-referenced (the `preceding_version_uid`
/// of a modification/deletion/attestation member), so a missing object is the
/// `400_CONTRIBUTION` scope — the ITS-REST `contribution_create` operation
/// declares `404` only for an unknown `ehr_id` (the URI resource), never for
/// content the committed CONTRIBUTION refers to.
///
/// # Errors
/// [`ServiceError::precondition`] when the target does not exist.
pub(crate) fn require_kind(
    kinds: &std::collections::HashMap<VoId, Kind>,
    vo_id: VoId,
) -> Result<Kind, ServiceError> {
    kinds.get(&vo_id).copied().ok_or_else(|| {
        ServiceError::precondition(format!(
            "modification target does not exist: versioned object {vo_id} \
             (ITS-REST contribution 400 — the modification does not match \
             a stored object)"
        ))
    })
}

/// Resolves a `666|attestation|` member, which attests an existing version
/// instead of committing a new one (master06 §Contributions), into one pending
/// attestation per `UPDATE_VERSION.attestations` entry.
///
/// The attestations travel in the member's `attestations` (ITS-REST
/// `schemas/ehr/UpdateVersion.yaml`, items `schemas/common/UpdateAttestation.yaml`);
/// its `commit_audit` is the plain `UPDATE_AUDIT` carrying the `666` change
/// type. An attestation that states no `system_id` takes the member audit's,
/// which takes the CONTRIBUTION audit's (RM common master06 §Committal and
/// Audits: the contribution's `system_id` "should be copied" into each member).
///
/// # Errors
/// [`ServiceError::precondition`] for a missing target or a member with no
/// attestation to attach; [`ServiceError::Unprocessable`] for a
/// scope-mismatched kind; and for a signature or an
/// audit nothing would keep ([`keep_member_audit`]); [`ServiceError::Internal`] when the plan entry lost
/// its parsed target, which [`plan_version`] already required.
pub(crate) fn plan_attestation(
    kinds: &std::collections::HashMap<VoId, Kind>,
    mut v: PlannedVersion,
    contribution: &AuditInput,
    party_only: bool,
) -> Result<Vec<PendingAttest>, ServiceError> {
    let Some((vo_id, expected)) = v.target.take() else {
        return Err(ServiceError::exception(
            "attest plan entry lost its parsed preceding target".to_owned(),
        ));
    };
    let kind = require_kind(kinds, vo_id).map_err(|e| e.for_member(v.index))?;
    check_kind_scope(kind, party_only).map_err(|e| e.for_member(v.index))?;
    if v.attestations.is_empty() {
        return Err(ServiceError::precondition(format!(
            "versions[{}]: a 666|attestation| member adds an ATTESTATION to the \
             attestations list of an existing ORIGINAL_VERSION (RM common master06 \
             §Contributions), so it carries at least one UPDATE_ATTESTATION in its \
             attestations (ITS-REST schemas/ehr/UpdateVersion.yaml); this one carries \
             none (ITS-REST contribution 400: the modification type does not match the \
             operation)",
            v.index
        )));
    }
    keep_member_audit(&mut v, contribution).map_err(|e| e.for_member(v.index))?;
    let system_id = v.audit.system_id;
    Ok(v.attestations
        .into_iter()
        .map(|partial| PendingAttest {
            vo_id,
            kind,
            expected: expected.clone(),
            system_id: system_id.clone(),
            partial,
        })
        .collect())
}

/// Holds what the `666|attestation|` member `v` states of its own commit to what
/// its commit stores: its attestations and the audit `contribution` of its
/// CONTRIBUTION.
///
/// The member commits no version, so nothing keeps a `signature` or a
/// `commit_audit` of its own (RM common master06 §Contributions: "a new
/// `ATTESTATION` is added to the attestations list of an existing
/// `ORIGINAL_VERSION`"). An attestation without a description takes the member's,
/// and one of several that holds a value keeps it.
///
/// NOTE: `UpdateVersion.yaml` requires the `commit_audit` and no text says what it
/// is for here, so one that states anything else is refused: our own design.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the member that would be lost.
fn keep_member_audit(
    v: &mut PlannedVersion,
    contribution: &AuditInput,
) -> Result<(), ServiceError> {
    let lost = |member: &'static str| {
        ServiceError::content_invalid(
            Violation::new(
                "would not be stored: a 666|attestation| member commits no version, so what it \
                 states of its commit is in its attestations or in the CONTRIBUTION's audit",
            )
            .with_path(member),
        )
    };
    if v.signature.is_some() {
        return Err(lost("signature"));
    }
    let member = &v.audit;
    if member.description != contribution.description {
        for attestation in &mut v.attestations {
            if attestation.description.is_none() {
                attestation.description.clone_from(&member.description);
            }
        }
        if member.description.is_some()
            && v.attestations
                .iter()
                .all(|a| a.description != member.description)
        {
            return Err(lost("commit_audit.description"));
        }
    }
    if member.committer != contribution.committer
        && v.attestations
            .iter()
            .all(|a| a.committer != member.committer)
    {
        return Err(lost("commit_audit.committer"));
    }
    // An attestation without a system of its own is stored with the member's.
    if member.system_id != contribution.system_id
        && v.attestations.iter().all(|a| {
            a.system_id
                .as_ref()
                .is_some_and(|stated| *stated != member.system_id)
        })
    {
        return Err(lost("commit_audit.system_id"));
    }
    Ok(())
}

/// Resolves a deletion member.
///
/// # Errors
/// [`ServiceError::precondition`] when the target does not exist;
/// [`ServiceError::Unprocessable`] for a scope-mismatched kind;
/// [`ServiceError::Conflict`] when the member targets the `EHR_STATUS` or the
/// `EHR_ACCESS`, which are mandatory (RM ehr, EHR class: `ehr_status` and
/// `ehr_access` 1..1) — deleting the only one would leave the EHR violating its
/// own invariant.
pub(crate) fn delete_change(
    kinds: &std::collections::HashMap<VoId, Kind>,
    v: &mut PlannedVersion,
    party_only: bool,
) -> Result<Change, ServiceError> {
    let Some((vo_id, expected)) = v.target.take() else {
        return Err(ServiceError::exception(
            "delete plan entry lost its parsed preceding target".to_owned(),
        ));
    };
    let kind = require_kind(kinds, vo_id).map_err(|e| e.for_member(v.index))?;
    check_kind_scope(kind, party_only).map_err(|e| e.for_member(v.index))?;
    if let Some(attribute) = kind.mandatory_attribute() {
        return Err(ServiceError::conflict(format!(
            "the {} cannot be deleted — EHR.{attribute} is mandatory \
             (RM ehr, EHR class, {attribute}: 1..1)",
            kind.as_str()
        )));
    }
    Ok(Change::Delete {
        vo_id,
        kind,
        expected: Some(expected),
        signature: v.signature.take(),
        lifecycle_text: v.lifecycle_text.take(),
        attestations: std::mem::take(&mut v.attestations),
        other_input_version_uids: std::mem::take(&mut v.other_input_version_uids),
    })
}

/// The planned set's answer to [`needs_content_write_permission`] before any
/// member is decoded: a member whose data names a non-`EHR_STATUS` root (or a
/// deletion, which targets content) is content, and an `EHR_STATUS` member
/// with `is_modifiable = true` reactivates. A member whose type is not a
/// versioned root is left for content validation to name.
pub(crate) fn plan_writes_content_without_reactivating(plan: &[PlannedVersion]) -> bool {
    let mut carries_content = false;
    let mut reactivates = false;
    for v in plan {
        if v.action == Action::Attest {
            continue;
        }
        match v.data.as_ref() {
            None => carries_content = true,
            Some(member) => match data_kind(&member.rm_type) {
                Ok(Kind::EhrStatus) => reactivates |= member.is_modifiable == Some(true),
                Ok(_) => carries_content = true,
                Err(_) => {}
            },
        }
    }
    carries_content && !reactivates
}

/// Whether this change set needs the EHR to be content-writable.
///
/// `EHR_STATUS.is_modifiable = False` forbids content writes (RM ehr master04
/// §EHR Active Status), so a CONTRIBUTION that creates/modifies/deletes any
/// EHR content is refused on a deactivated EHR. An EHR_STATUS-only
/// CONTRIBUTION stays allowed (the `EHR_STATUS` "can always be written to" — the
/// `ehr_status` class docs), and so does a REACTIVATING mixed CONTRIBUTION:
/// content is refused exactly when the set carries no `EHR_STATUS` member with
/// `is_modifiable = true`, order-independently over the atomic set.
///
/// NOTE: no openEHR spec governs per-member gate timing (the versions list has
/// no spec-assigned order semantics) — our own design.
pub(crate) fn needs_content_write_permission(changes: &[(AuditInput, Change)]) -> bool {
    let carries_content = changes.iter().any(|(_, c)| c.kind() != Kind::EhrStatus);
    let reactivates = changes.iter().any(|(_, c)| match c {
        Change::Create {
            kind: Kind::EhrStatus,
            body,
            ..
        }
        | Change::Modify {
            kind: Kind::EhrStatus,
            body,
            ..
        } => match body {
            crate::versioning::body::Body::EhrStatus(status) => status.is_modifiable,
            other => {
                other
                    .canonical()
                    .and_then(|canonical| canonical.pointer("/is_modifiable"))
                    .and_then(Value::as_bool)
                    == Some(true)
            }
        },
        _ => false,
    });
    carries_content && !reactivates
}

// NOTE: no aggregate is derived — master06 §Contributions calls a
// CONTRIBUTION-level change type "approximate, and not expected to be used as a
// computable value", so the commit path refuses an omitted one instead.

/// Enforces that a version's object kind matches the contribution's scope: a
/// demographic contribution (`party_only`) may carry only party roots and
/// `PARTY_RELATIONSHIP`, and an EHR contribution may carry neither.
///
/// NOTE: ITS-REST `schemas/ehr/UVersionable.yaml` and `schemas/demographic/UVersionable.yaml`
/// close each member set with a `oneOf`, so a member outside it fails the request schema (400).
///
/// `FOLDER` is EHR-scoped in both directions: no released service surface
/// admits a demographic folder (every ITS-REST `directory_*` operation is
/// mounted at `/ehr/{ehr_id}/directory`).
///
/// # Errors
/// [`ServiceError::BadRequest`] (`400`, ITS-REST `responses/400_CONTRIBUTION.yaml`)
/// on a scope mismatch in either direction.
pub(crate) fn check_kind_scope(kind: Kind, party_only: bool) -> Result<(), ServiceError> {
    if party_only && !kind.is_demographic() {
        return Err(ServiceError::precondition(format!(
            "a member of a demographic CONTRIBUTION may only be a demographic version, \
             got {}",
            kind.as_str()
        )));
    }
    if !party_only && kind.is_demographic() {
        return Err(ServiceError::precondition(format!(
            "a member of an EHR CONTRIBUTION may not be a demographic version, got {}",
            kind.as_str()
        )));
    }
    Ok(())
}

/// Refuses a delete member whose declared `lifecycle_state` is not the
/// `523|deleted|` its own change type commits.
///
/// RM common `master06-change_control_package.adoc` §Logical Deletion states the
/// deletion as one procedure whose third step sets `_lifecycle_state_` to the
/// code for `deleted`, so a member pairing change type `523|deleted|` with any
/// other state asks for two contradictory things. The code is the released
/// `400_CONTRIBUTION` change-control trigger, "the modification type does not
/// match the operation" (`responses/400_CONTRIBUTION.yaml`). `code` is of the
/// group already ([`LIFECYCLE_STATE`]).
///
/// # Errors
/// [`ServiceError::BadRequest`] for a state other than `523|deleted|`.
fn reject_contradictory_delete_lifecycle(code: &str) -> Result<(), ServiceError> {
    if code == state::DELETED {
        return Ok(());
    }
    Err(ServiceError::precondition(format!(
        "lifecycle_state {code}|{}| contradicts change_type 523|deleted| — logical \
         deletion deletes the version's data and sets the state to the code for \
         deleted in one act, so a delete member commits a 523|deleted| version (RM \
         common master06 §Logical Deletion; ITS-REST contribution 400: the \
         modification type does not match the operation)",
        lifecycle_rubric(code)
    )))
}

/// The versioned-object kind of a VERSION's `data`, from its `_type`.
///
/// # Errors
/// [`ServiceError::Unprocessable`] when the `_type` is not a versioned root.
pub(crate) fn data_kind(rm_type: &str) -> Result<Kind, ServiceError> {
    Kind::from_type(rm_type).ok_or_else(|| {
        ServiceError::content_invalid(
            Violation::new(format!(
                "names {rm_type:?}, which is not a versioned root type"
            ))
            .with_path("data._type"),
        )
    })
}

/// Reads a VERSION's `preceding_version_uid` into the object id and the
/// version it must currently be at, by all three of its parts.
///
/// # Errors
/// [`ServiceError::Unprocessable`] when absent on a modify/delete/attest item,
/// or when the value is not a valid `OBJECT_VERSION_ID`.
fn parse_preceding(preceding: Option<ObjectVersionId>) -> Result<(VoId, Expected), ServiceError> {
    let uid = preceding.ok_or_else(|| {
        ServiceError::content_invalid(
            Violation::new("required for modify/delete").with_path("preceding_version_uid"),
        )
    })?;
    Ok(Expected::named(uid)?)
}

/// Retrieve a CONTRIBUTION by id (scoped to the EHR), with its audit and the
/// `OBJECT_REF`s of the versions it committed, in one statement with, when
/// `content`, the content identities its access record is classified by.
/// With `resolve_refs` the `versions` list carries the resolved
/// `ORIGINAL_VERSION` objects instead of `OBJECT_REF`s (ITS-REST
/// `Prefer: resolve_refs`).
///
/// # Errors
/// [`ServiceError::NotFound`] when the CONTRIBUTION does not exist in `ehr_id`,
/// or (under `resolve_refs`) a referenced version row is gone; the storage read
/// errors; the [`version_envelope`] verification error under `resolve_refs`.
pub(crate) async fn get_contribution(
    pool: &sqlx::PgPool,
    signer: &Signer,
    profile: crate::config::profile::SpecProfile,
    ehr_id: EhrId,
    contribution_id: Uuid,
    resolve_refs: bool,
    content: bool,
) -> Result<(Value, Vec<ServedContent>), ServiceError> {
    // CONTRIBUTION.versions lists the affected VERSION objects (master06
    // §Contributions); a 666 attestation commits no new version but still
    // affects an existing one, so the storage query unions the versions
    // referenced by this contribution's `vo_attestation` rows (dedup).
    let withheld = crate::system_log::access_context::access_delay_enforced_on(ehr_id);
    let found = crate::storage::version_repo::contribution::ehr_contribution_read(
        pool,
        contribution_id,
        ehr_id,
        withheld,
        content,
    )
    .await?
    .ok_or_else(|| {
        ServiceError::not_found(
            Missing::Contribution,
            format!("CONTRIBUTION {contribution_id}"),
        )
    })?;
    // Art. 18(2) admits no read of a restricted record's change sets either
    // (`docs/law/eu/gdpr/text.html`). Our own design/extension.
    if found.restricted {
        return Err(ServiceError::restricted(&format!("EHR {ehr_id}")));
    }
    let (audit, referenced) = (found.audit, found.refs);

    // Resolved members load in ONE batched statement (never one point read
    // per member — a K-member CONTRIBUTION resolves with K+2 statements
    // otherwise).
    let mut resolved = if resolve_refs {
        let refs: Vec<(VoId, TreeId)> = referenced
            .iter()
            .map(|(vo_id, (t, b, v), _, _)| (*vo_id, TreeId::from_columns(*t, *b, *v)))
            .collect();
        read::read_versions(pool, profile, &refs).await?
    } else {
        std::collections::HashMap::new()
    };

    let mut versions = Vec::with_capacity(referenced.len());
    for (vo_id, (t, b, v), creating_system_id, kind) in referenced {
        let tree = TreeId::from_columns(t, b, v);
        if resolve_refs {
            let member = (vo_id, tree, creating_system_id);
            let loaded = resolved.remove(&member).ok_or_else(|| {
                ServiceError::not_found(Missing::ObjectVersion, format!("VERSION {vo_id}::{tree}"))
            })?;
            // `CONTRIBUTION.versions` lists the affected VERSION objects
            // (master06 §Contributions), so an imported member resolves to its
            // IMPORTED_VERSION, not the ORIGINAL_VERSION it wraps.
            versions.push(version_envelope(&loaded, signer)?);
        } else {
            versions.push(served::version_ref(
                served::Namespace::Local,
                kind,
                vo_id,
                &creating_system_id,
                tree,
            )?);
        }
    }

    Ok((
        served::envelope(contribution_id, &served::stored_audit(audit)?, &versions),
        found.content,
    ))
}

/// Inside a CONTRIBUTION commit the modification/deletion target is
/// **body-referenced** (`preceding_version_uid`), not the request URI: the
/// ITS-REST `contribution_create` operation declares `404` only for an
/// unknown `ehr_id` (the URI resource), so a missing target versioned object
/// is a change-control mismatch in the committed content — the
/// `400_CONTRIBUTION` scope — never a 404.
pub(crate) fn body_target_not_found_is_bad_request(e: ServiceError) -> ServiceError {
    match e {
        ServiceError::NotFound(m) => ServiceError::precondition(format!(
            "modification target does not exist: {m} (ITS-REST contribution 400 — \
             the modification does not match a stored object)"
        )),
        other => other,
    }
}

pub(crate) mod served;
#[cfg(test)]
mod tests;
