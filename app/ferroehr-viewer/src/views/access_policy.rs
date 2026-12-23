// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy page's props: the members of the `ACCESS_POLICY` of
//! one version, as the draft access control package defines them, with the
//! version's commit audit and what it changed.
//!
//! A coded value is shown by its rubric and a duration by its ISO 8601 form,
//! which the page writes in the user's language. No openEHR specification
//! governs the page: our own design.

use openehr_base::containers::NonEmptyVec;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_classification::AccessClassification;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_justification::AccessJustification;
use openehr_rm::draft::access_control::access_control::access_log_restriction::AccessLogRestriction;
use openehr_rm::draft::access_control::access_control::access_log_retention::AccessLogRetention;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::draft::access_control::access_control::access_retention_bound::AccessRetentionBound;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde::Serialize;

use crate::cdr::composition::VersionUid;
use crate::views::composition::{Commit, text};
use crate::views::policy_changes::{Change, changes};

/// The rubrics of a list of coded values, empty when the list is void.
fn rubrics(values: Option<&NonEmptyVec<DvCodedText>>) -> Vec<String> {
    values
        .into_iter()
        .flatten()
        .map(|coded| coded.value.clone())
        .collect()
}

/// Who an actor scope names: its role, its kind of caller, its relationship
/// to the subject or its type of organisation, by rubric; `None` when it names
/// a party, which the page counts.
fn named(scope: &AccessActorScope) -> Option<String> {
    [
        &scope.role,
        &scope.caller_kind,
        &scope.relationship,
        &scope.organisation_type,
    ]
    .into_iter()
    .flatten()
    .next()
    .map(|coded| coded.value.clone())
}

/// Who a list of actor scopes admits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Who {
    /// The roles, kinds and relationships named by rubric.
    pub named: Vec<String>,
    /// How many scopes name a party.
    pub parties: usize,
    /// Whether the list is void, which admits every caller.
    pub anyone: bool,
}

impl From<Option<&NonEmptyVec<AccessActorScope>>> for Who {
    fn from(scopes: Option<&NonEmptyVec<AccessActorScope>>) -> Self {
        let scopes: Vec<&AccessActorScope> = scopes.into_iter().flatten().collect();
        let named: Vec<String> = scopes.iter().filter_map(|scope| named(scope)).collect();
        Self {
            parties: scopes.len() - named.len(),
            anyone: scopes.is_empty(),
            named,
        }
    }
}

/// The care relationship rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Care {
    /// Whether clinical access needs a live care relationship.
    pub required: bool,
    /// How long after its end a relationship still admits access.
    pub grace: Option<String>,
    /// The purposes of use a relationship is a ground for; empty means the
    /// package's default.
    pub purposes: Vec<String>,
    /// The longest self-declared relationship, `None` when refused.
    pub self_declared: Option<String>,
}

/// A ground for access outside the care relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ground {
    /// The purposes of use it admits.
    pub purposes: Vec<String>,
    /// Whether it is an emergency access.
    pub emergency: bool,
    /// Who may use it.
    pub who: Who,
}

impl From<&AccessJustification> for Ground {
    fn from(justification: &AccessJustification) -> Self {
        Self {
            purposes: rubrics(Some(&justification.purposes)),
            emergency: justification.emergency,
            who: Who::from(justification.applies_to.as_ref()),
        }
    }
}

/// The data a scope covers, each kind of selector by its rubric or id.
fn covered(scope: &AccessDataScope) -> Vec<String> {
    let mut covered: Vec<String> = scope
        .archetypes
        .iter()
        .flatten()
        .map(|archetype| archetype.value.clone())
        .collect();
    covered.extend(scope.templates.iter().flatten().cloned());
    covered.extend(rubrics(scope.categories.as_ref()));
    covered.extend(rubrics(scope.sensitivities.as_ref()));
    covered.extend(rubrics(scope.confidentialities.as_ref()));
    covered.extend(scope.origins.iter().flatten().cloned());
    covered
}

