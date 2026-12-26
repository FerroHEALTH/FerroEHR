// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who may change what a party's memberships, care relationship and record
//! subjects say: the `write_care_relationship` grant scoped by the providers
//! and target kinds its elements name, or an administrator (draft access
//! control decision procedure, Writing Relationships). No openEHR spec
//! governs who writes a party: our own design over that procedure.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body \
              the caller facts are derived from"
)]

use openehr_base::validate::InvariantViolation;
use serde_json::Value;
use uuid::Uuid;

use super::{CallerFact, FactValue, care_of, subject};
use crate::error::ServiceError;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::grants::capabilities::{Capabilities, Credentials, Grant};
use crate::party_binding::grants::derive::GrantFacts;
use crate::party_binding::grants::operation::{Operation, PROVIDER, TARGET_KIND};
use crate::party_binding::policy_mark::TERMINOLOGY;
use crate::storage::error::StorageError;
use crate::storage::version_repo::gate::party_statement::body_before;
use crate::versioning::Kind;
use openehr_rm::draft::access_control::terminology::{CareRelationship, Term};

/// Refuses the commit `committed` of a `PERSON`, an `ORGANISATION`, a
/// `GROUP` or a `PARTY_RELATIONSHIP` its caller may not write
/// ([`check_care_writer`]), and returns whether the commit changed the
/// memberships, care relationships or record subjects.
///
/// A party's version is judged on what `facts` changes against the last
/// earlier body (#5640); its logical deletion changes none (RM common
/// `master06-change_control_package.adoc` §Logical Deletion), nor does a
/// lifecycle state alone (#5628). Every version of a standalone relationship,
/// a deletion included, is judged on each relationship it held or holds,
/// whatever it changes (draft access control decision procedure, Writing
/// Relationships). Our own design over that procedure.
///
/// # Errors
/// The `403` of [`check_care_writer`], then the `422` of
/// [`same_care_subject`], and a storage failure.
pub(crate) async fn check_care(
    tx: &mut sqlx::PgConnection,
    mapping: &BindingMapping,
    committed: &crate::versioning::change::Committed,
    facts: Option<&Facts>,
    prior: Option<&crate::storage::version_repo::gate::Prior>,
) -> Result<bool, ServiceError> {
    let standalone = committed.kind == Kind::PartyRelationship;
    if !standalone
        && !matches!(
            committed.kind,
            Kind::Person | Kind::Organisation | Kind::Group
        )
    {
        return Ok(false);
    }
    let after = match facts {
        Some(facts) => &facts.grants,
        None if standalone => &GrantFacts::default(),
        None => return Ok(false),
    };
    let before = match body_before(tx, (committed.vo_id, committed.sys_version), prior).await? {
        Some(body) => {
            let body: Value = serde_json::from_str(&body).map_err(StorageError::BodyDecode)?;
            GrantFacts::of(committed.kind, &body)
        }
        None => GrantFacts::default(),
    };
    let changed = care_changes(&before.facts, &after.facts);
    let subjects = !same_subjects(&before.subjects, &after.subjects);
    let written = if standalone {
        held_care(&before.facts, &after.facts)
    } else {
        changed.clone()
    };
    if written.is_empty() && !subjects {
        return Ok(false);
    }
    check_care_writer(tx, mapping, committed.vo_id.0, &written).await?;
    if standalone && facts.is_some() {
        same_care_subject(before.care_source, after.care_source)?;
    }
    Ok(!changed.is_empty() || subjects)
}

