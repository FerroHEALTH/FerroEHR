// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit-validation choke point for every EHR-owned kind — the
//! structural validators for `EHR_STATUS` / `EHR_ACCESS` / FOLDER, the
//! COMPOSITION RM + terminology + template validation, the
//! `validate_for_commit` dispatch shared by the direct and CONTRIBUTION write
//! paths, and the `VERSIONED_COMPOSITION` cross-version invariants.
//!
//! Spec: RM ehr `ehr_status.adoc` / `ehr_access.adoc` /
//! `versioned_composition.adoc`; RM common `folder.adoc` + inherited
//! `locatable.adoc` (`Links_valid`, `Archetype_node_id_valid`),
//! `archetyped.adoc` (`Rm_version_valid`), `link.adoc` (meaning/type/target
//! 1..1) and `feeder_audit_details.adoc` (`System_id_valid`); RM common
//! master06 §Incomplete Content (the `553|incomplete|` relaxation); ITS-REST
//! `responses/422.yaml`; CNF `master06 §Test Data Sets`
//! (INVALID class 2).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the commit interior carries the canonical \
              fragment the seam produced once; stored-content serving"
)]

use openehr_base::validate::InvariantViolation;
use serde_json::Value;

use super::kind_rules::{validate_ehr_status, validate_folder};
use crate::config::profile::SpecProfile;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::telemetry::stage::{self, Stage};
use crate::versioning::Kind;
use crate::versioning::notice::{Notice, Unchecked};
use crate::versioning::profile::read_as_released;
use crate::versioning::released::only_released;
use openehr_rm::prelude::Composition;
use openehr_sdt::rm_instance::{ValidationKind, ValidationMessage};

/// The instance size, in JSON nodes, above which the COMPOSITION validation
/// passes hand their worker off before running.
///
/// The two passes cost about 260 ns per JSON node (`benches/validation.rs`), so
/// 400 nodes reaches the top of tokio's 10 to 100 µs budget between await
/// points (<https://docs.rs/tokio/latest/tokio/task/fn.block_in_place.html>).
const VALIDATION_HANDOFF_NODES: usize = 400;

/// The RM object count past which the typed passes hand their worker off: the
/// [`VALIDATION_HANDOFF_NODES`] budget of 400 at about three JSON nodes per RM object
/// (an object, its `_type` and a leaf or two). No spec governs this: our own
/// estimate.
const VALIDATION_HANDOFF_OBJECTS: usize = 133;

/// A COMPOSITION handed to the commit validation: typed RM, or the canonical
/// value a `553|incomplete|` commit and the CONTRIBUTION route still carry.
#[derive(Clone, Copy)]
pub(in crate::service) enum Submitted<'a> {
    /// The typed COMPOSITION.
    Typed(&'a Composition),
    /// Its canonical value.
    Canonical(&'a Value),
}

/// Returns whether the typed `root` holds more than `limit` RM objects, with
/// the walk stopping as soon as the answer is known.
fn exceeds_object_count(root: &Composition, limit: usize) -> bool {
    use openehr_rm::v1_2::access::{RmObject, as_rm_object};
    let mut pending: Vec<&dyn RmObject> = vec![as_rm_object(root)];
    let mut seen: usize = 0;
    while let Some(node) = pending.pop() {
        seen += 1;
        if seen > limit {
            return true;
        }
        pending.extend(node.children().map(|(_, _, child)| child));
    }
    false
}

/// Runs one CPU-bound validation pass as `stage`, relieving this worker of its other
/// tasks first when `hand_off` says the instance is large enough to hold it
/// past tokio's budget.
///
/// [`tokio::task::block_in_place`] avoids copying the instance across a task
/// boundary; it panics on a current-thread runtime, which runs the pass inline.
///
/// No openEHR spec governs runtime scheduling — our own design.
fn run_validation_pass<T>(stage: Stage, hand_off: bool, pass: impl FnOnce() -> T) -> T {
    let _stage = stage::enter(stage);
    if hand_off
        && matches!(
            tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()),
            Ok(tokio::runtime::RuntimeFlavor::MultiThread)
        )
    {
        return tokio::task::block_in_place(pass);
    }
    pass()
}

/// Returns whether `value` carries more than `limit` JSON nodes.
///
/// The walk stops as soon as the answer is known, so a large instance costs
/// `limit` steps and a small one costs its own size. It is iterative because
/// the depth of a submitted instance is the client's choice.
fn exceeds_node_count(value: &Value, limit: usize) -> bool {
    let mut pending = vec![value];
    let mut seen: usize = 0;
    while let Some(node) = pending.pop() {
        seen += 1;
        if seen > limit {
            return true;
        }
        match node {
            Value::Array(items) => pending.extend(items.iter()),
            Value::Object(fields) => pending.extend(fields.values()),
            _ => {}
        }
    }
    false
}

