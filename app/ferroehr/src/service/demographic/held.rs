// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The judgement of a version the server itself makes of a stored party: a
//! SCIM write, a message of the identity feed, an adoption.
//!
//! Such a write takes the stored version and changes a part of it, so what it
//! answers for is that part. A rule, or a template, that came after the stored
//! version may refuse content the write never touched, and refusing the write
//! would leave a deactivated User with its access. So a violation the stored
//! version has already is let through and reported to the operator; one the
//! write brings is refused as on any commit. No openEHR spec governs this: our
//! own design. A sender's own document is judged whole.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the template passes read a canonical value (#6003)"
)]

use openehr_base::validate::InvariantViolation;
use openehr_sdt::flat::validation::{
    validate_archetype_conformance, validate_archetype_conformance_incomplete,
};
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::Value;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::demographic::template::{TemplateFit, refusal, violations};
use crate::service::demographic::validate::{Container, party_rules};
use crate::service::ehr::validation::validate_rm_invariants_for_commit;
use crate::versioning::Kind;
use crate::versioning::body::Body;
use crate::versioning::lifecycle::state;

/// The stored version a write replaces.
#[derive(Clone, Copy)]
pub(super) struct Held<'a> {
    pub(super) body: &'a Value,
    /// Whether it may lack what its template or the RM demands
    /// (RM common master06 §Incomplete Content).
    incomplete: bool,
}

impl<'a> Held<'a> {
    /// The stored version `body` in the state `lifecycle`.
    pub(super) fn new(body: &'a Value, lifecycle: &str) -> Self {
        Self {
            body,
            incomplete: matches!(lifecycle, state::INCOMPLETE | state::ABANDONED),
        }
    }
}

/// The violations of a new version, told apart by the version it replaces.
#[derive(Debug, Default)]
struct Judged {
    /// Those the write brings.
    brought: Vec<InvariantViolation>,
    /// Those the stored version has already.
    kept: Vec<InvariantViolation>,
}

impl Judged {
    /// `found` in the new version against those `stored` finds in the held one,
    /// each stored one accounting for one of the new version.
    fn new(
        found: Vec<InvariantViolation>,
        stored: impl FnOnce() -> Vec<InvariantViolation>,
    ) -> Self {
        if found.is_empty() {
            return Self::default();
        }
        let mut stored: Vec<(String, String)> = stored()
            .into_iter()
            .map(|violation| (unindexed(&violation.path), violation.message))
            .collect();
        let (kept, brought) = found.into_iter().partition(|violation| {
            let place = unindexed(&violation.path);
            let held = stored
                .iter()
                .position(|(path, message)| *path == place && *message == violation.message);
            held.map(|at| stored.swap_remove(at)).is_some()
        });
        Self { brought, kept }
    }
}

/// `path` without its list positions, which move when a write adds or removes
/// a member before the one that is wrong.
fn unindexed(path: &str) -> String {
    path.split_inclusive(['[', ']', '/', ':'])
        .filter(|part| {
            let name = part.trim_end_matches(['[', ']', '/', ':']);
            name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit())
        })
        .collect()
}

/// The violations a check of a commit found, or the failure it met.
fn found(checked: Result<(), ServiceError>) -> Result<Vec<InvariantViolation>, ServiceError> {
    match checked {
        Ok(()) => Ok(Vec::new()),
        Err(ServiceError::ValidationFailed(violations)) => Ok(violations),
        Err(ServiceError::Unprocessable { violation, .. }) => {
            Ok(vec![InvariantViolation::here(violation.to_string())])
        }
        Err(other) => Err(other),
    }
}

/// How `body` fits `wt`, with the violations of `held` it keeps.
///
/// A value an incomplete `held` lacks stays missing: only a complete version
/// was accepted without it.
///
/// # Errors
/// [`ServiceError::ValidationFailed`] for a wrong value `held` does not have.
fn template_fit(
    body: &Value,
    held: Held<'_>,
    wt: &WebTemplate,
) -> Result<(TemplateFit, Vec<InvariantViolation>), ServiceError> {
    let relaxed = |body| violations(validate_archetype_conformance_incomplete(body, wt));
    let full = |body| violations(validate_archetype_conformance(body, wt));
    let wrong = Judged::new(relaxed(body), || relaxed(held.body));
    if !wrong.brought.is_empty() {
        return Err(refusal(wrong.brought));
    }
    let missing = Judged::new(full(body), || {
        if held.incomplete {
            relaxed(held.body)
        } else {
            full(held.body)
        }
    });
    let fit = if missing.brought.is_empty() {
        TemplateFit::Complete
    } else {
        TemplateFit::Incomplete(missing.brought)
    };
    Ok((fit, missing.kept))
}