/// A rule that labels a kind of data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    /// The rule's name.
    pub name: String,
    /// The data it labels.
    pub data: Vec<String>,
    /// The sensitivity labels and the confidentiality it gives.
    pub labels: Vec<String>,
}

impl From<&AccessClassification> for Classification {
    fn from(classification: &AccessClassification) -> Self {
        let mut labels = rubrics(classification.sensitivities.as_ref());
        labels.extend(
            classification
                .confidentiality
                .iter()
                .map(|coded| coded.value.clone()),
        );
        Self {
            name: text(&classification.name).to_owned(),
            data: covered(&classification.data),
            labels,
        }
    }
}

/// A directive of the controller or of the catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Directive {
    /// The directive's name.
    pub name: String,
    /// Its kind, by rubric.
    pub kind: String,
    /// Its effect, by rubric.
    pub effect: String,
    /// Who it applies to.
    pub who: Who,
    /// The operations it covers; empty means every one.
    pub operations: Vec<String>,
    /// Whether an emergency access overrides it.
    pub emergency_override: bool,
}

impl From<&AccessDirective> for Directive {
    fn from(directive: &AccessDirective) -> Self {
        Self {
            name: text(&directive.name).to_owned(),
            kind: directive.kind.value.clone(),
            effect: directive.effect.value.clone(),
            who: Who::from(directive.applies_to.as_ref()),
            operations: rubrics(directive.operations.as_ref()),
            emergency_override: directive.emergency_override,
        }
    }
}

/// What the subject's view of the access log withholds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restriction {
    /// The restriction's name.
    pub name: String,
    /// The kinds of accessor it covers.
    pub accessors: Vec<String>,
    /// The attributes withheld.
    pub withheld: Vec<String>,
    /// The laws it rests on.
    pub grounds: Vec<String>,
}

impl From<&AccessLogRestriction> for Restriction {
    fn from(restriction: &AccessLogRestriction) -> Self {
        Self {
            name: text(&restriction.name).to_owned(),
            accessors: rubrics(Some(&restriction.accessor_kinds)),
            withheld: rubrics(Some(&restriction.withheld)),
            grounds: rubrics(Some(&restriction.legal_grounds)),
        }
    }
}

/// A legal bound on the access log's retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bound {
    /// The period.
    pub period: String,
    /// The law it rests on.
    pub ground: String,
}

/// The bounds of a list, empty when void.
fn bounds(list: Option<&NonEmptyVec<AccessRetentionBound>>) -> Vec<Bound> {
    list.into_iter()
        .flatten()
        .map(|bound| Bound {
            period: bound.period.value.clone(),
            ground: bound.ground.value.clone(),
        })
        .collect()
}

/// How long the access log keeps its entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogRetention {
    /// Whether the controller declares itself bound by the EHDS Regulation.
    pub in_union: bool,
    /// The period, `None` for no end.
    pub period: Option<String>,
    /// The shortest periods the law sets.
    pub floors: Vec<Bound>,
    /// The longest periods the law allows.
    pub ceilings: Vec<Bound>,
}

impl From<&AccessLogRetention> for LogRetention {
    fn from(retention: &AccessLogRetention) -> Self {
        Self {
            in_union: retention.in_union,
            period: retention.period.as_ref().map(|period| period.value.clone()),
            floors: bounds(retention.floors.as_ref()),
            ceilings: bounds(retention.ceilings.as_ref()),
        }
    }
}

/// One version of the policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    /// The policy's name.
    pub name: String,
    /// The version id, the one an edit replaces.
    pub uid: String,
    /// The version's number.
    pub number: Option<u32>,
    /// The version's commit.
    pub commit: Commit,
    /// The care relationship rule.
    pub care: Care,
    /// Whether every clinical access declares a purpose of use.
    pub purpose_required: bool,
    /// The grounds outside the care relationships.
    pub grounds: Vec<Ground>,
    /// The rules that label kinds of data.
    pub classifications: Vec<Classification>,
    /// The confidentiality levels whose refused records read as absent.
    pub concealed: Vec<String>,
    /// The codes of those levels, the form's choices.
    pub concealed_codes: Vec<String>,
    /// The controller's rules.
    pub rules: Vec<Directive>,
    /// The directives a subject may accept by identifier.
    pub catalogue: Vec<Directive>,
    /// What the subject's view of the access log withholds.
    pub log_restrictions: Vec<Restriction>,
    /// How long the access log keeps its entries; `None` keeps them all.
    pub log_retention: Option<LogRetention>,
}