impl FerroEhrService {
    /// Validates an incoming COMPOSITION against its operational template before
    /// it is persisted, for the JSON and FLAT paths.
    ///
    /// The RM invariant and terminology passes always run; the archetype pass
    /// runs on a declared, resolved template. Every violation is a `422`
    /// (ITS-REST `responses/422.yaml`). `incomplete` relaxes the lower limits to
    /// zero (RM common master06 §Incomplete Content). `party_rule` runs the
    /// identified-party rule in the RM pass ([`crate::privacy`]), whose findings
    /// refuse first. A valid COMPOSITION answers with the codes nobody could
    /// check.
    ///
    /// # Errors
    /// [`ServiceError::ValidationFailed`] carrying every privacy finding, else
    /// every RM/terminology/template violation (→ 422); [`ServiceError`] from
    /// a failing template resolution.
    #[expect(
        clippy::as_conversions,
        reason = "per-pass failure counts widen exactly for the metrics facade: usize \
                  is at most 64 bits on every supported target"
    )]
    pub(in crate::service) async fn validate_composition_for_commit(
        &self,
        composition: Submitted<'_>,
        incomplete: bool,
        party_rule: bool,
    ) -> Result<Vec<Notice>, ServiceError> {
        use openehr_sdt::flat::validation;
        use openehr_sdt::rm_instance;
        let hand_off = match composition {
            Submitted::Typed(typed) => exceeds_object_count(typed, VALIDATION_HANDOFF_OBJECTS),
            Submitted::Canonical(value) => exceeds_node_count(value, VALIDATION_HANDOFF_NODES),
        };
        // NOTE: a `553|incomplete|` commit keeps the canonical-JSON passes by
        // decision (#6002): its body need not read as strict typed RM.
        let mut parties = Vec::new();
        let mut messages = run_validation_pass(Stage::Rules, hand_off, || match composition {
            Submitted::Typed(typed) if party_rule => {
                rm_instance::validate_rm_and_terminology_typed_visiting(typed, &mut |path, node| {
                    crate::privacy::PrivacyPolicy::check_typed_node(
                        "COMPOSITION",
                        path,
                        node,
                        &mut parties,
                    );
                })
            }
            Submitted::Typed(typed) => rm_instance::validate_rm_and_terminology_typed(typed),
            Submitted::Canonical(value) => {
                canonical_composition_messages(self.spec_profile, value, incomplete)
            }
        });
        crate::privacy::PrivacyPolicy::refuse(parties)?;
        let rm_terminology_failures = messages.len();
        let mut template_failures = 0;
        let mut binding_failures = 0;
        let mut notices = Vec::new();
        let template_id = match composition {
            Submitted::Typed(typed) => typed
                .archetype_details
                .as_ref()
                .and_then(|details| details.template_id.as_ref())
                .map(|id| id.value.as_str()),
            Submitted::Canonical(value) => value
                .pointer("/archetype_details/template_id/value")
                .and_then(Value::as_str),
        };
        if let Some(template_id) = template_id {
            let wt = self.commit_web_template(template_id).await?;
            let found = run_validation_pass(Stage::Template, hand_off, || match composition {
                Submitted::Typed(typed) => validation::conformance_typed(typed, &wt),
                Submitted::Canonical(value) if incomplete => {
                    validation::conformance_incomplete(value, &wt)
                }
                Submitted::Canonical(value) => validation::conformance(value, &wt),
            });
            messages.extend(found.violations);
            notices.extend(found.unchecked.into_iter().map(Notice::from));
            let of_a_slot = found.unasked.into_iter();
            notices.extend(of_a_slot.map(|check| Notice::unasked(check, Unchecked::MayFillSlot)));
            template_failures = messages.len() - rm_terminology_failures;
            // Archetype constraint bindings resolve against the routed
            // terminology servers (BASE `master12-terminology.adoc` §"Binding
            // Terminology Value-sets to Archetypes"), and the `553|incomplete|`
            // relaxation does not reach them: a code that IS present may not be
            // wrong (RM common master06 §Incomplete Content).
            let (bindings, unasked) = self.judge_bound_codes(found.bound).await;
            binding_failures = bindings.len();
            messages.extend(bindings);
            notices.extend(unasked);
        }
        if rm_terminology_failures > 0 {
            crate::telemetry::metrics::metrics()
                .validation_failures
                .add(
                    rm_terminology_failures as u64,
                    &[opentelemetry::KeyValue::new("pass", "rm_terminology")],
                );
        }
        if template_failures > 0 {
            crate::telemetry::metrics::metrics()
                .validation_failures
                .add(
                    template_failures as u64,
                    &[opentelemetry::KeyValue::new("pass", "template")],
                );
        }
        if binding_failures > 0 {
            crate::telemetry::metrics::metrics()
                .validation_failures
                .add(
                    binding_failures as u64,
                    &[opentelemetry::KeyValue::new("pass", "constraint_binding")],
                );
        }
        if messages.is_empty() {
            return Ok(notices);
        }
        let errors = messages
            .into_iter()
            .map(|m| InvariantViolation::at(m.path, m.message))
            .collect();
        Err(ServiceError::ValidationFailed(errors))
    }

    /// Validate a versioned object about to be committed (direct or via a
    /// CONTRIBUTION). COMPOSITIONs get full RM + terminology +
    /// template validation; the EHR-owned kinds (`EHR_STATUS` / `EHR_ACCESS`
    /// / FOLDER) get structural RM validation. Shared by the direct
    /// create/update path and the CONTRIBUTION path so neither can bypass
    /// validation.
    ///
    /// Demographic arms go to [`Self::demographic_commit_check`]; a party needs its container.
    ///
    /// The clinical arms additionally run the data-minimisation pass
    /// ([`crate::privacy`]) — the subject-reference rule and the
    /// identified-party rule — which the demographic arms must not:
    /// a party's name is the point of the demographic domain.
    ///
    /// # Errors
    /// [`ServiceError::ValidationFailed`] / [`ServiceError::Unprocessable`]
    /// when the content is invalid for its kind, or when the privacy policy
    /// refuses it (→ 422); [`ServiceError`] from a failing template resolution
    /// on the COMPOSITION arm.
    pub(crate) async fn validate_for_commit(
        &self,
        kind: Kind,
        data: &Value,
        incomplete: bool,
    ) -> Result<Vec<Notice>, ServiceError> {
        match kind {
            Kind::Composition => {
                self.privacy.enforce(kind.as_str(), data)?;
                self.validate_composition_for_commit(Submitted::Canonical(data), incomplete, false)
                    .await
            }
            Kind::EhrStatus => {
                self.privacy.enforce(kind.as_str(), data)?;
                validate_ehr_status(data, incomplete).map(|()| Vec::new())
            }
            Kind::EhrAccess => {
                self.privacy.enforce(kind.as_str(), data)?;
                self.validate_ehr_access_for_commit(data, incomplete)
                    .await
                    .map(|()| Vec::new())
            }
            Kind::Folder => {
                self.privacy.enforce(kind.as_str(), data)?;
                validate_folder(data, incomplete).map(|()| Vec::new())
            }
            Kind::Agent
            | Kind::Group
            | Kind::Organisation
            | Kind::Person
            | Kind::Role
            | Kind::PartyRelationship => self
                .demographic_commit_check(kind, data, incomplete, None)
                .await
                .map(|()| Vec::new()),
        }
    }
}

