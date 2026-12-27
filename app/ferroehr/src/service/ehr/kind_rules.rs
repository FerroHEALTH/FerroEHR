// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The root rules of the always-root EHR kinds, `EHR_STATUS`, `EHR_ACCESS`
//! and FOLDER, over their canonical value, beside the whole-instance RM pass
//! each runs ([`super::validation::validate_rm_invariants_for_commit`]),
//! and the rules of what an EHR holds one of ([`reject_duplicate_singleton`],
//! [`refuse_second`]).
//!
//! Spec: RM ehr `ehr_status.adoc` / `ehr_access.adoc`, RM common `folder.adoc`
//! and the inherited `locatable.adoc`; RM common master06 §Incomplete Content.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the canonical value a `553|incomplete|` \
              commit and a server-built write are validated over"
)]

use std::collections::HashSet;

use serde_json::Value;
use sqlx::PgConnection;

use super::validation::{
    duplicate_persistent, persistent_template, validate_rm_invariants_for_commit,
};
use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::version_repo::gate::Gate;
use crate::validation::category::code;
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::change::set::Listed;
use crate::versioning::change::{Change, Committed};

/// The ROOT-ONLY half of `LOCATABLE.Archetyped_valid` for the always-root EHR
/// kinds (`EHR_STATUS`, `EHR_ACCESS` — RM ehr `ehr_status.adoc` /
/// `ehr_access.adoc`, each with an unconditional `Is_archetype_root`):
/// `is_archetype_root xor archetype_details = Void` (RM common
/// `locatable.adoc` §Invariants) means such a root MUST carry the `ARCHETYPED`
/// block, with its mandatory `archetype_id`.
pub(in crate::service) fn validate_root_locatable<'a, T: crate::versioning::tree::Tree<'a>>(
    obj: T,
    kind: &str,
) -> Result<(), ServiceError> {
    let details = obj
        .get("archetype_details")
        .filter(|v| v.shape() == crate::versioning::tree::Shape::Object);
    let archetype_id = details
        .and_then(|details| details.pointer_text("/archetype_id/value"))
        .is_some_and(|id| !id.is_empty());
    root_archetyped(kind, details.is_some(), archetype_id)
}

/// The root half of `LOCATABLE.Archetyped_valid` over what a root of `kind`
/// carries: whether it has `archetype_details`, and whether that names a
/// non-empty `archetype_id`.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the missing attribute.
pub(in crate::service) fn root_archetyped(
    kind: &str,
    details: bool,
    archetype_id: bool,
) -> Result<(), ServiceError> {
    if !details {
        return Err(ServiceError::content_invalid(
            Violation::new(format!(
                "is mandatory: {kind} is an archetype root (Is_archetype_root), \
                 and a root without ARCHETYPED is invalid; supply \
                 archetype_details with its archetype_id (for a plain \
                 status, openEHR-EHR-EHR_STATUS.generic.v1)"
            ))
            .with_path(format!("{kind}.archetype_details"))
            .with_invariant("LOCATABLE.Archetyped_valid"),
        ));
    }
    if !archetype_id {
        return Err(ServiceError::content_invalid(
            Violation::new("is mandatory")
                .with_path(format!("{kind}.archetype_details.archetype_id.value"))
                .with_invariant("ARCHETYPED.archetype_id 1..1"),
        ));
    }
    Ok(())
}

