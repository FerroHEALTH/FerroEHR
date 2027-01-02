// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the records of other parties say of an erased party (#8963): a
//! relationship another party holds within itself goes from each of its
//! versions in both tiers (GDPR Art. 17), and the rest of that party stays.
//! No openEHR specification governs a physical deletion: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::storage::version_repo::tier::freeze;
use serde_json::{Value, json};
use sqlx::{Connection as _, PgPool};
use uuid::Uuid;

use crate::admin_fixture::{party_relationship, person, repository};
use crate::fixtures::{create_party, if_match, uv, written_vo};
use crate::stated_commit_texts::in_schema;

/// A stored version: its ordinal, its body, and what the erasure must leave of its row.
type Stored = (i32, Value, String);

/// A `PERSON`.
async fn a_person(svc: &FerroEhrService) -> VoId {
    create_party(svc, uv(&person("Jane Doe", &json!([])), "249", None))
        .await
        .expect("a PERSON")
}

/// A `PERSON` whose second and later versions hold in turn the relationships `held`, each
/// a name and the id of its target.
async fn holding(svc: &FerroEhrService, held: &[&[(&str, String)]]) -> VoId {
    let made = svc
        .party_create(
            PartyKind::Person,
            uv(&person("Jane Doe", &json!([])), "249", None),
        )
        .await
        .expect("a PERSON");
    let holder = written_vo(&made);
    let mut latest = made.meta.expect("a version").uid;
    for relationships in held {
        let mut body = person("Jane Doe", &json!([]));
        let source = holder.to_string();
        let inside: Vec<Value> = relationships
            .iter()
            .map(|(name, target)| party_relationship(name, &source, target))
            .collect();
        body["relationships"] = json!(inside);
        let version = uv(&body, "251", Some(&latest));
        let written =
            Box::pin(svc.party_update(PartyKind::Person, holder, if_match(&latest), version))
                .await
                .unwrap_or_else(|error| panic!("{relationships:?} is refused: {error:?}"));
        latest = written.meta.expect("a version").uid;
    }
    holder
}

/// The versions of `vo` with what stays of each: its uid, tier, audit and CONTRIBUTION.
async fn stored(pool: &PgPool, vo: VoId) -> Vec<Stored> {
    let rows: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT sys_version, body, concat_ws(' ', tier, creating_system_id, \
                preceding_version_uid, contribution_id, commit_audit_id, committed_at) \
           FROM party.version WHERE vo_id = $1 ORDER BY sys_version",
    )
    .bind(vo.0)
    .fetch_all(pool)
    .await
    .expect("the versions read");
    rows.into_iter()
        .map(|(ordinal, body, row)| {
            let body = serde_json::from_str(&body).expect("a JSON body");
            (ordinal, body, row)
        })
        .collect()
}

/// Which versions of `vo` carry a signature.
async fn signed(pool: &PgPool, vo: VoId) -> Vec<bool> {
    sqlx::query_scalar(
        "SELECT signature IS NOT NULL FROM party.version WHERE vo_id = $1 ORDER BY sys_version",
    )
    .bind(vo.0)
    .fetch_all(pool)
    .await
    .expect("the signatures read")
}

/// How many rows of the versions and of their nodes hold `text`.
async fn holding_text(pool: &PgPool, text: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM party.version v \
                  WHERE strpos(lower(v.body), lower($1)) > 0), \
                (SELECT count(*) FROM party.node n \
                  WHERE strpos(lower(n.data::text), lower($1)) > 0)",
    )
    .bind(text)
    .fetch_one(pool)
    .await
    .expect("the store reads")
}

/// `before` without the relationships that target `gone`, an emptied list left out.
fn without(before: &[Stored], gone: VoId) -> Vec<Stored> {
    let names = |relationship: &Value| {
        let id = relationship["target"]["id"]["value"].as_str();
        let root = id.and_then(|id| id.split("::").next()).expect("an id");
        root.eq_ignore_ascii_case(&gone.to_string())
    };
    before
        .iter()
        .cloned()
        .map(|(ordinal, mut body, row)| {
            if let Some(held) = body
                .get_mut("relationships")
                .and_then(Value::as_array_mut) {
                held.retain(|relationship| !names(relationship));
                if held.is_empty() {
                    body.as_object_mut()
                        .expect("a party")
                        .remove("relationships");
                }
            }
            (ordinal, body, row)
        })
        .collect()
}