/// The members of a list, mapped, empty when void.
fn each<'a, T, U>(list: Option<&'a NonEmptyVec<T>>, map: impl Fn(&'a T) -> U) -> Vec<U> {
    list.into_iter().flatten().map(map).collect()
}

impl Policy {
    /// The policy `version` commits, `None` for a version without data.
    #[must_use]
    pub fn of(version: &OriginalVersion<AccessPolicy>) -> Option<Self> {
        let policy = version.data.as_ref()?;
        Some(Self {
            name: text(&policy.name).to_owned(),
            uid: version.uid.value().to_owned(),
            number: number(version),
            commit: Commit::from(&*version.commit_audit),
            care: Care {
                required: policy.care_relationship_required,
                grace: policy
                    .relationship_grace
                    .as_ref()
                    .map(|grace| grace.value.clone()),
                purposes: rubrics(policy.care_purposes.as_ref()),
                self_declared: policy
                    .self_declared_care
                    .as_ref()
                    .map(|period| period.value.clone()),
            },
            purpose_required: policy.purpose_required,
            grounds: each(policy.justifications.as_ref(), Ground::from),
            classifications: each(policy.classifications.as_ref(), Classification::from),
            concealed: rubrics(policy.concealed_confidentialities.as_ref()),
            concealed_codes: each(policy.concealed_confidentialities.as_ref(), |level| {
                level.defining_code.code_string.clone()
            }),
            rules: each(policy.rules.as_ref(), Directive::from),
            catalogue: each(policy.catalogue.as_ref(), Directive::from),
            log_restrictions: each(policy.log_restrictions.as_ref(), Restriction::from),
            log_retention: policy.log_retention.as_ref().map(LogRetention::from),
        })
    }
}

/// The number of `version`, read from its id.
fn number(version: &OriginalVersion<AccessPolicy>) -> Option<u32> {
    version.uid.value().parse::<VersionUid>().ok()?.number()
}

/// A version's row on the versions page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionRow {
    /// The version's number.
    pub number: Option<u32>,
    /// Whether it is the newest, the one the CDR evaluates.
    pub live: bool,
    /// The version's commit.
    pub commit: Commit,
    /// What it changed of the version before, `None` for the first.
    pub changes: Option<Vec<Change>>,
}

/// Every version of `history`, newest first.
#[must_use]
pub fn versions(history: &[OriginalVersion<AccessPolicy>]) -> Vec<VersionRow> {
    let before = history.iter().skip(1).map(Some).chain([None]);
    history
        .iter()
        .zip(before)
        .enumerate()
        .map(|(position, (version, before))| VersionRow {
            number: number(version),
            live: position == 0,
            commit: Commit::from(&*version.commit_audit),
            changes: before
                .and_then(|before| before.data.as_ref())
                .zip(version.data.as_ref())
                .map(|(before, after)| changes(before, after)),
        })
        .collect()
}

/// One committed version, its row and the policy it commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyVersion {
    /// The version's row.
    pub row: VersionRow,
    /// The policy, `None` for a version without data.
    pub policy: Option<Policy>,
}

impl PolicyVersion {
    /// The version `wanted` of `history`, `None` when it holds none.
    #[must_use]
    pub fn numbered(history: &[OriginalVersion<AccessPolicy>], wanted: u32) -> Option<Self> {
        history
            .iter()
            .zip(versions(history))
            .find(|(_, row)| row.number == Some(wanted))
            .map(|(version, row)| Self {
                row,
                policy: Policy::of(version),
            })
    }
}