/// Runs the template-independent passes over the canonical value of a
/// COMPOSITION, by the classes of the release `profile` runs.
///
/// Content that only the released generation defines is judged by its classes
/// under `stable`; under `development` it is a violation that names the release.
pub(in crate::service) fn canonical_composition_messages(
    profile: SpecProfile,
    value: &Value,
    incomplete: bool,
) -> Vec<ValidationMessage> {
    use openehr_sdt::rm_instance;
    let mut messages = if incomplete {
        rm_instance::validate_rm_and_terminology_incomplete_as(value, "COMPOSITION")
    } else {
        rm_instance::validate_rm_and_terminology(value, "COMPOSITION")
    };
    let released = if messages.is_empty() {
        None
    } else {
        only_released(value, incomplete)
    };
    match (released, profile) {
        (Some(rm), SpecProfile::Stable) => {
            let mut judged = rm_instance::validate_rm_and_terminology_released(rm.rm(), incomplete);
            // A code no one stated is a stand-in's.
            judged.retain(|m| {
                let at = m.path.replace('[', "/").replace(']', "");
                m.kind != ValidationKind::Terminology || value.pointer(&at).is_some()
            });
            return judged;
        }
        (Some(_), SpecProfile::Development) => {
            messages.push(ValidationMessage {
                path: "/".to_owned(),
                message: profile.refuses_release(SpecProfile::Stable.rm()),
                kind: ValidationKind::WrongType,
            });
        }
        (None, _) => {}
    }
    messages
}

/// What a commit under `profile` would refuse a received COMPOSITION for, which
/// its RM release does not define; a commit itself asks as it stamps the version.
pub(in crate::service) fn later_than_profile(
    profile: SpecProfile,
    value: &Value,
) -> Option<InvariantViolation> {
    if profile != SpecProfile::Stable {
        return None;
    }
    let later = read_as_released(Kind::Composition, value).err()?;
    Some(InvariantViolation::here(format!(
        "the active spec_profile `{}` (RM {}) does not define this content: {later}",
        profile.as_str(),
        profile.rm().spec_version()
    )))
}

/// Runs the template-independent RM invariant and openEHR terminology passes
/// over a non-COMPOSITION commit body, folding every violation into one
/// `422`.
///
/// The RM class invariants (`RM/docs/UML/classes/org.openehr.rm.common.*.adoc`
/// §Invariants) bind every node of their shape at any depth, so the pass
/// applies to `EHR_STATUS`, `EHR_ACCESS`, FOLDER and demographic bodies alike.
/// `declared` is the root's RM type, used when the root carries no `_type`.
///
/// # Errors
/// [`ServiceError::ValidationFailed`] carrying every violation, keyed by its RM
/// instance path (→ 422), exactly as the COMPOSITION arm reports its
/// RM/terminology pass.
pub(in crate::service) fn validate_rm_invariants_for_commit(
    data: &Value,
    declared: &str,
    incomplete: bool,
) -> Result<(), ServiceError> {
    rm_verdict(if incomplete {
        openehr_sdt::rm_instance::validate_rm_and_terminology_incomplete_as(data, declared)
    } else {
        openehr_sdt::rm_instance::validate_rm_and_terminology(data, declared)
    })
}