/// The erasure of a party takes each relationship another party holds within itself that
/// targets it, in every version and both tiers, and nothing else of that party.
#[tokio::test]
async fn an_erased_party_leaves_no_relationship_inside_another() {
    let (_db, pool, svc) = repository().await;
    let (gone, third) = (a_person(&svc).await, a_person(&svc).await);
    let upper = gone.to_string().to_uppercase();
    let mother = || ("mother Ann Gone", gone.to_string());
    let friend = || ("friend", third.to_string());
    let beside = || ("neighbour", format!("{third}::{gone}"));

    let live = holding(
        &svc,
        &[
            &[mother(), friend()],
            &[friend(), ("mother Ann Gone", format!("{upper}::ward"))],
            &[friend()],
        ],
    )
    .await;
    let archived = holding(&svc, &[&[mother()]]).await;
    let other = holding(&svc, &[&[friend(), beside()]]).await;
    in_schema(&pool, "party", "UPDATE version SET signature = 'sealed'").await;
    {
        let mut conn = acquire(&pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("a transaction");
        sqlx::query("SET LOCAL search_path = party, ext, public")
            .execute(&mut *tx)
            .await
            .expect("the schema");
        freeze(&mut tx, &[archived], None).await.expect("archived");
        tx.commit().await.expect("the commit");
    }
    let mut expected = Vec::new();
    for vo in [live, archived, other] {
        let before = stored(&pool, vo).await;
        let after = without(&before, gone);
        assert_eq!(before == after, vo == other, "what the fixture holds");
        expected.push((vo, after));
    }

    let erased = svc.physical_party_delete(gone).await.expect("erased");
    assert!(erased.held, "{erased:?}");

    for (vo, after) in expected {
        assert_eq!(stored(&pool, vo).await, after, "{vo}");
    }
    assert_eq!(
        holding_text(&pool, "Ann Gone").await,
        (0, 0),
        "no version and no node keeps the text"
    );
    assert_eq!(
        signed(&pool, live).await,
        [true, false, false, true],
        "the signature goes where the content was changed"
    );
    assert_eq!(signed(&pool, archived).await, [true, false]);
    assert_eq!(signed(&pool, other).await, [true, true]);
}

/// The feed tells each party changed in place by a tombstone of its own, and the erased
/// party's own names none of them (GDPR Art. 19).
#[tokio::test]
async fn the_feed_names_each_party_an_erasure_changed() {
    let (_db, pool, svc) = repository().await;
    let (gone, third) = (a_person(&svc).await, a_person(&svc).await);
    let changed = holding(&svc, &[&[("mother", gone.to_string())]]).await;
    holding(&svc, &[&[("friend", third.to_string())]]).await;
    svc.physical_party_delete(gone).await.expect("erased");

    let told: Vec<Value> =
        sqlx::query_scalar("SELECT envelope FROM party.event_outbox WHERE contribution_id IS NULL")
            .fetch_all(&pool)
            .await
            .expect("the outbox reads");
    let mut told: Vec<(Uuid, Value)> = told
        .into_iter()
        .map(|envelope| {
            let vo = envelope["vo_id"].as_str().expect("a vo_id");
            (vo.parse().expect("a uuid"), envelope)
        })
        .collect();
    told.sort_by_key(|(vo, _)| *vo);
    let mut expected = [gone.0, changed.0].map(|vo| {
        let entry = json!({ "vo_id": vo, "kind": "PERSON", "change_type": "erase" });
        let envelope =
            json!({ "event": "erase", "ehr_id": null, "vo_id": vo, "versions": [entry] });
        (vo, envelope)
    });
    expected.sort_by_key(|(vo, _)| *vo);
    assert_eq!(told, expected);
}
