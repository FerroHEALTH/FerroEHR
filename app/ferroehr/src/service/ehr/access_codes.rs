// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The codes a record's own `EHR_ACCESS` settings name in an actor scope, held
//! to the value sets the access policy in force binds: `care_roles` and
//! `organisation_type` (draft access control Terminology, Value Sets).
//!
//! The evaluator compares both by terminology and code, so a directive naming a
//! code outside its value set can never match anyone: a deny would hold for
//! nobody. A commit and an extract import refuse it `422` naming the code by its
//! path, as the policy's own write does. An archive load restores what was
//! stored and reports each record that names one. No openEHR spec governs the
//! check: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 10): EHR_ACCESS.settings is the RM-mandated \
              open slot (RM ehr access_control_settings.adoc — abstract, implementation-dependent \
              by specification)"
)]

use std::collections::{BTreeMap, BTreeSet};

use openehr_base::validate::InvariantViolation;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde_json::Value;

use crate::access_policy::care::CareFacts;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::admin::types::DumpLoadFailReport;
use crate::service::ehr::access_parties::{Landing, read_scheme};

/// The attribute of an actor scope that holds a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Attribute {
    /// `ACCESS_ACTOR_SCOPE.care_roles`.
    CareRole,
    /// `ACCESS_ACTOR_SCOPE.organisation_type`.
    OrganisationType,
}

/// One code the settings name.
#[derive(Debug, Clone)]
pub(in crate::service) struct ScopeCode {
    /// Its path in the `EHR_ACCESS`.
    path: String,
    /// The attribute that holds it.
    attribute: Attribute,
    /// The code.
    coded: DvCodedText,
}

/// Every code the directives and exclusions of `read` name in an actor scope,
/// their exceptions included.
pub(in crate::service) fn scope_codes(read: &AccessDirectiveSettings) -> Vec<ScopeCode> {
    let mut named = Vec::new();
    for (list, directives) in [
        ("directives", read.directives.as_deref()),
        ("exclusions", read.exclusions.as_deref()),
    ] {
        for (at, directive) in directives.unwrap_or_default().iter().enumerate() {
            collect(&format!("/settings/{list}/{at}"), directive, &mut named);
        }
    }
    named
}

/// The codes of `directive` at `path` and of its exceptions.
fn collect(path: &str, directive: &AccessDirective, named: &mut Vec<ScopeCode>) {
    for (index, scope) in directive.applies_to.iter().flatten().enumerate() {
        let at = format!("{path}/applies_to/{index}");
        for (role, coded) in scope.care_roles.iter().flatten().enumerate() {
            named.push(ScopeCode {
                path: format!("{at}/care_roles/{role}"),
                attribute: Attribute::CareRole,
                coded: coded.clone(),
            });
        }
        if let Some(coded) = &scope.organisation_type {
            named.push(ScopeCode {
                path: format!("{at}/organisation_type"),
                attribute: Attribute::OrganisationType,
                coded: coded.clone(),
            });
        }
    }
    for (index, exception) in directive.exceptions.iter().flatten().enumerate() {
        collect(&format!("{path}/exceptions/{index}"), exception, named);
    }
}

impl FerroEhrService {
    /// Refuses `settings` about to be put in force that name a party neither the
    /// demographic store nor `landing` holds, or a code outside the value set the
    /// access policy in force binds, or one nobody could check.
    ///
    /// # Errors
    /// The refusals of [`Self::check_parties`];
    /// [`ServiceError::ValidationFailed`] (`422`) naming each such code by its
    /// path; the `503` of [`Self::confirm_policy`].
    pub(in crate::service) async fn check_settings_in_force(
        &self,
        settings: &Value,
        landing: &Landing,
    ) -> Result<(), ServiceError> {
        let read = read_scheme(settings)?;
        self.check_parties(&read, landing).await?;
        let named = scope_codes(&read);
        if named.is_empty() {
            return Ok(());
        }
        self.confirm_policy(false, true).await?;
        let in_force = self.access_policy().in_force();
        let mut wrong = Vec::new();
        for code in &named {
            wrong.extend(self.scope_code_refusal(in_force.care(), code).await);
        }
        if wrong.is_empty() {
            Ok(())
        } else {
            Err(ServiceError::ValidationFailed(wrong))
        }
    }

    /// The refusal of `code`: outside the value set `facts` bind for its
    /// attribute, or judged by nobody.
    async fn scope_code_refusal(
        &self,
        facts: CareFacts<'_>,
        code: &ScopeCode,
    ) -> Option<InvariantViolation> {
        match code.attribute {
            Attribute::CareRole => self
                .care_role(facts, &code.path, &code.coded)
                .await
                .refusal(),
            Attribute::OrganisationType => {
                self.organisation_type(facts, &code.path, &code.coded).await
            }
        }
    }

    /// The remarks on the loaded EHRs of `named` whose settings name a code
    /// outside its value set, or one nobody could check: each EHR is loaded with
    /// what the archive holds, and the remark tells the operator to look at it.
    ///
    /// Each distinct code is asked about once, so a terminology server that does
    /// not answer costs one wait per code and never one per EHR.
    pub(in crate::service) async fn archived_code_remarks(
        &self,
        named: &[(EhrId, Vec<ScopeCode>)],
        loaded: &[EhrId],
    ) -> Vec<DumpLoadFailReport> {
        let loaded: BTreeSet<EhrId> = loaded.iter().copied().collect();
        if !named.iter().any(|(ehr_id, _)| loaded.contains(ehr_id)) {
            return Vec::new();
        }
        if let Err(error) = self.confirm_policy(false, true).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the access policy could not be confirmed; the loaded settings are checked \
                 against the copy held"
            );
        }
        let in_force = self.access_policy().in_force();
        let mut held = BTreeMap::new();
        let mut remarks = Vec::new();
        for (ehr_id, codes) in named {
            if !loaded.contains(ehr_id) {
                continue;
            }
            let mut paths = Vec::new();
            for code in codes {
                let phrase = &code.coded.defining_code;
                let key = (
                    code.attribute,
                    phrase.terminology_id.value.as_str(),
                    phrase.code_string.as_str(),
                );
                let refused = match held.get(&key) {
                    Some(refused) => *refused,
                    None => {
                        let refusal = self.scope_code_refusal(in_force.care(), code).await;
                        *held.entry(key).or_insert(refusal.is_some())
                    }
                };
                if refused {
                    paths.push(code.path.as_str());
                }
            }
            if !paths.is_empty() {
                remarks.push(DumpLoadFailReport {
                    entity_type: "EHR_ACCESS".to_owned(),
                    entity_id: ehr_id.to_string(),
                    dump_status: true,
                    error: Some(format!(
                        "loaded, and its settings name a code outside the value set the access \
                         policy binds, or one that could not be checked, so a directive naming it \
                         may match nobody: {}",
                        paths.join(", ")
                    )),
                });
            }
        }
        if !remarks.is_empty() {
            tracing::warn!(
                records = remarks.len(),
                "loaded access settings name codes outside their value set, or unchecked"
            );
        }
        remarks
    }
}
