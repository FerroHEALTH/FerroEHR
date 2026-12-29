// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The load of a dump that was made before an erasure (#8695, GDPR Art. 17): what was
//! erased here is left out and told, and comes back only when the operator names it.
//! No openEHR spec governs a dump or a physical deletion: our own design.

use std::collections::BTreeSet;

use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::dump_load::ArchiveProgress;
use ferroehr::service::admin::types::{DumpLoadFailReport, ExportSpec};
use openehr_rm::prelude::PartyRelationship;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::admin_fixture::{archive_dir, party_relationship, person, repository, seed_full_ehr};
use crate::erasure_reach::{KEPT_OF_A_PERSON, KEPT_OF_AN_EHR, listed, naming};
use crate::fixtures::{create_party, create_relationship, uv};
use crate::operator_acts::{drained, recording};
use crate::whole_repository::WholeRepository as _;

/// The ids `reports` name.
fn named(reports: &[DumpLoadFailReport]) -> BTreeSet<String> {
    reports.iter().map(|r| r.entity_id.clone()).collect()
}

/// How many of `ids` the store holds as an EHR, a party or a relationship.
async fn held(pool: &PgPool, ids: &[Uuid]) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM clinical.ehr WHERE id = ANY($1)) \
              + (SELECT count(*) FROM party.vo_head WHERE vo_id = ANY($1))",
    )
    .bind(ids)
    .fetch_one(pool)
    .await
    .expect("the records")
}

/// A new PERSON of this name.
async fn made(svc: &FerroEhrService, name: &str) -> VoId {
    let called = json!([{ "_type": "ELEMENT", "archetype_node_id": "at0003",
                          "name": { "_type": "DV_TEXT", "value": "name" },
                          "value": { "_type": "DV_TEXT", "value": name } }]);
    let body = uv(&person(name, &called), "249", None);
    create_party(svc, body).await.expect("a PERSON")
}

#[tokio::test]
async fn a_load_leaves_out_what_was_erased_here_until_the_operator_names_it() {
    let (_db, pool, svc) = repository().await;
    let (svc, trail) = recording(svc, &pool).await;
    let (erased, kept) = (seed_full_ehr(&svc).await, seed_full_ehr(&svc).await);
    let (gone, other) = (made(&svc, "Gone").await, made(&svc, "Other").await);
    let knows = party_relationship("knows", &gone.to_string(), &other.to_string());
    let knows = create_relationship(&svc, uv::<PartyRelationship, _>(&knows, "249", None));
    let related = knows.await.expect("a relationship");
    let contribution: Uuid =
        sqlx::query_scalar("SELECT contribution_id FROM party.version WHERE vo_id = $1")
            .bind(gone.0)
            .fetch_one(&pool)
            .await
            .expect("its CONTRIBUTION");
    let dir = archive_dir();
    let dumped = svc.export_ehrs(dir.clone(), ExportSpec::canonical_json(1));
    dumped.await.expect("dumped");
    svc.admin_ehr_delete(erased).await.expect("erased");
    svc.physical_party_delete(gone).await.expect("erased");

    let left_out = [erased.0, gone.0, related.0];
    let ids: BTreeSet<String> = left_out.iter().map(Uuid::to_string).collect();
    let loaded = svc.load_bringing_back(&dir, &[]).await.expect("the load");
    assert_eq!(named(&loaded.erased), ids);
    assert_eq!(
        named(&loaded.reports),
        BTreeSet::from([kept.to_string(), other.to_string()]),
        "the others are here already"
    );
    let left = naming(&pool, "clinical", &[erased.to_string()]).await;
    let more: Vec<_> = left.difference(&listed(KEPT_OF_AN_EHR)).cloned().collect();
    assert!(more.is_empty(), "the EHR is back in {more:?}");
    let of_the_person = [
        gone.to_string(),
        related.to_string(),
        contribution.to_string(),
    ];
    let left = naming(&pool, "party", &of_the_person).await;
    let kept_of_it = listed(KEPT_OF_A_PERSON);
    let more: Vec<_> = left.difference(&kept_of_it).cloned().collect();
    assert!(more.is_empty(), "the PERSON is back in {more:?}");

    let loaded = svc.load_bringing_back(&dir, &left_out).await;
    let loaded = loaded.expect("the load");
    assert!(loaded.erased.is_empty(), "{:?}", loaded.erased);
    assert_eq!(loaded.brought_back, BTreeSet::from(left_out));
    assert!(named(&loaded.reports).is_disjoint(&ids), "{loaded:?}");
    assert_eq!(held(&pool, &left_out).await, 3, "each one named is back");
    drained(svc, trail).await;
    let recorded: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_trail WHERE resource_id LIKE 'erased-record-loaded:%'",
    )
    .fetch_one(&pool)
    .await
    .expect("the access records");
    assert_eq!(recorded, 3, "each has an access record that says so");
    std::fs::remove_dir_all(&dir).expect("the archive is removed");
}