/// Refuses a version of a relationship that was a care relationship of the
/// subject `before` when it is now one of `after`, another subject or none.
///
/// The record a care relationship opens is that of its subject, so a version
/// that moved it would close one record and open another under one history
/// (draft access control package, ITS-REST Resources, Care Relationships). Our
/// own design over that package.
///
/// # Errors
/// [`ServiceError::ValidationFailed`] (`422`) naming `/source`, or `/name`
/// when the version is no care relationship.
fn same_care_subject(before: Option<Uuid>, after: Option<Uuid>) -> Result<(), ServiceError> {
    let Some(subject) = before.filter(|subject| after != Some(*subject)) else {
        return Ok(());
    };
    let care = CareRelationship::UnderCareOf;
    let violation = if after.is_some() {
        InvariantViolation::at(
            "/source",
            format!("the source of a care relationship of this subject is its PERSON {subject}"),
        )
    } else {
        InvariantViolation::at(
            "/name",
            format!(
                "a later version of a care relationship is a PARTY_RELATIONSHIP named {}::{}",
                care.terminology(),
                care.code()
            ),
        )
    };
    Err(ServiceError::ValidationFailed(vec![violation]))
}

/// Whether `fact` is a care relationship, a membership or a kinship: what
/// only a writer of care relationships writes.
fn is_care(fact: &CallerFact) -> bool {
    matches!(
        fact.value,
        FactValue::Team(_) | FactValue::Care(_) | FactValue::Kin(_)
    )
}

/// The care relationships and memberships `before` or `after` holds, each
/// once: what a write of a standalone relationship writes, whether or not it
/// changes them.
fn held_care<'f>(before: &'f [CallerFact], after: &'f [CallerFact]) -> Vec<&'f FactValue> {
    let mut held: Vec<&FactValue> = Vec::new();
    for fact in before.iter().chain(after).filter(|fact| is_care(fact)) {
        if !held.contains(&&fact.value) {
            held.push(&fact.value);
        }
    }
    held
}

/// The care relationships and memberships among `before` and `after` that
/// the other does not hold, matched one to one by kind, what they state and
/// `time_validity`, whatever their order: what a commit removed and added.
pub(super) fn care_changes<'f>(
    before: &'f [CallerFact],
    after: &'f [CallerFact],
) -> Vec<&'f FactValue> {
    let mut added: Vec<&CallerFact> = after.iter().filter(|fact| is_care(fact)).collect();
    let mut removed = Vec::new();
    for fact in before.iter().filter(|fact| is_care(fact)) {
        let found = added.iter().position(|other| {
            other.kind == fact.kind
                && other.value == fact.value
                && other.validity == fact.validity
                && other.about == fact.about
        });
        match found {
            Some(at) => {
                added.swap_remove(at);
            }
            None => removed.push(&fact.value),
        }
    }
    removed.extend(added.into_iter().map(|fact| &fact.value));
    removed
}

/// Whether `before` and `after` declare the same record subjects, by
/// namespace and id, whatever their order.
pub(super) fn same_subjects(
    before: &[subject::DeclaredSubject],
    after: &[subject::DeclaredSubject],
) -> bool {
    let sorted = |held: &[subject::DeclaredSubject]| {
        let mut subjects: Vec<_> = held
            .iter()
            .map(|declared| declared.subject.clone())
            .collect();
        subjects.sort();
        subjects
    };
    sorted(before) == sorted(after)
}

