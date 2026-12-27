// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Parties moved to archival storage and back.
//!
//! RM demographic `master02-demographic_package.adoc` puts every PARTY in "its
//! own Version container" (§Versioning Semantics), and a relationship is
//! stored "as part of the data of the PARTY designated as the source" (§Party
//! Relationships), so an archival names parties alone. No openEHR spec governs
//! archiving: our own design.

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::{Missing, Refusal};
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use serde_json::json;
use sqlx::PgPool;

use crate::admin_fixture::{party_relationship, person, repository};
use crate::fixtures::vo_of;
use crate::party_binding_source::create;
use crate::typed_body::typed;

/// A `PERSON` named `name`.
async fn a_person(svc: &FerroEhrService, name: &str) -> VoId {
    create(svc, PartyKind::Person, &person(name, &json!([])))
        .await
        .0
}

/// How many versions of `party` are in the primary and in the archival tier,
/// and whether it is marked archived.
async fn tiers(pool: &PgPool, party: VoId) -> (i64, i64, bool) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM party.version_hot WHERE vo_id = $1), \
                (SELECT count(*) FROM party.version_cold WHERE vo_id = $1), \
                EXISTS (SELECT 1 FROM party.vo_head \
                         WHERE vo_id = $1 AND archived_at IS NOT NULL)",
    )
    .bind(party.0)
    .fetch_one(pool)
    .await
    .expect("the tiers read")
}

/// Whether `result` is the refusal of an id that names no party.
fn no_such_party(result: &Result<(), ServiceError>) -> bool {
    matches!(
        result,
        Err(ServiceError::NotFound(Refusal {
            kind: Missing::Party,
            ..
        }))
    )
}

/// A relationship's container id is refused as an id that names nothing is,
/// and the refusal covers the party named beside it, which moves on its own.
#[tokio::test]
async fn a_relationship_id_is_refused_like_an_unknown_party() {
    let (_db, pool, svc) = repository().await;
    let source = a_person(&svc, "Jane Doe").await;
    let target = a_person(&svc, "John Doe").await;
    let related = svc
        .party_relationship_create(WriteRequest::new(typed(&party_relationship(
            "contact",
            &source.to_string(),
            &target.to_string(),
        ))))
        .await
        .expect("the relationship commits");
    let relationship = VoId(
        vo_of(related.body["uid"]["value"].as_str().expect("uid"))
            .parse()
            .expect("a container id"),
    );

    for named in [vec![relationship], vec![source, relationship]] {
        let refused = svc.archive_parties(&named).await;
        assert!(no_such_party(&refused), "{refused:?}");
        let refused = svc.restore_archived_parties(&named).await;
        assert!(no_such_party(&refused), "{refused:?}");
    }
    assert_eq!(tiers(&pool, source).await, (1, 0, false), "nothing moved");

    svc.archive_parties(&[source]).await.expect("archived");
    assert_eq!(tiers(&pool, source).await, (0, 1, true));
}

/// A restore moves the rows of an archived party back and drops its mark. It
/// leaves a party that is not archived as it is, and an unknown id refuses the
/// whole list.
#[tokio::test]
async fn a_restore_moves_an_archived_party_back() {
    let (_db, pool, svc) = repository().await;
    let party = a_person(&svc, "Jane Doe").await;
    svc.restore_archived_parties(&[party])
        .await
        .expect("a party that is not archived stays as it is");
    assert_eq!(tiers(&pool, party).await, (1, 0, false));

    svc.archive_parties(&[party]).await.expect("archived");
    let unknown = VoId(uuid::Uuid::now_v7());
    let refused = svc.restore_archived_parties(&[party, unknown]).await;
    assert!(no_such_party(&refused), "{refused:?}");
    assert_eq!(tiers(&pool, party).await, (0, 1, true), "nothing moved");

    svc.restore_archived_parties(&[party])
        .await
        .expect("restored");
    assert_eq!(tiers(&pool, party).await, (1, 0, false));
}
