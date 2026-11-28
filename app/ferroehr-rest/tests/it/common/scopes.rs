// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A Basic user whose grant a test commits and withdraws in the party store
//! through a service of its own, so a replica's copy of the grants lags it.

use ferroehr::ids::VoId;
use ferroehr::party_binding::grants::bootstrap::{GrantElement, Granted, PersonGrant};
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::service::DEFAULT_SYSTEM_ID;
use ferroehr::service::demographic::precondition::Precondition;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use sqlx::PgPool;

/// The `PERSON` of the Basic user `user`, bound to his login with no grant.
pub(crate) async fn bound(pool: &PgPool, user: &str) -> uuid::Uuid {
    let committer = super::binding_service(pool);
    let (uid, _) =
        crate::party_binding_http::professional_of(&committer, super::BASIC_LOGIN, user, "532")
            .await;
    crate::party_binding_http::vo(&uid).0
}

/// A `ROLE` granting `person` the full scopes; its container.
pub(crate) async fn grant(pool: &PgPool, person: uuid::Uuid) -> VoId {
    holding(
        pool,
        person,
        Operation::HoldScopes,
        "scope",
        super::FULL_SCOPES,
    )
    .await
}

/// A `ROLE` granting `person` the role `role`; its container.
pub(crate) async fn grant_role(pool: &PgPool, person: uuid::Uuid, role: &str) -> VoId {
    holding(pool, person, Operation::HoldRoles, "role", role).await
}

/// A `ROLE` granting `person` `operation` over the space-separated `texts`,
/// each an element coded `code`; its container.
async fn holding(
    pool: &PgPool,
    person: uuid::Uuid,
    operation: Operation,
    code: &str,
    texts: &str,
) -> VoId {
    let committer = super::binding_service(pool);
    super::allowing(&committer, &[Operation::HoldRoles, Operation::HoldScopes]);
    let granted = committer
        .grant_person(&PersonGrant {
            person,
            operation,
            elements: texts
                .split_whitespace()
                .map(|text| GrantElement::Text {
                    code: code.to_owned(),
                    text: text.to_owned(),
                })
                .collect(),
        })
        .await
        .expect("the grant commits");
    match granted {
        Granted::Added { role, .. } => VoId(role),
        other => panic!("the PERSON held the grant before: {other:?}"),
    }
}

/// Deletes the `ROLE` `role`, at its first version.
pub(crate) async fn withdraw(pool: &PgPool, role: VoId) {
    let uid = format!("{}::{DEFAULT_SYSTEM_ID}::1", role.0);
    Box::pin(
        super::binding_service(pool).party_delete(
            PartyKind::Role,
            role,
            Precondition::parse(
                None,
                ferroehr::versioning::object_version_id::parse_uid_based_id(&uid)
                    .expect("a version uid")
                    .tree(),
            )
            .expect("a precondition"),
            WriteRequest::new(()),
        ),
    )
    .await
    .expect("the grant is withdrawn");
}