/// Refuses a commit that wrote the care relationships, memberships or
/// record subjects of `party` when its caller is no administrator of
/// `mapping` and no [`Operation::WriteCareRelationship`] grant covers each of
/// `changed`.
///
/// Any such grant covers a kinship. A care relationship needs a grant whose
/// [`PROVIDER`] elements name its provider and whose [`TARGET_KIND`] elements
/// name its target's RM type; a membership one naming a provider of the
/// `ORGANISATION` it targets, or of the `GROUP`'s ([`membership_providers`]);
/// a `GROUP` of no provider is an administrator's alone. Draft access control decision procedure, Writing Relationships; our own
/// design over it.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) naming the grant, or the relationship
/// no grant covers; a storage failure.
async fn check_care_writer(
    tx: &mut sqlx::PgConnection,
    mapping: &BindingMapping,
    party: Uuid,
    changed: &[&FactValue],
) -> Result<(), ServiceError> {
    if crate::party_binding::protect::administrator(mapping) {
        return Ok(());
    }
    let capabilities = Capabilities::current();
    let grants: Vec<Credentials<'_>> = capabilities
        .of(Operation::WriteCareRelationship)
        .map(Grant::credentials)
        .collect();
    if grants.is_empty() {
        return Err(no_grant(party));
    }
    for value in changed {
        let covered = match value {
            FactValue::Care(care) => grants.iter().any(|grant| {
                grant.identifiers(PROVIDER).contains(&care.provider)
                    && grant
                        .words(TARGET_KIND)
                        .iter()
                        .any(|kind| kind.trim() == care.kind.rm_type())
            }),
            FactValue::Team(team) => {
                let providers = membership_providers(tx, *team).await?;
                grants.iter().any(|grant| {
                    grant
                        .identifiers(PROVIDER)
                        .iter()
                        .any(|provider| providers.contains(provider))
                })
            }
            // NOTE: draft decision procedure, Writing Relationships, a kinship names no provider
            // and admits no one, so any write_care_relationship grant covers it.
            FactValue::Code(_) | FactValue::Kin(_) => true,
        };
        if !covered {
            return Err(uncovered(party, value));
        }
    }
    Ok(())
}

/// The providers a membership of `team` is written for: the identifiers
/// `binding_provider` holds for `team`, an `ORGANISATION`, and for each
/// `ORGANISATION` `team`, a `GROUP`, is a member of, read on `tx`.
async fn membership_providers(
    tx: &mut sqlx::PgConnection,
    team: Uuid,
) -> Result<Vec<care_of::ProviderKey>, StorageError> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT p.issuer, p.id FROM binding_provider p WHERE p.party_id = $1 \
         UNION SELECT p.issuer, p.id FROM binding_caller_fact f \
         JOIN binding_provider p ON p.party_id = f.target_id \
         WHERE f.party_id = $1 AND f.kind = 'member_of'",
    )
    .bind(team)
    .fetch_all(&mut *tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(issuer, id)| care_of::ProviderKey::new(issuer, id))
        .collect())
}

/// The `403` of a caller holding no [`Operation::WriteCareRelationship`]
/// grant that changed what the party `party` says.
fn no_grant(party: Uuid) -> ServiceError {
    ServiceError::not_permitted(format!(
        "this version writes the care relationships of party {party} ({}::{} or {}::{}), a \
         kinship ({TERMINOLOGY}::related_to) or the record subjects it declares \
         ({TERMINOLOGY}::{}): only a caller holding the {} \
         grant, such as the care delivery environment's ADT system, or an administrator \
         writes them",
        CareRelationship::MemberOf.terminology(),
        CareRelationship::MemberOf.code(),
        CareRelationship::UnderCareOf.terminology(),
        CareRelationship::UnderCareOf.code(),
        openehr_rm::draft::access_control::terminology::RecordSubject::RecordSubject.code(),
        Operation::WriteCareRelationship
    ))
}

/// The `403` of a change of party `party`, `value`, that no
/// [`Operation::WriteCareRelationship`] grant of the caller covers.
fn uncovered(party: Uuid, value: &FactValue) -> ServiceError {
    let what = match value {
        FactValue::Care(care) => format!(
            "a care relationship in the care of the provider {} to a target of kind {}",
            care.provider,
            care.kind.rm_type()
        ),
        FactValue::Team(team) => format!(
            "a membership of {team}, whose providers no grant names (a GROUP that belongs to \
             no ORGANISATION carrying an identifier is written by an administrator alone)"
        ),
        FactValue::Code(_) | FactValue::Kin(_) => String::new(),
    };
    ServiceError::not_permitted(format!(
        "this version of party {party} writes {what}: no {} grant of the caller names that \
         provider among its {PROVIDER} elements{}",
        Operation::WriteCareRelationship,
        match value {
            FactValue::Care(_) => format!(" with that kind among its {TARGET_KIND} elements"),
            FactValue::Team(_) | FactValue::Code(_) | FactValue::Kin(_) => String::new(),
        }
    ))
}