/// The `422` of the RM class-invariant and terminology `messages` of a
/// commit body, counted on the validation metrics; none when there are none.
///
/// # Errors
/// [`ServiceError::ValidationFailed`] carrying every message at its path.
pub(in crate::service) fn rm_verdict(messages: Vec<ValidationMessage>) -> Result<(), ServiceError> {
    if messages.is_empty() {
        return Ok(());
    }
    crate::telemetry::metrics::metrics()
        .validation_failures
        .add(
            u64::try_from(messages.len()).unwrap_or(u64::MAX),
            &[opentelemetry::KeyValue::new("pass", "rm_terminology")],
        );
    Err(ServiceError::ValidationFailed(
        messages
            .into_iter()
            .map(|m| InvariantViolation::at(m.path, m.message))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{exceeds_node_count, run_validation_pass};
    use crate::error::ServiceError;
    use crate::service::ehr::kind_rules::{
        validate_ehr_access, validate_ehr_status, validate_folder,
    };
    use crate::telemetry::stage::Stage;

    /// The default `EHR_STATUS`, as the canonical value these validators read.
    fn initial_ehr_status() -> Value {
        openehr_its::json::to_canonical_value(&crate::service::ehr::service::initial_ehr_status(
            openehr_rm::Generation::default(),
        ))
    }

    /// The default `EHR_ACCESS`, as the canonical value these validators read.
    fn initial_ehr_access() -> Value {
        openehr_its::json::to_canonical_value(&crate::service::ehr::access::initial_ehr_access(
            openehr_rm::Generation::default(),
        ))
    }

    /// `EHR_STATUS.other_details` must be a concrete `ITEM_STRUCTURE`
    /// (RM ehr `ehr_status.adoc`): the four concrete subtypes pass, a foreign
    /// or missing `_type` rejects.
    #[test]
    fn ehr_status_other_details_type_is_enforced() {
        let with_other = |other: Value| {
            let mut st = initial_ehr_status();
            st.as_object_mut()
                .unwrap()
                .insert("other_details".into(), other);
            st
        };
        // Each subtype is spelled out at its own mandatory shape:
        // `ITEM_SINGLE.item` is `ELEMENT [1..1]`
        // (`org.openehr.rm.data_structures.item_single.adoc` §Attributes) while
        // ITEM_TREE/ITEM_LIST `items` and ITEM_TABLE `rows` are 0..1.
        for other in [
            json!({ "_type": "ITEM_TREE", "name": { "_type": "DV_TEXT", "value": "d" },
                    "archetype_node_id": "at0001" }),
            json!({ "_type": "ITEM_LIST", "name": { "_type": "DV_TEXT", "value": "d" },
                    "archetype_node_id": "at0001" }),
            json!({ "_type": "ITEM_SINGLE", "name": { "_type": "DV_TEXT", "value": "d" },
                    "archetype_node_id": "at0001",
                    "item": { "_type": "ELEMENT",
                              "name": { "_type": "DV_TEXT", "value": "e" },
                              "archetype_node_id": "at0002",
                              "value": { "_type": "DV_TEXT", "value": "v" } } }),
            json!({ "_type": "ITEM_TABLE", "name": { "_type": "DV_TEXT", "value": "d" },
                    "archetype_node_id": "at0001" }),
        ] {
            let ty = other["_type"].as_str().unwrap().to_owned();
            validate_ehr_status(&with_other(other), false)
                .unwrap_or_else(|e| panic!("{ty} other_details must be accepted: {e:?}"));
        }
        for bad in [
            json!({ "_type": "DV_TEXT", "value": "x" }),
            json!({ "value": "x" }),
        ] {
            let err = validate_ehr_status(&with_other(bad), false)
                .expect_err("non-ITEM_STRUCTURE other_details must be rejected");
            assert!(format!("{err:?}").contains("ITEM_STRUCTURE"), "got {err:?}");
        }
    }

    #[test]
    fn default_and_typical_ehr_status_are_accepted() {
        validate_ehr_status(&initial_ehr_status(), false).expect("default EHR_STATUS");
        // A subject identified via external_ref is still a PARTY_SELF (RM ehr
        // master04 §EHR Status).
        let identified = json!({
            "_type": "EHR_STATUS",
            "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                                  "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
                "rm_version": "1.2.0"
            },
            "name": { "_type": "DV_TEXT", "value": "EHR Status" },
            "subject": {
                "_type": "PARTY_SELF",
                "external_ref": {
                    "_type": "PARTY_REF",
                    "namespace": "conformance",
                    "type": "PERSON",
                    "id": { "_type": "GENERIC_ID", "value": "subj-1", "scheme": "id_scheme" }
                }
            },
            "is_queryable": true,
            "is_modifiable": false
        });
        validate_ehr_status(&identified, false).expect("identified PARTY_SELF EHR_STATUS");
    }

    /// The `553|incomplete|` relaxation reaches `EHR_STATUS` like every other
    /// committable kind: RM common master06 §Incomplete Content lifts the
    /// existence lower bounds ("mandatory attributes may be absent") with no
    /// content-type exclusion in any released text, so a status missing its
    /// mandatory `subject` (1..1) is refused complete and accepted incomplete.
    #[test]
    fn ehr_status_incomplete_lifts_mandatory_presence() {
        let mut status = initial_ehr_status();
        status.as_object_mut().unwrap().remove("subject");
        let err = validate_ehr_status(&status, false)
            .expect_err("a complete EHR_STATUS without its mandatory subject is refused");
        assert!(
            format!("{err:?}").contains("subject"),
            "the refusal names the absent mandatory attribute, got {err:?}"
        );
        validate_ehr_status(&status, true)
            .expect("an incomplete EHR_STATUS may omit mandatory attributes");
    }

    /// A subject typed with a foreign concrete `PARTY_PROXY` subtype
    /// (`PARTY_IDENTIFIED`) is rejected — `EHR_STATUS.subject` is monomorphic
    /// `PARTY_SELF` (RM ehr master04 §EHR Status).
    #[test]
    fn ehr_status_subject_wrong_type_is_rejected() {
        let bad = json!({
            "_type": "EHR_STATUS",
            "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                                  "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
                "rm_version": "1.2.0"
            },
            "name": { "_type": "DV_TEXT", "value": "EHR Status" },
            "subject": {
                "_type": "PARTY_IDENTIFIED",
                "external_ref": {
                    "_type": "PARTY_REF",
                    "namespace": "conformance",
                    "type": "PERSON",
                    "id": { "_type": "GENERIC_ID", "value": "subj-1", "scheme": "id_scheme" }
                }
            },
            "is_queryable": true,
            "is_modifiable": true
        });
        let err = validate_ehr_status(&bad, false)
            .expect_err("PARTY_IDENTIFIED subject must be rejected");
        let msg = format!("{err:?}");
        assert!(
            msg.contains("PARTY_SELF") && msg.contains("PARTY_IDENTIFIED"),
            "rejection should name the type mismatch, got: {msg}"
        );
    }

    /// An anonymous subject — empty `{}` or `{"_type":"PARTY_SELF"}` with no
    /// `external_ref` — is accepted (RM ehr master04 §EHR Status: "completely
    /// anonymous").
    #[test]
    fn anonymous_ehr_status_subject_is_accepted() {
        for subject in [json!({}), json!({ "_type": "PARTY_SELF" })] {
            let status = json!({
                "_type": "EHR_STATUS",
                "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID",
                                      "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
                    "rm_version": "1.2.0"
                },
                "name": { "_type": "DV_TEXT", "value": "EHR Status" },
                "subject": subject,
                "is_queryable": true,
                "is_modifiable": true
            });
            validate_ehr_status(&status, false).expect("anonymous PARTY_SELF EHR_STATUS");
        }
    }

    /// Every vendored `EHR_STATUS` data set the CNF corpus labels invalid
    /// (`master06 §Test Data Sets`, INVALID class 2) must be rejected.
    ///
    /// `001_ehr_status_subject_empty.json` is rejected too: its empty
    /// `PARTY_SELF` subject is valid, but like every fixture here it carries a
    /// root `archetype_node_id` with no `archetype_details` (RM common
    /// `locatable.adoc` `Archetyped_valid`). The empty subject is pinned by
    /// `anonymous_ehr_status_subject_is_accepted`.
    #[test]
    fn every_invalid_ehr_status_fixture_is_rejected() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/specs/openehr/CNF/tests/platform/robot/_resources/test_data_sets/ehr/invalid"
        );
        let mut checked = 0u32;
        for entry in std::fs::read_dir(dir).expect("read ehr/invalid") {
            let path = entry.expect("dir entry").path();
            if path.extension().and_then(std::ffi::OsStr::to_str) != Some("json") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read fixture");
            let status: Value = serde_json::from_str(&text).expect("parse fixture");
            assert!(
                validate_ehr_status(&status, false).is_err(),
                "invalid EHR_STATUS fixture was accepted: {}",
                path.display()
            );
            checked += 1;
        }
        assert_eq!(checked, 11, "expected 11 invalid EHR_STATUS fixtures");
    }

    /// `EHR_ACCESS` commit validation (RM ehr `ehr_access.adoc`): LOCATABLE
    /// structure enforced, a present `settings` must be a concrete
    /// `ACCESS_CONTROL_SETTINGS` subtype (its `_type` is the scheme name —
    /// `Scheme_valid`).
    #[test]
    fn ehr_access_commit_validation() {
        validate_ehr_access(&initial_ehr_access(), false).expect("the default EHR_ACCESS is valid");
        let err = validate_ehr_access(&json!({ "_type": "EHR_STATUS" }), false)
            .expect_err("foreign _type rejected");
        assert!(format!("{err:?}").contains("EHR_ACCESS"), "got {err:?}");
        let err = validate_ehr_access(&json!({
                   "_type": "EHR_ACCESS", "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_ACCESS.generic.v1" },
            "rm_version": "1.2.0"
        },
               }), false)
        .expect_err("missing name rejected");
        assert!(format!("{err:?}").contains("name"), "got {err:?}");
        let err = validate_ehr_access(
            &json!({
                "_type": "EHR_ACCESS",
                "name": { "_type": "DV_TEXT", "value": "EHR Access" },
                "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID",
                                      "value": "openEHR-EHR-EHR_ACCESS.generic.v1" },
                    "rm_version": "1.2.0"
                },
                "settings": { "scheme": "acme" }
            }),
            false,
        )
        .expect_err("settings without a concrete _type rejected (Scheme_valid)");
        assert!(format!("{err:?}").contains("Scheme_valid"), "got {err:?}");
    }

    /// FOLDER trees hold `OBJECT_REF` items only — never content by value
    /// (RM ehr master04 §Folders; RM common `folder.adoc`).
    #[test]
    fn folder_items_must_be_object_refs() {
        let good = json!({
            "_type": "FOLDER",
            "name": { "_type": "DV_TEXT", "value": "root" },
            "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
                "rm_version": "1.2.0"
            },
            "items": [{
                "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_COMPOSITION",
                "id": { "_type": "HIER_OBJECT_ID", "value": "8849182c-82ad-4088-a07f-48ead4180515" }
            }],
            "folders": [{
                "_type": "FOLDER",
                "name": { "_type": "DV_TEXT", "value": "sub" },
                "archetype_node_id": "at0001"
            }]
        });
        validate_folder(&good, false).expect("a ref-holding folder tree is valid");

        // A COMPOSITION by value inside items is rejected.
        let mut bad = good.clone();
        bad["items"][0] = json!({
            "_type": "COMPOSITION",
            "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
            "name": { "_type": "DV_TEXT", "value": "inline!" }
        });
        let err = validate_folder(&bad, false).expect_err("content by value must be rejected");
        assert!(format!("{err:?}").contains("OBJECT_REF"), "got {err:?}");

        // A sub-folder without a name violates LOCATABLE.name 1..1.
        let mut bad = good;
        bad["folders"][0].as_object_mut().unwrap().remove("name");
        let err = validate_folder(&bad, false).expect_err("nameless sub-folder rejected");
        assert!(format!("{err:?}").contains("name"), "got {err:?}");
    }

    /// The `FOLDER.items` PRESENCE duty is owned by the whole-instance RM pass
    /// (`OBJECT_REF`'s mandatory `id`/`namespace`/`type`), which relaxes exactly
    /// that layer on a `553|incomplete|` commit (RM common master06 §Incomplete
    /// Content) — so `validate_folder` needs no lifecycle special-casing of its
    /// own.
    #[test]
    fn folder_item_presence_is_owned_by_the_rm_pass() {
        let missing_id = json!({
            "_type": "FOLDER",
            "name": { "_type": "DV_TEXT", "value": "root" },
            "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
                "rm_version": "1.2.0"
            },
            "items": [{
                "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_COMPOSITION"
            }]
        });
        let err = validate_folder(&missing_id, false)
            .expect_err("an OBJECT_REF without its mandatory id is refused");
        assert!(
            matches!(err, ServiceError::ValidationFailed(_)),
            "the refusal comes from the RM pass, got {err:?}"
        );
        validate_folder(&missing_id, true)
            .expect("a 553|incomplete| commit may leave mandatory data missing");
    }

    /// A minimal valid FOLDER tree the LOCATABLE-rule tests below perturb.
    fn folder_fixture() -> Value {
        json!({
            "_type": "FOLDER",
            "name": { "_type": "DV_TEXT", "value": "root" },
            "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                                  "value": "openEHR-EHR-FOLDER.generic.v1" },
                "rm_version": "1.2.0"
            },
            "folders": [{
                "_type": "FOLDER",
                "name": { "_type": "DV_TEXT", "value": "sub" },
                "archetype_node_id": "at0001"
            }]
        })
    }

    /// `LOCATABLE.Links_valid` (`links /= Void implies not links.is_empty`,
    /// RM common `org.openehr.rm.common.locatable.adoc` §Invariants): a
    /// present-but-empty `links` list on any FOLDER node is refused; a
    /// non-empty one is accepted.
    #[test]
    fn folder_links_present_must_be_non_empty() {
        validate_folder(&folder_fixture(), false).expect("the baseline folder tree is valid");

        let mut bad = folder_fixture();
        bad["folders"][0]
            .as_object_mut()
            .unwrap()
            .insert("links".into(), json!([]));
        let err = validate_folder(&bad, false).expect_err("an empty links list must be rejected");
        assert!(
            format!("{err:?}").contains("links")
                && format!("{err:?}").contains("at least one member"),
            "got {err:?}"
        );

        let mut good = folder_fixture();
        good["folders"][0].as_object_mut().unwrap().insert(
            "links".into(),
            json!([{
                "_type": "LINK",
                "meaning": { "_type": "DV_TEXT", "value": "follow up" },
                "type": { "_type": "DV_TEXT", "value": "issue" },
                "target": { "_type": "DV_EHR_URI", "value": "ehr://example/x" }
            }]),
        );
        validate_folder(&good, false).expect("a non-empty links list is valid");
    }

    /// RM common `org.openehr.rm.common.locatable.adoc` §Attributes
    /// (`archetype_node_id`): at an archetype root the node id is the
    /// stringified `archetype_details.archetype_id`. A FOLDER without
    /// `archetype_details` stays valid — the attribute is 0..1.
    #[test]
    fn folder_archetype_root_node_id_must_match_details() {
        let mut bad = folder_fixture();
        bad["archetype_details"]["archetype_id"]["value"] = json!("openEHR-EHR-FOLDER.other.v1");
        let err =
            validate_folder(&bad, false).expect_err("a contradicting root identity is rejected");
        assert!(
            format!("{err:?}").contains("LOCATABLE.archetype_node_id"),
            "got {err:?}"
        );
    }

    /// RM common master03 §The LOCATABLE Class: `archetype_details` "is
    /// non-Void for archetype root points in data", where `archetype_node_id`
    /// "carries the archetype identifier". A directory root naming an
    /// archetype must carry it; a `553|incomplete|` commit and a nested
    /// FOLDER keep it optional.
    #[test]
    fn a_directory_archetype_root_needs_archetype_details() {
        let mut without = folder_fixture();
        without.as_object_mut().unwrap().remove("archetype_details");
        let err = validate_folder(&without, false)
            .expect_err("an archetype root without ARCHETYPED is refused");
        assert!(
            matches!(err, ServiceError::Unprocessable { .. })
                && format!("{err:?}").contains("archetype_details"),
            "got {err:?}"
        );
        validate_folder(&without, true).expect("a 553|incomplete| root may omit it");

        let mut nested = folder_fixture();
        nested["folders"][0]["archetype_node_id"] = json!("openEHR-EHR-FOLDER.episode.v1");
        validate_folder(&nested, false).expect("a nested FOLDER keeps archetype_details optional");
    }

    // ── the whole-instance RM class-invariant pass on the non-COMPOSITION
    //    commit arms ────────────────────────────────────────────────────────
    //
    // The RM class invariants are properties of the instance, not of the
    // resource kind, so a defect BELOW the root of an EHR_STATUS / FOLDER /
    // demographic body is a 422 exactly as it is inside a COMPOSITION.

    /// `ARCHETYPED.Rm_version_valid` (`not rm_version.is_empty`, RM common
    /// `org.openehr.rm.common.archetyped.adoc` §Invariants) on an `EHR_STATUS`
    /// commit: the block is below the root, so only the whole-instance pass
    /// reaches it. The populated twin stays accepted.
    #[test]
    fn ehr_status_empty_rm_version_is_refused() {
        let mut bad = initial_ehr_status();
        bad["archetype_details"]["rm_version"] = json!("");
        let err =
            validate_ehr_status(&bad, false).expect_err("an empty rm_version must be refused");
        assert!(
            format!("{err:?}").contains("Rm_version_valid"),
            "the refusal should name the invariant, got {err:?}"
        );
        validate_ehr_status(&initial_ehr_status(), false)
            .expect("a populated rm_version is accepted");
    }

    /// `LINK.meaning` is 1..1 (RM common `org.openehr.rm.common.link.adoc`
    /// §Attributes): a FOLDER carrying an incomplete LINK is refused, while the
    /// complete `ehr://` twin is accepted.
    #[test]
    fn folder_link_missing_meaning_is_refused() {
        let with_link = |link: Value| {
            let mut folder = folder_fixture();
            folder
                .as_object_mut()
                .unwrap()
                .insert("links".into(), json!([link]));
            folder
        };
        let err = validate_folder(
            &with_link(json!({
                "_type": "LINK",
                "type": { "_type": "DV_TEXT", "value": "issue" },
                "target": { "_type": "DV_EHR_URI", "value": "ehr://example.org/x" }
            })),
            false,
        )
        .expect_err("a LINK without its mandatory meaning must be refused");
        assert!(
            format!("{err:?}").contains("meaning"),
            "the refusal should name the missing attribute, got {err:?}"
        );

        validate_folder(
            &with_link(json!({
                "_type": "LINK",
                "meaning": { "_type": "DV_TEXT", "value": "follow up" },
                "type": { "_type": "DV_TEXT", "value": "issue" },
                "target": { "_type": "DV_EHR_URI", "value": "ehr://example.org/x" }
            })),
            false,
        )
        .expect("a complete LINK on a folder is accepted");
    }

    /// The invalid twin of the `ITEM_SINGLE` arm of
    /// [`ehr_status_other_details_type_is_enforced`]: `ITEM_SINGLE.item` is
    /// `ELEMENT [1..1]` (RM `data_structures`
    /// `org.openehr.rm.data_structures.item_single.adoc` §Attributes: "*1..1* |
    /// *item*: `ELEMENT`"), so an `EHR_STATUS.other_details` `ITEM_SINGLE`
    /// WITHOUT its item is a semantically invalid instance and must be refused
    /// as a validation failure — the branch the REST adapter renders 422 — not
    /// stored with a hole where the mandatory attribute belongs.
    #[test]
    fn ehr_status_other_details_item_single_without_item_is_refused() {
        let with_other = |other: Value| {
            let mut status = initial_ehr_status();
            status
                .as_object_mut()
                .unwrap()
                .insert("other_details".into(), other);
            status
        };
        let item_single = |item: Option<Value>| {
            let mut o = json!({
                "_type": "ITEM_SINGLE",
                "name": { "_type": "DV_TEXT", "value": "details" },
                "archetype_node_id": "at0001"
            });
            if let Some(item) = item {
                o.as_object_mut().unwrap().insert("item".into(), item);
            }
            o
        };

        let err = validate_ehr_status(&with_other(item_single(None)), false)
            .expect_err("an ITEM_SINGLE without its mandatory item must be refused");
        assert!(
            matches!(err, ServiceError::ValidationFailed(_)),
            "the refusal must be the validation-failed branch, got {err:?}"
        );
        assert!(
            format!("{err:?}").contains("item"),
            "the refusal should name the missing mandatory attribute, got {err:?}"
        );

        // The valid twin, so the refusal is proven specific to the missing
        // mandatory attribute rather than to ITEM_SINGLE as a shape.
        validate_ehr_status(
            &with_other(item_single(Some(json!({
                "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": "e" },
                "archetype_node_id": "at0002",
                "value": { "_type": "DV_TEXT", "value": "v" }
            })))),
            false,
        )
        .expect("an ITEM_SINGLE carrying its mandatory item is accepted");
    }

    /// `LOCATABLE.Links_valid` (`links /= Void implies not links.is_empty`, RM
    /// common `org.openehr.rm.common.locatable.adoc` §Invariants) on a node
    /// NESTED inside `EHR_STATUS.other_details`.
    #[test]
    fn ehr_status_nested_empty_links_are_refused() {
        let other_details = |links: Value| {
            json!({
                "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "details" },
                "archetype_node_id": "at0001",
                "items": [{
                    "_type": "CLUSTER",
                    "name": { "_type": "DV_TEXT", "value": "c" },
                    "archetype_node_id": "at0002",
                    "links": links,
                    "items": [{
                        "_type": "ELEMENT",
                        "name": { "_type": "DV_TEXT", "value": "e" },
                        "archetype_node_id": "at0003",
                        "value": { "_type": "DV_TEXT", "value": "v" }
                    }]
                }]
            })
        };
        let with_other = |other: Value| {
            let mut status = initial_ehr_status();
            status
                .as_object_mut()
                .unwrap()
                .insert("other_details".into(), other);
            status
        };
        let err = validate_ehr_status(&with_other(other_details(json!([]))), false)
            .expect_err("a nested present-but-empty links list must be refused");
        assert!(
            format!("{err:?}").contains("links")
                && format!("{err:?}").contains("at least one member"),
            "the refusal names the empty container (#1730 parse class), got {err:?}"
        );

        validate_ehr_status(
            &with_other(other_details(json!([{
                "_type": "LINK",
                "meaning": { "_type": "DV_TEXT", "value": "follow up" },
                "type": { "_type": "DV_TEXT", "value": "issue" },
                "target": { "_type": "DV_EHR_URI", "value": "ehr://example.org/x" }
            }]))),
            false,
        )
        .expect("a nested non-empty links list is accepted");
    }

    /// `FEEDER_AUDIT_DETAILS.System_id_valid` (`not system_id.is_empty`, RM
    /// common `org.openehr.rm.common.feeder_audit_details.adoc` §Invariants) on
    /// a FOLDER commit.
    #[test]
    fn folder_empty_feeder_system_id_is_refused() {
        let with_feeder = |system_id: &str| {
            let mut folder = folder_fixture();
            folder.as_object_mut().unwrap().insert(
                "feeder_audit".into(),
                json!({
                    "_type": "FEEDER_AUDIT",
                    "originating_system_audit": {
                        "_type": "FEEDER_AUDIT_DETAILS",
                        "system_id": system_id
                    }
                }),
            );
            folder
        };
        let err = validate_folder(&with_feeder(""), false)
            .expect_err("an empty feeder-audit system_id must be refused");
        assert!(
            format!("{err:?}").contains("System_id_valid"),
            "the refusal should name the invariant, got {err:?}"
        );
        validate_folder(&with_feeder("legacy-lab-1"), false)
            .expect("a populated feeder-audit system_id is accepted");
    }

    #[test]
    fn the_node_probe_answers_both_sides_of_its_limit() {
        // Five nodes: the root object, its two members, the inner object and its
        // one member.
        let small = json!({"_type": "COMPOSITION", "content": [{"_type": "SECTION"}]});
        assert!(!exceeds_node_count(&small, 400));
        assert!(!exceeds_node_count(&small, 5));
        assert!(exceeds_node_count(&small, 4));
        let wide = json!({"content": (0..500).map(|i| json!({"n": i})).collect::<Vec<_>>()});
        assert!(exceeds_node_count(&wide, 400));
        let deep = (0..64).fold(json!(1), |acc, _| json!({"items": [acc]}));
        assert!(!exceeds_node_count(&deep, 400));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_large_instance_hands_the_worker_off_and_still_returns_the_pass_answer() {
        assert_eq!(run_validation_pass(Stage::Rules, true, || 7_u8), 7);
    }

    #[tokio::test]
    async fn a_current_thread_runtime_runs_the_pass_inline_instead_of_panicking() {
        assert_eq!(run_validation_pass(Stage::Rules, true, || 7_u8), 7);
    }
}
