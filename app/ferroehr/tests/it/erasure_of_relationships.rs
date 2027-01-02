// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `PARTY_RELATIONSHIP`s the erasure of a party takes with it (GDPR Art. 17, #8785).
//! An end names its party by a `HIER_OBJECT_ID`, `root` or `root::extension` (BASE
//! `base_types` master05 §Composite Identifiers and Case: compared without case), so the
//! root is what names the party. No openEHR spec governs a physical deletion: our own
//! design.

use std::collections::BTreeMap;

use ferroehr::db::acquire::acquire;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::storage::erasure::relationships_naming;
use ferroehr::storage::version_repo::tier::freeze;
use serde_json::json;
use sqlx::{Connection as _, PgPool};
use uuid::Uuid;

use crate::admin_fixture::{party_relationship, person, repository};
use crate::fixtures::{create_party, if_match, uv};
use crate::stated_commit_texts::in_schema;

/// Which version of a relationship names the party.
#[derive(Clone, Copy, Debug)]
enum Named {
    Latest,
    Earlier,
    Branch,
}

/// A `PERSON`.
async fn a_person(svc: &FerroEhrService) -> VoId {
    create_party(svc, uv(&person("Jane Doe", &json!([])), "249", None))
        .await
        .expect("a PERSON")
}

/// A relationship whose versions have the `ends` in turn, a source and a target each.
async fn related(svc: &FerroEhrService, ends: &[(&str, &str)]) -> VoId {
    let (mut uid, mut container) = (None::<String>, None);
    for (source, target) in ends {
        let body = party_relationship("contact", source, target);
        let written = match (&uid, container) {
            (Some(preceding), Some(vo)) => {
                let version = uv(&body, "251", Some(preceding));
                Box::pin(svc.party_relationship_update(vo, if_match(preceding), version)).await
            }
            _ => Box::pin(svc.party_relationship_create(uv(&body, "249", None))).await,
        };
        let stored = written
            .unwrap_or_else(|error| panic!("{source} to {target} is refused: {error:?}"))
            .meta
            .expect("a version")
            .uid;
        let root = stored.split("::").next().expect("a container");
        container = Some(VoId(root.parse().expect("a uuid")));
        uid = Some(stored);
    }
    container.expect("a relationship")
}

/// The relationships one of whose ends is `party` letter for letter.
async fn by_the_whole_text(pool: &PgPool, party: VoId) -> Vec<Uuid> {
    let end = |key: &str| {
        format!(
            "(CASE WHEN (n.shared ->> '{key}') IS NOT NULL \
                   THEN jsonb_build_object('{key}', party.node_shared_member('{key}', \
                        (n.shared ->> '{key}')::integer, n.tier, n.vo_id, n.sys_version)) \
                   ELSE n.data END) #>> '{{{key},id,value}}' = $1"
        )
    };
    let sql = format!(
        "SELECT DISTINCT n.vo_id FROM party.node n \
         JOIN party.version v ON v.vo_id = n.vo_id AND v.sys_version = n.sys_version \
         WHERE v.kind = 'PARTY_RELATIONSHIP' AND ({} OR {})",
        end("source"),
        end("target")
    );
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(party.to_string())
        .fetch_all(pool)
        .await
        .expect("the relationships read")
}

/// What `found` leaves out of `expected`, and how many it has beside it.
fn against(expected: &BTreeMap<Uuid, String>, found: &[Uuid]) -> (Vec<String>, usize) {
    let missed = expected
        .iter()
        .filter(|(vo, _)| !found.contains(vo))
        .map(|(_, what)| what.clone())
        .collect();
    let beside = found.iter().filter(|vo| !expected.contains_key(vo)).count();
    (missed, beside)
}

