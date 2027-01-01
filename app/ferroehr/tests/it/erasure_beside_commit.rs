// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An erasure beside a commit on the same object (#8670, #8691, GDPR Art. 17). A
//! commit under way ends first, and what it wrote goes too; one that comes while the
//! erasure is under way writes nothing. The first of the two is held by a lock once
//! it has written everything, so their order is not a matter of time. No openEHR spec governs a physical deletion: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::service::demographic::types::PartyKind;
use openehr_rm::prelude::PartyRelationship;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool};

use crate::admin_fixture::{party_relationship, person, repository};
use crate::erasure_reach::{KEPT_OF_A_PERSON, attesting, listed, naming};
use crate::fixtures::{commit_audit, create_party, create_relationship, if_match, lifecycle, uv};

/// The row a commit in an EHR writes last of all the rows it is held by.
pub(crate) const COMMIT_OF_AN_EHR: &str = "INSERT ON clinical.contribution";
/// The same of a commit of a party.
const COMMIT_OF_A_PARTY: &str = "INSERT ON party.contribution";
/// The same of the erasure of a party.
const ERASURE_OF_A_PARTY: &str = "DELETE ON party.vo_head";

/// The lock the held one waits for.
const HOLD: i64 = 8670;

/// Whether `sessions` come to wait for a lock before a minute is over.
pub(crate) async fn wait(pool: &PgPool, sessions: i64) -> bool {
    for _ in 0..1_200 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT pid) FROM pg_locks JOIN pg_stat_activity a USING (pid) \
             WHERE a.datname = current_database() AND NOT granted",
        )
        .fetch_one(pool)
        .await
        .expect("the locks");
        if waiting >= sessions {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

/// Runs `second` while `first`, which `held` names by a row it writes, stands at its
/// end with everything written; `first` ends once `second` waits for it.
pub(crate) async fn beside<F, S>(
    pool: &PgPool,
    held: &str,
    first: impl Future<Output = F>,
    second: impl Future<Output = S>,
) -> (F, S) {
    for sql in [
        format!(
            "CREATE FUNCTION public.held_at_its_end() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN PERFORM pg_advisory_xact_lock_shared({HOLD}); RETURN NULL; END $$"
        ),
        format!(
            "CREATE CONSTRAINT TRIGGER held_at_its_end AFTER {held} \
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.held_at_its_end()"
        ),
    ] {
        let made = sqlx::query(AssertSqlSafe(sql)).execute(pool).await;
        made.expect("the first one is held");
    }
    let mut holder = acquire(pool).await.expect("a connection");
    let lock = sqlx::query("SELECT pg_advisory_lock($1)").bind(HOLD);
    lock.execute(&mut *holder).await.expect("the hold");
    let after = async {
        assert!(wait(pool, 1).await, "the first one is held");
        second.await
    };
    let released = async {
        let waited = wait(pool, 2).await;
        let free = sqlx::query("SELECT pg_advisory_unlock($1)").bind(HOLD);
        free.execute(&mut *holder).await.expect("released");
        waited
    };
    let (first, second, waited) = tokio::join!(first, after, released);
    assert!(waited, "the second one waits for the first");
    (first, second)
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

/// What is committed beside the erasure of a PERSON.
#[derive(Clone, Copy, PartialEq)]
enum Written {
    /// A version of the PERSON, in a CONTRIBUTION.
    Person,
    /// A version of the PERSON, by itself.
    PersonAlone,
    /// A version of a relationship the PERSON is the source of.
    Relationship,
    /// An attestation of the PERSON, whose version stands already.
    Attestation,
}

/// Erases a PERSON beside a commit of `what`, the erasure first when `erasure_first`,
/// and looks for what is left of either.
async fn erased_beside_a_commit(what: Written, erasure_first: bool) {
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
    let (object, data) = if what == Written::Relationship {
        (related.0, party_relationship("Written Late", &from, &to))
    } else {
        (erased.0, person("Erased", &called("Written Late")))
    };
    let uid: String = sqlx::query_scalar(
        "SELECT vo_id::text || '::' || creating_system_id || '::' || trunk_version \
         FROM party.version WHERE vo_id = $1",
    )
    .bind(object)
    .fetch_one(&pool)
    .await
    .expect("its first version");
    let commit = async {
        if what == Written::PersonAlone {
            Box::pin(svc.party_update(
                PartyKind::Person,
                erased,
                if_match(&uid),
                uv(&data, "251", Some(&uid)),
            ))
            .await
            .map(|_| ())
        } else {
            let set = if what == Written::Attestation {
                let mut set = attesting(&uid);
                set["audit"]["description"] =
                    json!({ "_type": "DV_TEXT", "value": "Written Late" });
                set
            } else {
                next_version(&uid, &data)
            };
            Box::pin(svc.demographic_contribution_create(set))
                .await
                .map(|_| ())
        }
    };
    let erasure = svc.physical_party_delete(erased);
    let (committed, done) = if erasure_first {
        let (done, committed) = beside(&pool, ERASURE_OF_A_PARTY, erasure, commit).await;
        (committed, done)
    } else {
        beside(&pool, COMMIT_OF_A_PARTY, commit, erasure).await
    };
    done.expect("erased");
    assert_eq!(committed.is_err(), erasure_first, "{committed:?}");

    let left = naming(&pool, "party", &["Written Late".to_owned()]).await;
    assert!(left.is_empty(), "what the commit wrote is left in {left:?}");
    let left = naming(&pool, "party", &[from, related.to_string()]).await;
    let kept = listed(KEPT_OF_A_PERSON);
    let more: Vec<_> = left.difference(&kept).collect();
    assert!(more.is_empty(), "the PERSON is still named by {more:?}");
}

#[tokio::test]
async fn a_version_of_a_person_under_way_goes_with_the_person() {
    Box::pin(erased_beside_a_commit(Written::Person, false)).await;
    Box::pin(erased_beside_a_commit(Written::PersonAlone, false)).await;
}

#[tokio::test]
async fn a_version_of_a_relationship_under_way_goes_with_the_person() {
    Box::pin(erased_beside_a_commit(Written::Relationship, false)).await;
}

#[tokio::test]
async fn an_attestation_beside_the_erasure_goes_with_the_person_or_is_refused() {
    Box::pin(erased_beside_a_commit(Written::Attestation, false)).await;
    Box::pin(erased_beside_a_commit(Written::Attestation, true)).await;
}

#[tokio::test]
async fn a_version_that_comes_during_the_erasure_brings_no_person_back() {
    Box::pin(erased_beside_a_commit(Written::Person, true)).await;
    Box::pin(erased_beside_a_commit(Written::PersonAlone, true)).await;
}

#[tokio::test]
async fn a_version_that_comes_during_the_erasure_brings_no_relationship_back() {
    Box::pin(erased_beside_a_commit(Written::Relationship, true)).await;
}
