// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the erasure of a party reads beside many others (#8785): GDPR Art. 17 has it done
//! without undue delay, however many parties the store holds. No openEHR spec governs a
//! physical deletion or an index: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::storage::erasure;
use ferroehr::storage::version_repo::tier::freeze;
use serde_json::json;
use sqlx::{Connection as _, PgPool};

use crate::admin_fixture::{party_relationship, person, repository};
use crate::erasure_of_an_archive::buffers_of;
use crate::fixtures::{create_party, create_relationship, uv};
use crate::stated_commit_texts::in_schema;

/// The tables that grow with the parties of others.
const PARTIES: &[&str] = &[
    "party.version_hot",
    "party.version_cold",
    "party.node_hot",
    "party.node_cold",
    "party.vo_attestation_hot",
    "party.vo_attestation_cold",
];

async fn a_person(svc: &FerroEhrService) -> VoId {
    create_party(svc, uv(&person("Jane Doe", &json!([])), "249", None))
        .await
        .expect("a PERSON")
}

async fn related(svc: &FerroEhrService, source: VoId, target: VoId) -> VoId {
    let body = party_relationship("contact", &source.to_string(), &target.to_string());
    create_relationship(svc, uv(&body, "249", None))
        .await
        .expect("a relationship")
}

/// Stores `count` more relationships between parties of others, each attested and in a
/// CONTRIBUTION of its own, half of them archived, and has the planner know them.
async fn others(pool: &PgPool, svc: &FerroEhrService, count: u32) {
    let (source, target) = (a_person(svc).await, a_person(svc).await);
    let model = related(svc, source, target).await;
    let own = |text: &str| {
        format!("replace(replace({text}, '{source}', o.source::text), '{target}', o.target::text)")
    };
    let (body, node) = (own("m.body"), own("to_jsonb(m)::text"));
    let sql = format!(
        "CREATE TEMPORARY TABLE other ON COMMIT DROP AS \
           SELECT gen_random_uuid() AS vo_id, gen_random_uuid() AS contribution_id, \
                  gen_random_uuid() AS commit_audit_id, gen_random_uuid() AS source, \
                  gen_random_uuid() AS target, \
                  CASE WHEN n % 2 = 0 THEN 'hot' ELSE 'cold' END AS tier \
             FROM generate_series(1, {count}) n; \
         INSERT INTO contribution (id, commit_audit_id) \
           SELECT contribution_id, commit_audit_id FROM other; \
         INSERT INTO version (tier, vo_id, kind, sys_version, trunk_version, \
                creating_system_id, contribution_id, commit_audit_id, committed_at, body) \
           SELECT o.tier, o.vo_id, m.kind, 1, 1, 'other.example', o.contribution_id, \
                  o.commit_audit_id, now(), {body} \
             FROM other o JOIN version m ON m.vo_id = '{model}'; \
         INSERT INTO node SELECT x.* FROM other o JOIN node m ON m.vo_id = '{model}', \
              LATERAL jsonb_populate_record(NULL::node, ({node})::jsonb \
                || jsonb_build_object('vo_id', o.vo_id, 'tier', o.tier)) x; \
         INSERT INTO vo_attestation (tier, vo_id, sys_version, contribution_id, \
                at_committal, data) \
           SELECT tier, vo_id, 1, contribution_id, false, '{{}}'::jsonb FROM other"
    );
    in_schema(pool, "party", &sql).await;
    let mut conn = acquire(pool).await.expect("a connection");
    for sql in [
        "VACUUM ANALYZE party.contribution",
        "VACUUM ANALYZE party.version",
        "VACUUM ANALYZE party.node",
        "VACUUM ANALYZE party.vo_attestation",
    ] {
        sqlx::query(sql).execute(&mut *conn).await.expect(sql);
    }
}

/// The buffers the statements of `physical_party_delete` for `party` read of [`PARTIES`],
/// and their pages. They run in a transaction of the case, which can ask for its counts.
async fn read_to_erase(pool: &PgPool, party: VoId) -> (i64, i64) {
    let mut conn = acquire(pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    sqlx::query("SET LOCAL search_path = party, ext, public")
        .execute(&mut *tx)
        .await
        .expect("the store of the parties");
    let (before, pages) = buffers_of(&mut tx, PARTIES).await;
    let mut gone = erasure::relationships_naming(&mut tx, party)
        .await
        .expect("its relationships");
    assert_eq!(gone.len(), 1, "one names it");
    gone.push(party);
    let contributions = erasure::object_contribution_ids(&mut tx, &gone)
        .await
        .expect("their CONTRIBUTIONs");
    assert_eq!(contributions.len(), 2, "each has its own");
    let audits = erasure::object_commit_audit_ids(&mut tx, &gone, &contributions)
        .await
        .expect("their audits");
    erasure::delete_object_versions(&mut tx, &gone)
        .await
        .expect("the versions go");
    erasure::delete_orphan_contributions(&mut tx, &contributions)
        .await
        .expect("the CONTRIBUTIONs go");
    erasure::delete_orphan_commit_audits(&mut tx, &audits)
        .await
        .expect("the audits go");
    erasure::delete_object_index_rows(&mut tx, &gone)
        .await
        .expect("the heads go");
    let (after, _) = buffers_of(&mut tx, PARTIES).await;
    tx.commit().await.expect("the commit");
    (after - before, pages)
}

#[tokio::test]
async fn the_erasure_of_a_party_costs_the_same_beside_more_others() {
    let (_db, pool, svc) = repository().await;
    let (mut read, mut pages) = (Vec::new(), 0);
    for count in [10_000, 30_000] {
        others(&pool, &svc, count).await;
        for archived in [false, true] {
            let (party, other) = (a_person(&svc).await, a_person(&svc).await);
            let relationship = related(&svc, other, party).await;
            if archived {
                let mut conn = acquire(&pool).await.expect("a connection");
                let mut tx = conn.begin().await.expect("a transaction");
                sqlx::query("SET LOCAL search_path = party, ext, public")
                    .execute(&mut *tx)
                    .await
                    .expect("the store of the parties");
                freeze(&mut tx, &[party, relationship], None)
                    .await
                    .expect("archived");
                tx.commit().await.expect("the commit");
            }
            let (buffers, of) = read_to_erase(&pool, party).await;
            read.push(buffers);
            pages = of;
        }
    }
    let [live, archived, live_later, archived_later] = read[..] else {
        panic!("four erasures: {read:?}");
    };
    println!("buffers of the erasures: {read:?}, of {pages} pages");
    assert!(
        live_later * 2 <= live * 3 && archived_later * 2 <= archived * 3,
        "the others grew fourfold to {pages} pages, the erasures read {read:?}"
    );
    assert!(
        live_later * 4 < pages && archived_later * 4 < pages,
        "{read:?} buffers read of {pages} pages"
    );
}