/// A commit takes each notation of a party's id, and the erasure of the party takes each
/// relationship that names it so, at either end, in any version and in both tiers. A
/// relationship whose ends only contain the id stays.
#[tokio::test]
async fn an_erased_party_takes_each_relationship_that_names_it() {
    let (_db, pool, svc) = repository().await;
    let (gone, one, two) = (
        a_person(&svc).await,
        a_person(&svc).await.to_string(),
        a_person(&svc).await.to_string(),
    );
    let (lower, upper) = (gone.to_string(), gone.to_string().to_uppercase());
    let notations = [
        lower.clone(),
        upper.clone(),
        format!("{lower}::ward"),
        format!("{upper}::ward"),
    ];

    let (mut named, mut whole, mut cold, mut branches) =
        (BTreeMap::new(), BTreeMap::new(), Vec::new(), Vec::new());
    for notation in &notations {
        for ends in [(notation.as_str(), one.as_str()), (one.as_str(), notation)] {
            for version in [Named::Latest, Named::Earlier, Named::Branch] {
                for archived in [false, true] {
                    let other = (one.as_str(), two.as_str());
                    let vo = match version {
                        Named::Latest => related(&svc, &[ends]).await,
                        Named::Earlier => related(&svc, &[ends, other]).await,
                        Named::Branch => related(&svc, &[other, ends, (&two, &one)]).await,
                    };
                    let what = format!("{ends:?} {version:?} archived: {archived}");
                    if matches!(version, Named::Branch) {
                        branches.push(format!("'{vo}'"));
                    }
                    if archived {
                        cold.push(vo);
                    }
                    if *notation == lower {
                        whole.insert(vo.0, what.clone());
                    }
                    named.insert(vo.0, what);
                }
            }
        }
    }
    let extended = format!("{one}::{lower}");
    let part = format!("{one}::part");
    let mut kept = vec![related(&svc, &[(one.as_str(), two.as_str())]).await.0];
    for ends in [(extended.as_str(), two.as_str()), (&two, &extended)] {
        kept.push(related(&svc, &[ends]).await.0);
    }
    let mut parts = String::new();
    for holding in [format!("example.a{lower}"), format!("{lower}0")] {
        for ends in [(part.as_str(), two.as_str()), (&two, &part)] {
            let vo = related(&svc, &[ends]).await.0;
            parts = format!(
                "{parts} UPDATE node SET data = replace(data::text, '{part}', '{holding}')::jsonb \
                 WHERE vo_id = '{vo}';"
            );
            kept.push(vo);
        }
    }
    let branches = branches.join(", ");
    let sql = format!(
        "{parts} \
         UPDATE version SET trunk_version = 1, branch_number = 1, branch_version = 1 \
          WHERE sys_version = 2 AND vo_id IN ({branches}); \
         UPDATE version SET trunk_version = 2 WHERE sys_version = 3 AND vo_id IN ({branches})"
    );
    in_schema(&pool, "party", &sql).await;

    let mut conn = acquire(&pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    sqlx::query("SET LOCAL search_path = party, ext, public")
        .execute(&mut *tx)
        .await
        .expect("the store of the parties");
    freeze(&mut tx, &cold, None).await.expect("archived");
    tx.commit().await.expect("the commit");
    let archived: i64 = sqlx::query_scalar("SELECT count(DISTINCT vo_id) FROM party.version_cold")
        .fetch_one(&pool)
        .await
        .expect("the archive reads");
    assert_eq!(archived, 24, "half of them lie in the archive");

    let before = by_the_whole_text(&pool, gone).await;
    assert_eq!(against(&whole, &before), (Vec::new(), 0), "the whole text");

    let mut tx = conn.begin().await.expect("a transaction");
    sqlx::query("SET LOCAL search_path = party, ext, public")
        .execute(&mut *tx)
        .await
        .expect("the store of the parties");
    let found = relationships_naming(&mut tx, gone).await.expect("read");
    tx.rollback().await.expect("nothing written");
    drop(conn);
    let found: Vec<Uuid> = found.into_iter().map(|vo| vo.0).collect();
    let (missed, beside) = against(&named, &found);
    assert!(
        missed.is_empty() && beside == 0,
        "{} of {} missed, {beside} beside them: {missed:#?}",
        missed.len(),
        named.len()
    );

    svc.physical_party_delete(gone).await.expect("erased");
    let all: Vec<Uuid> = named.keys().copied().collect();
    for table in ["version", "node", "vo_head"] {
        let count = format!("SELECT count(*) FROM party.{table} WHERE vo_id = ANY ($1)");
        let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(count))
            .bind(&all)
            .fetch_one(&pool)
            .await
            .expect("the rows read");
        assert_eq!(left, 0, "left in {table}");
    }
    let stand: i64 =
        sqlx::query_scalar("SELECT count(*) FROM party.version WHERE vo_id = ANY ($1)")
            .bind(&kept)
            .fetch_one(&pool)
            .await
            .expect("the rows read");
    assert_eq!(stand, 7, "a relationship of others stays");
}