impl FerroEhrService {
    /// [`FerroEhrService::party_template_fit`] of a version that replaces `held`.
    ///
    /// # Errors
    /// [`ServiceError::ValidationFailed`] (`422`) naming each wrong value the
    /// write brings; the [`FerroEhrService::web_template`] refusals.
    pub(super) async fn party_change_fit(
        &self,
        body: &Value,
        template_id: &str,
        held: Held<'_>,
    ) -> Result<TemplateFit, ServiceError> {
        let wt = self.web_template(template_id).await?;
        Ok(template_fit(body, held, &wt)?.0)
    }

    /// The commit check of `body`, the next version of the party `id`, which
    /// replaces `held`: that of [`FerroEhrService::demographic_body_check`], on
    /// what the write changes. What `held` breaks already is reported.
    ///
    /// # Errors
    /// The refusals of [`FerroEhrService::demographic_body_check`] for a violation
    /// the write brings.
    pub(super) async fn demographic_change_check(
        &self,
        kind: Kind,
        (id, body): (VoId, &Body),
        held: Held<'_>,
        incomplete: bool,
    ) -> Result<(), ServiceError> {
        let container = Container::Existing(id);
        match self
            .demographic_body_check(kind, body, incomplete, Some(container))
            .await
        {
            Err(ServiceError::ValidationFailed(_) | ServiceError::Unprocessable { .. }) => {}
            answered => return answered,
        }
        let rm_type = kind.as_str();
        let body = body.clone().into_canonical();
        // Each pass is judged by itself, so one the stored version fails hides none after it.
        let stored = found(party_rules(rm_type, held.body, container))?;
        let shape = Judged::new(found(party_rules(rm_type, &body, container))?, || stored);
        let stored = found(validate_rm_invariants_for_commit(
            held.body,
            rm_type,
            held.incomplete,
        ))?;
        let model = Judged::new(
            found(validate_rm_invariants_for_commit(
                &body, rm_type, incomplete,
            ))?,
            || stored,
        );
        let brought: Vec<_> = shape.brought.into_iter().chain(model.brought).collect();
        if !brought.is_empty() {
            return Err(ServiceError::ValidationFailed(brought));
        }
        let mut kept = shape.kept;
        kept.extend(model.kept);
        if let Some(wt) = self.mapped_definition(rm_type, &body).await? {
            let (fit, stored) = template_fit(&body, held, &wt)?;
            if let TemplateFit::Incomplete(missing) = fit
                && !incomplete
            {
                return Err(refusal(missing));
            }
            kept.extend(stored);
        }
        report(rm_type, id, &kept);
        Ok(())
    }
}

/// Reports the violations `kept` in the party `id`: their places and never a
/// value, since a message can quote one.
fn report(rm_type: &str, id: VoId, kept: &[InvariantViolation]) {
    let mut places: Vec<&str> = kept
        .iter()
        .map(|violation| violation.path.as_str())
        .collect();
    places.sort_unstable();
    places.dedup();
    crate::telemetry::metrics::metrics()
        .validation_failures
        .add(
            u64::try_from(kept.len()).unwrap_or(u64::MAX),
            &[opentelemetry::KeyValue::new("pass", "held")],
        );
    tracing::warn!(
        party = %id,
        rm_type,
        places = ?places,
        "a stored party breaks a rule in force today: this write left that as it was, and a \
         write of the whole party has to correct it"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str, message: &str) -> InvariantViolation {
        InvariantViolation::at(path, message)
    }

    /// A stored violation passes wherever its list position moved to, once; the
    /// second of its kind and one of another kind are the write's own.
    #[test]
    fn only_what_the_write_brings_is_refused() {
        let judged = Judged::new(
            vec![
                at("/details/items[0]/value", "wrong code"),
                at("/details/items[3]/value", "wrong code"),
                at("/details/items[0]/value", "wrong type"),
            ],
            || vec![at("/details/items[1]/value", "wrong code")],
        );
        assert_eq!(judged.kept, [at("/details/items[0]/value", "wrong code")]);
        assert_eq!(
            judged.brought,
            [
                at("/details/items[3]/value", "wrong code"),
                at("/details/items[0]/value", "wrong type"),
            ]
        );
    }

    /// A node id is no list position.
    #[test]
    fn a_node_id_stays_in_the_path() {
        assert_eq!(
            unindexed("/details[id2]/items[at0003]/value"),
            "/details[id2]/items[at0003]/value"
        );
        assert_eq!(unindexed("/items[12]/value"), unindexed("/items[2]/value"));
        assert_ne!(unindexed("/items[id1]"), unindexed("/items[id2]"));
    }
}