/// Validates an `EHR_STATUS` before it is committed, refusing every malformed
/// data set the CNF `master06 §Test Data Sets` (INVALID class 2) lists.
///
/// The two rules of the slot live here: the container holds an `EHR_STATUS`,
/// and the root half of `LOCATABLE.Archetyped_valid`
/// ([`validate_root_locatable`]). Everything else RM ehr `ehr_status.adoc`
/// and `LOCATABLE` demand is the whole-instance pass
/// ([`validate_rm_invariants_for_commit`]). `incomplete` relaxes that pass's
/// lower bounds (RM common master06 §Incomplete Content); the two slot rules
/// always hold.
///
/// # Errors
/// [`ServiceError::Unprocessable`] for the two slot rules above, or
/// [`ServiceError::ValidationFailed`] carrying the RM-invariant violations
/// (both → 422).
pub(in crate::service) fn validate_ehr_status(
    status: &Value,
    incomplete: bool,
) -> Result<(), ServiceError> {
    let unproc = |m: String| ServiceError::content_invalid(Violation::new(m));
    let obj = status
        .as_object()
        .ok_or_else(|| unproc("EHR_STATUS must be a JSON object".to_owned()))?;

    match obj.get("_type").and_then(Value::as_str) {
        Some("EHR_STATUS") => {}
        Some(other) => {
            return Err(unproc(format!(
                "EHR_STATUS _type must be \"EHR_STATUS\", got {other:?}"
            )));
        }
        None => {
            return Err(unproc(
                "EHR_STATUS is missing its _type discriminator".to_owned(),
            ));
        }
    }

    validate_root_locatable(status, "EHR_STATUS")?;
    validate_rm_invariants_for_commit(status, "EHR_STATUS", incomplete)
}

/// Validate a client-supplied `EHR_ACCESS` before it is committed (via a
/// CONTRIBUTION — there is no direct ITS-REST `EHR_ACCESS` write). RM ehr
/// `ehr_access.adoc`:
///
/// - a foreign `_type` in this slot is invalid (the container holds
///   `EHR_ACCESS` only) — a slot rule, not an instance one;
/// - `settings` (0..1) is a subtype of the ABSTRACT `ACCESS_CONTROL_SETTINGS`
///   — the RM defines no concrete scheme, so a present `settings` must carry a
///   non-empty concrete `_type`, which `scheme()` names (`Scheme_valid`).
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the first violated rule, or
/// [`ServiceError::ValidationFailed`] carrying the RM-invariant violations
/// found below the root (both → 422), and the `400` of
/// [`check_written_settings`](crate::service::ehr::access_settings::check_written_settings).
pub(in crate::service) fn validate_ehr_access(
    access: &Value,
    incomplete: bool,
) -> Result<(), ServiceError> {
    let unproc = |m: String| ServiceError::content_invalid(Violation::new(m));
    let obj = access
        .as_object()
        .ok_or_else(|| unproc("EHR_ACCESS must be a JSON object".to_owned()))?;
    match obj.get("_type").and_then(Value::as_str) {
        None | Some("EHR_ACCESS") => {}
        Some(other) => {
            return Err(unproc(format!(
                "expected an EHR_ACCESS, got _type {other:?}"
            )));
        }
    }
    // EHR_ACCESS carries the same unconditional Is_archetype_root as
    // EHR_STATUS (RM ehr `ehr_access.adoc`), so the root-LOCATABLE
    // invariants apply identically.
    validate_root_locatable(access, "EHR_ACCESS")?;
    if let Some(settings) = obj.get("settings").filter(|v| !v.is_null()) {
        crate::service::ehr::access_settings::check_written_settings(settings)?;
    }
    // `EHR_ACCESS.settings` is the RM's one implementation-defined slot
    // (`org.openehr.rm.ehr.ehr_access.adoc` §Attributes) and its type is
    // abstract with no attributes, invariants or RM-defined descendant, so a
    // pass that walked in would refuse every legal instance; `Scheme_valid`
    // above is the whole of the RM's demand on it.
    // NOTE: `settings` is therefore excluded from the whole-instance RM pass,
    // and only from it — the one RM-mandated OPEN slot.
    let mut without_settings = access.clone();
    if let Some(map) = without_settings.as_object_mut() {
        map.remove("settings");
    }
    validate_rm_invariants_for_commit(&without_settings, "EHR_ACCESS", incomplete)
}