/// The statement the book gives an operator to find such relationships.
fn of_the_book() -> &'static str {
    let book = include_str!("../../../../website/book/src/operations-admin-apis.md");
    let from = book
        .find("WITH named AS (")
        .expect("the statement stands in the book");
    let end = book[from..].find(';').expect("it ends");
    &book[from..from + end]
}

/// When the register says each of `objects` was deleted.
async fn registered(pool: &PgPool, objects: &[Uuid]) -> Vec<jiff_sqlx::Timestamp> {
    sqlx::query_scalar(
        "SELECT deleted_at FROM party.party_deletion WHERE vo_id = ANY ($1) ORDER BY vo_id",
    )
    .bind(objects)
    .fetch_all(pool)
    .await
    .expect("the register reads")
}

/// The book's statement lists the party that was erased here apart from one that never was,
/// and a second erasure takes what still names the first and nothing else.
#[tokio::test]
async fn a_second_erasure_takes_what_still_names_the_party() {
    let (_db, pool, svc) = repository().await;
    let (gone, never) = (a_person(&svc).await, Uuid::now_v7());
    let one = a_person(&svc).await.to_string();
    let two = a_person(&svc).await.to_string();
    let first = svc.physical_party_delete(gone).await.expect("erased");
    assert!(first.held && first.relationships == 0, "{first:?}");

    let mark = format!("{one}::mark");
    let upper = gone.to_string().to_uppercase();
    let mut made = Vec::new();
    for (ends, named) in [
        ((mark.as_str(), two.as_str()), format!("{upper}::ward")),
        ((two.as_str(), mark.as_str()), gone.to_string()),
        ((two.as_str(), mark.as_str()), never.to_string()),
        ((two.as_str(), one.as_str()), String::new()),
    ] {
        let vo = related(&svc, &[ends]).await;
        let sql = format!(
            "UPDATE node SET data = replace(data::text, '{mark}', '{named}')::jsonb \
              WHERE vo_id = '{vo}'; \
             UPDATE version SET body = replace(body, '{mark}', '{named}') WHERE vo_id = '{vo}'"
        );
        in_schema(&pool, "party", &sql).await;
        made.push(vo.0);
    }
    let listed: Vec<(bool, String, String, i64)> = sqlx::query_as(of_the_book())
        .fetch_all(&pool)
        .await
        .expect("the statement of the book runs");
    let demographic = "demographic".to_owned();
    assert_eq!(
        listed,
        [
            (true, gone.to_string(), demographic.clone(), 2),
            (false, never.to_string(), demographic, 1),
        ]
    );

    let at = registered(&pool, &[gone.0]).await;
    assert_eq!(at.len(), 1, "the first erasure is registered");
    let again = svc.physical_party_delete(gone).await;
    let again = again.expect("a party that was erased before is taken");
    assert!(!again.held && again.relationships == 2, "{again:?}");
    let stand: Vec<Uuid> = sqlx::query_scalar(
        "SELECT vo_id FROM party.version WHERE kind = 'PARTY_RELATIONSHIP' ORDER BY vo_id",
    )
    .fetch_all(&pool)
    .await
    .expect("the rows read");
    let mut kept = made.split_off(2);
    kept.sort_unstable();
    assert_eq!(stand, kept, "the relationships of others stay");
    assert_eq!(
        registered(&pool, &made).await.len(),
        2,
        "both are registered"
    );

    let last = svc.physical_party_delete(gone).await.expect("nothing left");
    assert!(!last.held && last.relationships == 0, "{last:?}");
    assert_eq!(
        registered(&pool, &[gone.0]).await,
        at,
        "the first time stays"
    );
}
