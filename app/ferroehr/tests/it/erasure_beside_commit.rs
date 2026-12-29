// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An erasure beside a commit under way on the same object (#8670, GDPR Art. 17):
//! the commit ends first, and what it wrote goes too. The commit is held by a lock
//! once it has written everything, so its order beside the erasure is not a matter
//! of time. No openEHR spec governs a physical deletion: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::ids::VoId;
use openehr_rm::prelude::PartyRelationship;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::admin_fixture::{party_relationship, person, repository};
use crate::erasure_reach::{KEPT_OF_A_PERSON, listed, naming};
use crate::fixtures::{commit_audit, create_party, create_relationship, lifecycle, uv};

/// The lock a held commit waits for.
const HOLD: i64 = 8670;

/// Whether a session comes to wait for a lock of `kind` before a minute is over.
async fn waits(pool: &PgPool, kind: &str) -> bool {
    for _ in 0..1_200 {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pg_locks l JOIN pg_stat_activity a USING (pid) \
             WHERE a.datname = current_database() AND NOT l.granted AND l.locktype = $1)",
        )
        .bind(kind)
        .fetch_one(pool)
        .await
        .expect("the locks");
        if waiting {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

/// Runs `erasure` while `commit`, which writes a CONTRIBUTION in `schema`, stands at
/// its end with every row written; the commit ends once the erasure waits for it.
pub(crate) async fn beside<C, E>(
    pool: &PgPool,
    schema: &str,
    commit: impl Future<Output = C>,
    erasure: impl Future<Output = E>,
) -> (C, E) {
    for sql in [
        format!(
            "CREATE FUNCTION {schema}.held_at_its_end() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN PERFORM pg_advisory_xact_lock_shared({HOLD}); RETURN NULL; END $$"
        ),
        format!(
            "CREATE CONSTRAINT TRIGGER held_at_its_end AFTER INSERT ON {schema}.contribution \
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION {schema}.held_at_its_end()"
        ),
    ] {
        let made = sqlx::query(AssertSqlSafe(sql)).execute(pool).await;
        made.expect("the commits are held");
    }
    let mut holder = acquire(pool).await.expect("a connection");
    let hold = sqlx::query("SELECT pg_advisory_lock($1)").bind(HOLD);
    hold.execute(&mut *holder).await.expect("the hold");
    let erased = async {
        assert!(waits(pool, "advisory").await, "the commit is held");
        erasure.await
    };
    let released = async {
        let waited = waits(pool, "transactionid").await;
        let free = sqlx::query("SELECT pg_advisory_unlock($1)").bind(HOLD);
        free.execute(&mut *holder).await.expect("released");
        waited
    };
    let (committed, erased, waited) = tokio::join!(commit, erased, released);
    assert!(waited, "the erasure waits for the commit");
    (committed, erased)
}

/// A CONTRIBUTION of the version after the first one `uid`, of the content `data`.
fn next_version(uid: &str, data: &Value) -> Value {
    json!({
        "versions": [{
            "preceding_version_uid": { "value": uid },
            "lifecycle_state": lifecycle("532"),
            "commit_audit": commit_audit("251", "modification", "author"),
            "data": data
        }],
        "audit": commit_audit("251", "modification", "author")
    })
}

/// Erases a PERSON beside a commit of a new version of it, or of a relationship it is
/// the source of when `of_relationship`, and looks for what is left of either.
async fn erased_beside_a_commit(of_relationship: bool) {
    let (_db, pool, svc) = repository().await;
    let called = |name: &str| {
        json!([{ "_type": "ELEMENT", "archetype_node_id": "at0003",
                 "name": { "_type": "DV_TEXT", "value": "name" },
                 "value": { "_type": "DV_TEXT", "value": name } }])
    };
    let made = async |name: &str| {
        let body = uv(&person(name, &called(name)), "249", None);
        create_party(&svc, body).await.expect("a PERSON")
    };
    let (erased, beside_it) = (made("Erased").await, made("Beside").await);
    let (from, to) = (erased.to_string(), beside_it.to_string());
    let knows = party_relationship("knows", &from, &to);
    let related = create_relationship(&svc, uv::<PartyRelationship, _>(&knows, "249", None))
        .await
        .expect("a relationship");
    let (object, data) = if of_relationship {
        (related.0, party_relationship("Written Late", &from, &to))
    } else {
        (
            Uuid::parse_str(&from).expect("its id"),
            person("Erased", &called("Written Late")),
        )
    };
    let uid: String = sqlx::query_scalar(
        "SELECT vo_id::text || '::' || creating_system_id || '::' || trunk_version \
         FROM party.version WHERE vo_id = $1",
    )
    .bind(object)
    .fetch_one(&pool)
    .await
    .expect("its first version");
    let commit = Box::pin(svc.demographic_contribution_create(next_version(&uid, &data)));
    let party = VoId(Uuid::parse_str(&from).expect("its id"));
    let (committed, done) = beside(&pool, "party", commit, svc.physical_party_delete(party)).await;
    committed.expect("committed before the erasure");
    done.expect("erased");

    let left = naming(&pool, "party", &["Written Late".to_owned()]).await;
    assert!(left.is_empty(), "what the commit wrote is left in {left:?}");
    let left = naming(&pool, "party", &[from, related.to_string()]).await;
    let kept = listed(KEPT_OF_A_PERSON);
    let more: Vec<_> = left.difference(&kept).collect();
    assert!(more.is_empty(), "the PERSON is still named by {more:?}");
}

#[tokio::test]
async fn a_version_of_a_person_under_way_goes_with_the_person() {
    Box::pin(erased_beside_a_commit(false)).await;
}

#[tokio::test]
async fn a_version_of_a_relationship_under_way_goes_with_the_person() {
    Box::pin(erased_beside_a_commit(true)).await;
}