/// Validates a client-supplied FOLDER tree before it is committed, through
/// the whole-instance RM invariant and terminology pass
/// ([`validate_rm_invariants_for_commit`]).
///
/// The pass refuses a COMPOSITION committed by value into `FOLDER.items`
/// ("Folder structures do not contain Compositions, only references to them",
/// RM ehr master04 §Folders), and its presence rules relax on a
/// `553|incomplete|` commit. A root FOLDER whose `archetype_node_id` is an
/// archetype id must carry `archetype_details` (RM common master03 §The
/// LOCATABLE Class); a nested FOLDER need not.
///
/// # Errors
/// [`ServiceError::Unprocessable`] for an archetype root without
/// `archetype_details`; [`ServiceError::ValidationFailed`] carrying every
/// violation found in the tree, each at its own path (→ 422).
pub(in crate::service) fn validate_folder(
    folder: &Value,
    incomplete: bool,
) -> Result<(), ServiceError> {
    // NOTE: RM master03 §The LOCATABLE Class: `archetype_details` "is non-Void for archetype
    // root points in data", where `archetype_node_id` "carries the archetype identifier".
    let archetype_root = folder
        .get("archetype_node_id")
        .and_then(Value::as_str)
        .is_some_and(openehr_adl::hrid::is_archetype_id);
    if !incomplete
        && archetype_root
        && !folder
            .get("archetype_details")
            .is_some_and(Value::is_object)
    {
        return Err(ServiceError::content_invalid(
            Violation::new(
                "is mandatory: the directory root names an archetype in archetype_node_id, \
                 so it is an archetype root and must carry ARCHETYPED",
            )
            .with_path("FOLDER.archetype_details")
            .with_invariant("LOCATABLE.Archetyped_valid"),
        ));
    }
    validate_rm_invariants_for_commit(folder, "FOLDER", incomplete)
}

/// Reject the *creation* of a second `EHR_STATUS` or `EHR_ACCESS`: an EHR
/// holds exactly one of each from its own creation on (RM ehr, EHR class), so
/// no concurrent write can change the answer.
///
/// # Errors
/// [`ServiceError::Conflict`] on a duplicate; the lookup errors.
pub(in crate::service) async fn reject_duplicate_singleton(
    cx: &FerroEhrService,
    ehr_id: EhrId,
    kind: Kind,
) -> Result<(), ServiceError> {
    if matches!(kind, Kind::EhrStatus | Kind::EhrAccess)
        && cx.current_vo(ehr_id, kind).await?.is_some()
    {
        return Err(ServiceError::conflict(format!(
            "EHR {ehr_id} already has a {}; only one is permitted (RM ehr, EHR class)",
            kind.as_str()
        )));
    }
    Ok(())
}

/// Whether `change` brings to life an object an EHR holds one live one of: a
/// FOLDER hierarchy of its root, or a persistent COMPOSITION of its template.
/// Its transaction runs under [`hold_one_of_a_kind`] and ends in
/// [`refuse_second`].
///
/// A creation does, and so does a version that follows a deleted one
/// (`revives`), the `revert` edge of RM common master06 §Version Lifecycle. A
/// new version of a live object is not judged, a FOLDER it renames included:
/// an EHR that was copied here with two of a kind updates each of them.
///
/// [`hold_one_of_a_kind`]: crate::storage::ehr_repo::hold_one_of_a_kind
pub(in crate::service) fn comes_to_life(change: &Change, revives: bool) -> bool {
    let (kind, body) = match change {
        Change::Create { kind, body, .. } => (*kind, body),
        Change::Modify { kind, body, .. } if revives => (*kind, body),
        Change::Modify { .. } | Change::Delete { .. } => return false,
    };
    match kind {
        Kind::Folder => true,
        Kind::Composition => persistent_template(body).is_some(),
        _ => false,
    }
}

/// Where the versions a CONTRIBUTION writes stand in its request, and which
/// of them come to life ([`comes_to_life`]).
#[derive(Debug, Default)]
pub(in crate::service) struct Places {
    /// The place in the request of each version.
    listed: Listed,
    /// The versions that come to life, by the order they are written in.
    alive: Vec<usize>,
}