/// An EHR and a PERSON come back with the access record that says so, or not at all.
#[tokio::test]
async fn an_erased_record_does_not_come_back_without_its_access_record() {
    let (_db, pool, svc) = repository().await;
    let (svc, trail) = recording(svc, &pool).await;
    let ehr = seed_full_ehr(&svc).await;
    let gone = made(&svc, "Gone").await;
    let dir = archive_dir();
    let dumped = svc.export_ehrs(dir.clone(), ExportSpec::canonical_json(1));
    dumped.await.expect("dumped");
    svc.admin_ehr_delete(ehr).await.expect("erased");
    svc.physical_party_delete(gone).await.expect("erased");
    for statement in [
        "CREATE FUNCTION audit.refused() RETURNS trigger LANGUAGE plpgsql AS \
         'BEGIN RAISE EXCEPTION ''no room for the record''; END'",
        "CREATE TRIGGER refused BEFORE INSERT ON audit.access_log_entry \
         FOR EACH ROW EXECUTE FUNCTION audit.refused()",
    ] {
        sqlx::query(statement)
            .execute(&pool)
            .await
            .expect(statement);
    }
    for named in [ehr.0, gone.0] {
        let loaded = svc.load_bringing_back(&dir, &[named]).await;
        assert_eq!(
            held(&pool, &[named]).await,
            0,
            "back without its record: {loaded:?}"
        );
        let refused = loaded.expect_err("the load stops");
        assert!(
            matches!(refused, ferroehr::error::ServiceError::Unrecorded(_)),
            "{refused:?}"
        );
    }
    drained(svc, trail).await;
    std::fs::remove_dir_all(&dir).expect("the archive is removed");
}

/// A record that is erased while the load runs is left out as one erased before it: the
/// others of its segment are read by then.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_erased_while_the_load_runs_does_not_come_back() {
    let (_db, pool, svc) = repository().await;
    let ehrs = [seed_full_ehr(&svc).await, seed_full_ehr(&svc).await];
    let parties = [made(&svc, "Gone").await, made(&svc, "Other").await];
    let dir = archive_dir();
    // One segment holds them all.
    let dumped = svc.export_ehrs(dir.clone(), ExportSpec::canonical_json(100_000));
    dumped.await.expect("dumped");

    let erased = |done: ArchiveProgress| {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                if (done.ehrs, done.parties) == (1, 0) {
                    for ehr in ehrs {
                        svc.admin_ehr_delete(ehr).await.expect("erased");
                    }
                }
                if done.parties == 1 {
                    for party in parties {
                        svc.physical_party_delete(party).await.expect("erased");
                    }
                }
            });
        });
    };
    let prepared = FerroEhrService::prepare_load(&dir).expect("the archive");
    let loaded = svc.run_load(prepared, &erased).await.expect("the load");
    let ids = [ehrs[0].0, ehrs[1].0, parties[0].0, parties[1].0];
    assert_eq!(held(&pool, &ids).await, 0, "one is back: {loaded:?}");
    let mut told = named(&loaded.reports);
    told.extend(named(&loaded.erased));
    let ids: BTreeSet<String> = ids.iter().map(Uuid::to_string).collect();
    assert!(told.is_superset(&ids), "each is told: {loaded:?}");
    std::fs::remove_dir_all(&dir).expect("the archive is removed");
}
