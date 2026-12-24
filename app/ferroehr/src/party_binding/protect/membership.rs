// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The protection of a membership, a `PARTY_RELATIONSHIP` of its own whose
//! source is the member (#7192).
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! makes a relationship part of the data of its source, so a membership is
//! written by whoever may write its source: an administrator, the SCIM
//! client that owns a protected `PERSON` or `GROUP`, or, for a `PERSON`'s
//! coded `member_of`, a holder of the `write_care_relationship` grant, whose
//! scope the care check decides (#5617). A membership whose source is no
//! protected party is the care check's alone. No openEHR spec governs who
//! may write a party: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{PROVISIONER, Protected, administrator, owned, protected};
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::grants::caller::{FactKind, FactValue};
use crate::party_binding::grants::capabilities::Capabilities;
use crate::party_binding::grants::operation::Operation;
use crate::party_binding::policy_mark;
use crate::party_binding::store::parsed;
use crate::storage::version_repo::gate::Prior;
use crate::versioning::Kind;
use crate::versioning::change::Committed;

/// One member a membership names: its source's container, and whether the
/// membership carries the `member_of` code, a care team's.
type Member = (Uuid, bool);

/// Judges the commit `committed` of a standalone `PARTY_RELATIONSHIP`,
/// whose new head holds `facts` (`None` for a logical delete) and whose
/// version before held `before` ([`before`]), against the protection of the
/// member each membership it is, before or after the write, names as its
/// source.
///
/// # Errors
/// [`ServiceError::Forbidden`] (`403`) naming the member a caller may not
/// write; a storage error when a version cannot be read.
pub(crate) async fn membership(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    committed: &Committed,
    facts: Option<&Facts>,
    before: Option<&Facts>,
) -> Result<(), ServiceError> {
    if committed.kind != Kind::PartyRelationship || (mapping.is_empty() && !mapping.names_policy())
    {
        return Ok(());
    }
    let mut members: Vec<Member> = facts.map_or_else(Vec::new, members_of);
    members.extend(before.map_or_else(Vec::new, members_of));
    members.sort_unstable();
    members.dedup();
    if members.is_empty() || administrator(mapping) {
        return Ok(());
    }
    for (member, care) in members {
        let Some((kind, guarded)) = guarded(tx, mapping, member).await? else {
            continue;
        };
        let owner = match PROVISIONER.try_with(Clone::clone) {
            Ok(issuer) => {
                let held = [None, None];
                owned(
                    tx,
                    mapping,
                    (kind, VoId(member), held),
                    (&[&guarded], None),
                    &issuer,
                )
                .await?
            }
            Err(_) => false,
        };
        // The client that owns a policy party may take it out of a team, never into one.
        if guarded.policy.is_some() && !(owner && facts.is_none()) {
            return Err(refused(committed.vo_id, kind, member));
        }
        let roster = care
            && kind == Kind::Person
            && Capabilities::current().holds(Operation::WriteCareRelationship);
        if !(owner || roster) {
            return Err(refused(committed.vo_id, kind, member));
        }
    }
    Ok(())
}

/// The members the memberships `facts` holds name: the `PERSON` source of
/// one of the mapped membership archetype, and the source of a coded
/// `member_of`.
fn members_of(facts: &Facts) -> Vec<Member> {
    let coded: Vec<Uuid> = facts
        .grants
        .facts
        .iter()
        .filter(|fact| fact.kind == FactKind::MemberOf)
        .filter(|fact| matches!(fact.value, FactValue::Team(_)))
        .filter_map(|fact| fact.about)
        .collect();
    let mut members: Vec<Member> = coded.iter().map(|member| (*member, true)).collect();
    members.extend(
        facts
            .member
            .filter(|member| !coded.contains(member))
            .map(|member| (member, false)),
    );
    members
}

/// What the version of the standalone `PARTY_RELATIONSHIP` before
/// `committed` held under `mapping`, read off `prior` when it carries that
/// body, else from storage; `None` when it held none, and when `mapping`
/// protects nothing a membership could name.
///
/// # Errors
/// A storage failure, and a stored body that is no JSON.
pub(crate) async fn before(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    committed: &Committed,
    prior: Option<&Prior>,
) -> Result<Option<Facts>, ServiceError> {
    if mapping.is_empty() && !mapping.names_policy() {
        return Ok(None);
    }
    let body: Option<String> = match prior {
        Some(prior) => prior.last_body.as_ref().map(|(_, _, body)| body.clone()),
        None => {
            sqlx::query_scalar(
                "SELECT v.body FROM version v WHERE v.vo_id = $1 AND v.sys_version < $2 \
             AND v.body IS NOT NULL ORDER BY v.sys_version DESC LIMIT 1",
            )
            .bind(committed.vo_id)
            .bind(committed.sys_version)
            .fetch_optional(&mut *tx)
            .await?
        }
    };
    Ok(match body {
        Some(body) => Some(parsed(Kind::PartyRelationship, &body, mapping)?),
        None => None,
    })
}

/// The kind of the party `member` and what its last version holding a body
/// holds that is protected, with its policy mark; `None` when it is no party
/// of this store or nothing of it is protected.
async fn guarded(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    member: Uuid,
) -> Result<Option<(Kind, Protected)>, ServiceError> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT v.kind, v.body FROM version v WHERE v.vo_id = $1 AND v.body IS NOT NULL \
         ORDER BY v.sys_version DESC LIMIT 1",
    )
    .bind(member)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((kind, body)) = row else {
        return Ok(None);
    };
    let Some(kind) = Kind::from_type(&kind) else {
        return Ok(None);
    };
    let mut guarded = protected(mapping, kind, &parsed(kind, &body, mapping)?);
    if mapping.names_policy() && policy_mark::marked(tx, VoId(member)).await? {
        guarded.mark_policy(Some("a version of it held policy content".to_owned()));
    }
    Ok(guarded.protected().then_some((kind, guarded)))
}

/// The refusal of the membership `relationship` whose source, the `kind`
/// `member`, the caller may not write.
fn refused(relationship: VoId, kind: Kind, member: Uuid) -> ServiceError {
    ServiceError::not_permitted(format!(
        "the PARTY_RELATIONSHIP {relationship} is a membership of the {} {member}, which the \
         party binding protects: only an administrator, the SCIM client that owns it, or for \
         a PERSON's {}::member_of a caller holding the {} grant writes it",
        kind.as_str(),
        policy_mark::TERMINOLOGY,
        Operation::WriteCareRelationship
    ))
}