impl Places {
    /// The places the request gives (`listed`) the members `changes` of a set whose gate read is
    /// `gate`; without one, of a party set, nothing is judged.
    pub(in crate::service) fn new(
        listed: Listed,
        changes: &[(AuditInput, Change)],
        gate: Option<&Gate>,
    ) -> Self {
        let Some(gate) = gate else {
            return Self {
                listed,
                alive: Vec::new(),
            };
        };
        let deleted: HashSet<VoId> = gate
            .targets
            .iter()
            .filter(|target| target.placement.follows_deleted())
            .map(|target| target.vo_id)
            .collect();
        let alive = changes
            .iter()
            .enumerate()
            .filter(|(_, (_, change))| {
                let revives = change
                    .target_vo_id()
                    .is_some_and(|vo_id| deleted.contains(&vo_id));
                comes_to_life(change, revives)
            })
            .map(|(at, _)| at)
            .collect();
        Self { listed, alive }
    }

    /// The place in the request of each version.
    pub(in crate::service) fn listed(&self) -> &Listed {
        &self.listed
    }

    /// Whether a version comes to life, which the set is then judged on.
    pub(in crate::service) fn judged(&self) -> bool {
        !self.alive.is_empty()
    }

    /// The objects of `versions`, as the set wrote them, that came to life.
    pub(in crate::service) fn alive(&self, versions: &[Committed]) -> Vec<Alive> {
        self.alive
            .iter()
            .filter_map(|at| {
                versions.get(*at).map(|version| Alive {
                    vo_id: version.vo_id,
                    place: self.listed.place(*at),
                })
            })
            .collect()
    }
}

/// An object a write brought to life ([`comes_to_life`]).
#[derive(Debug, Clone, Copy)]
pub(in crate::service) struct Alive {
    /// The object.
    pub(in crate::service) vo_id: VoId,
    /// The place of its member in a CONTRIBUTION; `None` for a direct write.
    pub(in crate::service) place: Option<usize>,
}

/// Refuse the write of `tx` when one of the objects it brought to life in
/// `ehr_id` (`alive`) is a second live one of what an EHR holds one of. It is
/// judged after the write's own rows, so two members of one CONTRIBUTION are
/// each other's second, and a member that deletes the first makes room.
///
/// NOTE: CNF master08 §`commit_contribution` E.2 has the creation of the existing root FOLDER
/// refused; a distinct root joins `EHR.folders` (RM ehr master04 §Folders).
///
/// NOTE: CNF master07 `create_composition-same_opt_twice` and master08 `two_commits_second_creation`
/// allow one create per persistent COMPOSITION, which CNF itself calls under debate in the SEC.
///
/// NOTE: CNF master08 §Combinations of data sets, B: "some servers might not accept the second
/// `COMPOSITION` if both `COMPOSITIONs` reference the same persistent OPT".
///
/// NOTE: no specification says what bringing back a deleted one is when a second lives; that it
/// is judged as a creation is our own design.
///
/// # Errors
/// [`ServiceError::Conflict`] naming the second object, and its member in a
/// CONTRIBUTION; the read's storage error.
pub(in crate::service) async fn refuse_second(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    alive: &[Alive],
) -> Result<(), ServiceError> {
    let ids: Vec<VoId> = alive.iter().map(|alive| alive.vo_id).collect();
    let Some(second) =
        crate::storage::ehr_repo::second_of_a_kind(tx, ehr_id, &ids, code::PERSISTENT).await?
    else {
        return Ok(());
    };
    let refusal = if second.kind == Kind::Composition.as_str() {
        duplicate_persistent(ehr_id, &second.template_id.unwrap_or_default())
    } else {
        let root = second.archetype.unwrap_or_default();
        let name = second.name.unwrap_or_default();
        ServiceError::conflict(format!(
            "EHR {ehr_id} already has a folder hierarchy rooted at {root:?} named {name:?}; \
             re-creating an existing directory is invalid (CNF schedule master08 \
             §commit_contribution E.2) — commit a modification, or a hierarchy with a \
             distinct root (RM ehr master04 §Folders)"
        ))
    };
    let place = alive
        .iter()
        .find(|alive| alive.vo_id == second.vo_id)
        .and_then(|alive| alive.place);
    Err(refusal.at_place(place))
}
