// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each replica's copy of the binding lookups and the bound `PERSON`s' names
//! (#5771), over a real PostgreSQL 19 with two services on one store: a held
//! lookup reads nothing, and a deprovisioning, a binding change and a rename
//! hold on the next request of every replica by the binding stamps, with no
//! notification (#6972, #7003); a request whose commit changed the side table
//! marks it for its own replica. No openEHR spec governs resolving a login to
//! a party: our own design.

use std::time::Duration;

use ferrohealth_smart::party::PartyRef;
use ferrohealth_smart::party::source::Lookup;
use sqlx::Connection as _;

use crate::party_binding_source::{
    GROUPS, GUID, LOGIN, NAMESPACE, OTHER_TEMPLATE, PERSON_TEMPLATE, TODAY, create, delete,
    identities, key, mapping, person, professional, update,
};
use ferroehr::db::acquire::acquire;
use ferroehr::db::domain::DomainPools;
use ferroehr::ids::VoId;
use ferroehr::party_binding::live::tracking;
use ferroehr::party_binding::{IdentifierSelector, NameSelector, PersonSelectors};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;

/// The mapping of the source tests, naming each `PERSON` by its identity.
fn named() -> ferroehr::party_binding::BindingMapping {
    let key = IdentifierSelector::new(
        "/details[at0001]/items[openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v1]/items[at0001]",
        GUID,
    )
    .expect("the key selector compiles");
    let name = NameSelector::new("/identities[at0002]/details[at0003]/items[at0004]")
        .expect("the name selector compiles");
    mapping().with_person_selectors(PERSON_TEMPLATE, PersonSelectors::new(key).with_name(name))
}

/// Two replicas over one fresh store, which no change notifies (#7003).
async fn replicas() -> (testkit::TestDb, FerroEhrService, FerroEhrService) {
    let (db, first) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let first = first.with_binding_mapping(named());
    let second =
        FerroEhrService::new(&DomainPools::from_shared(&db.pool())).with_binding_mapping(named());
    (db, first, second)
}

/// What `replica` holds for the login key `id`.
async fn lookup(replica: &FerroEhrService, id: &str) -> Lookup {
    replica
        .party_source(NAMESPACE)
        .read(LOGIN, GUID, id, None, TODAY)
        .await
        .expect("the source answers")
}

/// The parties a lookup names.
fn parties(lookup: &Lookup) -> Vec<PartyRef> {
    match lookup {
        Lookup::Parties(records) => records.iter().map(|r| r.party().clone()).collect(),
        other => panic!("expected parties, got {other:?}"),
    }
}

fn person_ref(vo: VoId) -> PartyRef {
    PartyRef::new(NAMESPACE, "PERSON", vo.to_string())
}

/// The side table changed under the triggers' backs, as only its owner can:
/// no replica hears of it.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn unheard(db: &testkit::TestDb, statement: &str) {
    let pool = db.pool();
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query("ALTER TABLE party.binding_identifier DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .expect("disable the triggers");
    sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
        .execute(&mut *tx)
        .await
        .expect("the change applies");
    sqlx::query("ALTER TABLE party.binding_identifier ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .expect("enable the triggers");
    tx.commit().await.expect("commit");
}

/// A held lookup is answered without a read, and a deprovisioning on one
/// replica holds on the other's next lookup by the stamps alone (#6972,
/// #7003).
#[tokio::test]
async fn a_deprovisioning_holds_on_every_replica() {
    let (db, first, second) = replicas().await;
    let value = "1b2c3d4e-5f60-4a71-8b92-a3b4c5d6e7f8";
    let (vo, uid) = professional(&first, value).await;
    assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);

    unheard(
        &db,
        "UPDATE party.binding_identifier SET value = 'elsewhere' WHERE selector = 'key'",
    )
    .await;
    assert_eq!(
        parties(&lookup(&second, value).await),
        [person_ref(vo)],
        "a held lookup reads no party-store statement"
    );
    unheard(
        &db,
        &format!("UPDATE party.binding_identifier SET value = '{value}' WHERE selector = 'key'"),
    )
    .await;

    let ((), changed) = tracking(delete(&first, PartyKind::Person, &uid)).await;
    assert!(
        changed,
        "the deprovisioning commit marks the side table changed"
    );
    first.bindings().forget_names();
    assert_eq!(
        lookup(&first, value).await,
        Lookup::Deprovisioned,
        "the replica that committed reads the revision its commit moved"
    );
    assert_eq!(
        lookup(&second, value).await,
        Lookup::Deprovisioned,
        "the stamps decide the next lookup"
    );
}

/// The login of an erased PERSON resolves to nobody on every replica at its next
/// lookup, and no stamp holds the key (#8686).
#[tokio::test]
async fn an_erased_person_logs_in_nowhere() {
    let (db, first, second) = replicas().await;
    let value = "3c4d5e6f-7a8b-4c9d-8e0f-1a2b3c4d5e6f";
    let (vo, _) = professional(&first, value).await;
    for replica in [&first, &second] {
        assert_eq!(parties(&lookup(replica, value).await), [person_ref(vo)]);
    }
    first.physical_party_delete(vo).await.expect("erased");
    for replica in [&second, &first] {
        assert_eq!(
            parties(&lookup(replica, value).await),
            Vec::<PartyRef>::new()
        );
    }
    let named: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM party.binding_stamp WHERE change::text LIKE '%' || $1 || '%')",
    )
    .bind(value)
    .fetch_one(&db.pool())
    .await
    .expect("the stamps read");
    assert!(!named, "a stamp holds the key");
}

/// A write drops on every replica only the lookups its change set reaches:
/// a held lookup of another key reads no party-store statement after it, and
/// the key it changed is read once and then held (#6403).
#[tokio::test]
async fn a_write_drops_only_the_lookups_it_changed() {
    let (db, first, second) = replicas().await;
    let kept = "4a5b6c7d-8e9f-4a0b-8c1d-2e3f4a5b6c7d";
    let moved = "5b6c7d8e-9f0a-4b1c-9d2e-3f4a5b6c7d8e";
    let (held, _) = professional(&first, kept).await;
    let (vo, uid) = professional(&first, moved).await;
    for replica in [&first, &second] {
        assert_eq!(parties(&lookup(replica, kept).await), [person_ref(held)]);
        assert_eq!(parties(&lookup(replica, moved).await), [person_ref(vo)]);
    }
    delete(&first, PartyKind::Person, &uid).await;
    unheard(
        &db,
        &format!("UPDATE party.binding_identifier SET value = 'elsewhere' WHERE value = '{kept}'"),
    )
    .await;
    for replica in [&first, &second] {
        assert_eq!(
            parties(&lookup(replica, kept).await),
            [person_ref(held)],
            "a lookup the write did not reach reads no party-store statement"
        );
        assert_eq!(
            lookup(replica, moved).await,
            Lookup::Deprovisioned,
            "the key the write changed is read again"
        );
    }
    unheard(
        &db,
        &format!("UPDATE party.binding_identifier SET value = 'elsewhere' WHERE value = '{moved}'"),
    )
    .await;
    for replica in [&first, &second] {
        assert_eq!(
            lookup(replica, moved).await,
            Lookup::Deprovisioned,
            "and held once read"
        );
    }
}

/// An identifier row the lookup does not read stamps no group issuer, so a
/// `userName`, `externalId` or group `displayName` written under the issuer
/// a lookup reads its memberships under drops no lookup, and a group
/// `externalId` under it does (#6974).
#[tokio::test]
async fn only_a_group_external_id_under_its_issuer_drops_a_lookup() {
    let (db, first, second) = replicas().await;
    let value = "6a7b8c9d-0e1f-4a2b-8c3d-4e5f6a7b8c9d";
    let (vo, _) = professional(&first, value).await;
    let grouped = |replica: &FerroEhrService| {
        let source = replica.party_source(NAMESPACE);
        async move {
            source
                .read(LOGIN, GUID, value, Some(GROUPS), TODAY)
                .await
                .expect("the source answers")
        }
    };
    assert_eq!(parties(&grouped(&second).await), [person_ref(vo)]);
    unheard(
        &db,
        &format!("UPDATE party.binding_identifier SET value = 'elsewhere' WHERE value = '{value}'"),
    )
    .await;
    let write = |selector: &'static str, n: u32| {
        let pool = db.pool();
        async move {
            sqlx::query(
                "INSERT INTO party.binding_identifier \
                 (party_id, selector, issuer, identifier_type, value, lifecycle_state, folded) \
                 VALUES (gen_random_uuid(), $1, $2, 'scim', $3, '532', $3)",
            )
            .bind(selector)
            .bind(GROUPS)
            .bind(format!("probe-{n}"))
            .execute(&pool)
            .await
            .expect("the row is written");
        }
    };
    for (n, selector) in (1..).zip(["user_name", "external_id", "group_display_name"]) {
        write(selector, n).await;
        assert_eq!(
            parties(&grouped(&second).await),
            [person_ref(vo)],
            "a {selector} row under the group issuer drops no lookup"
        );
    }
    write("group_external_id", 4).await;
    assert_eq!(
        parties(&grouped(&second).await),
        [],
        "a group externalId under the group issuer drops the lookup, which reads the store"
    );
}

/// A new binding holds on the next lookup of a replica that held the key
/// unbound (#6972).
#[tokio::test]
async fn a_new_binding_holds_on_every_replica() {
    let (_db, first, second) = replicas().await;
    let value = "2c3d4e5f-6071-4b82-9ca3-b4c5d6e7f809";
    assert_eq!(parties(&lookup(&second, value).await), []);
    let (vo, _) = professional(&first, value).await;
    assert_eq!(
        parties(&lookup(&second, value).await),
        [person_ref(vo)],
        "the stamps decide the next lookup"
    );
}

/// A rename committed on one replica holds on the next request of every
/// replica, which reads the bound `PERSON`'s name after its lookup: the
/// version stamps the `PERSON` (#7003), so that lookup's read drops the name
/// held. With no lookup between, the held name stands.
#[tokio::test]
async fn a_rename_holds_on_the_next_request_of_every_replica() {
    let (_db, first, second) = replicas().await;
    let value = "3d4e5f60-7182-4c93-8db4-c5d6e7f8091a";
    let (vo, uid) = professional(&first, value).await;
    let name = |replica: &FerroEhrService| {
        let source = replica.party_source(NAMESPACE);
        async move { source.name(vo.0).await.expect("the name") }
    };
    assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);
    assert_eq!(name(&second).await.as_deref(), Some("professional"));

    let mut renamed = person(PERSON_TEMPLATE, &[key(value)]);
    renamed["identities"] = identities("renamed");
    update(&first, PartyKind::Person, vo, &uid, &renamed, "532").await;
    assert_eq!(
        name(&second).await.as_deref(),
        Some("professional"),
        "the name held stands until a request's lookup reads the stamps"
    );
    assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);
    assert_eq!(
        name(&second).await.as_deref(),
        Some("renamed"),
        "the lookup's read found the PERSON's stamp and dropped the name"
    );
}

/// Every change of the side table made through its triggers decides the
/// next lookup of the replica that holds it, which listens to nothing; a
/// change made under the triggers' backs stamps nothing, so the held lookup
/// stands (#6875, #7003).
#[tokio::test]
async fn a_held_lookup_stands_until_a_stamp_reaches_it() {
    let (db, svc) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let svc = svc.with_binding_mapping(named());
    let value = "4e5f6071-8293-4da4-9ec5-d6e7f8091a2b";
    let (vo, uid) = professional(&svc, value).await;
    assert_eq!(parties(&lookup(&svc, value).await), [person_ref(vo)]);
    unheard(
        &db,
        "UPDATE party.binding_identifier SET value = 'elsewhere' WHERE selector = 'key'",
    )
    .await;
    assert_eq!(
        parties(&lookup(&svc, value).await),
        [person_ref(vo)],
        "the held lookup reads no statement"
    );
    unheard(
        &db,
        &format!("UPDATE party.binding_identifier SET value = '{value}' WHERE selector = 'key'"),
    )
    .await;
    delete(&svc, PartyKind::Person, &uid).await;
    assert_eq!(lookup(&svc, value).await, Lookup::Deprovisioned);
}

/// A deprovisioning and a new binding committed on another replica decide
/// the next lookup of a replica that hears of neither: a held lookup is
/// taken only when no stamp that reaches it is unseen at the read the
/// request makes of the store (#6048, #6875).
#[tokio::test]
async fn a_change_on_another_replica_decides_the_next_lookup() {
    let (_db, first, second) = replicas().await;
    let value = "4e5f6071-8293-4da4-9ec5-d6e7f8091a2b";
    let other = "5f607182-93a4-4eb5-8fd6-e7f8091a2b3c";
    let (vo, uid) = professional(&first, value).await;
    assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);
    assert_eq!(parties(&lookup(&second, other).await), []);

    delete(&first, PartyKind::Person, &uid).await;
    let (bound, _) = professional(&first, other).await;
    assert_eq!(lookup(&second, value).await, Lookup::Deprovisioned);
    assert_eq!(parties(&lookup(&second, other).await), [person_ref(bound)]);
}

/// Each transaction that changes at least one key row, membership,
/// representation or key space state stamps each change of its change set
/// with its transaction id, however many statements change rows, and the
/// stamps the snapshot before it did not see name its change set (#6048,
/// #6403, #6875); no binding change notifies `ferroehr_party_binding`
/// (#6972); a statement that changes no row, a key space's fill, an unchanged
/// state and a rolled-back change stamp nothing (#6284).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn only_a_change_of_the_side_table_stamps_once_per_transaction() {
    let (db, _svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let mut heard = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .expect("a listener connects");
    heard
        .listen("ferroehr_party_binding")
        .await
        .expect("the listener listens");
    let snapshot = || async {
        sqlx::query_scalar::<_, String>("SELECT pg_current_snapshot()::text")
            .fetch_one(&pool)
            .await
            .expect("the snapshot reads")
    };
    let unseen = |before: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (i64, i64, Option<String>)>(
                "SELECT count(*), count(DISTINCT s.stamped_xid), party.binding_changes($1::pg_snapshot)::text \
                 FROM party.binding_stamp s \
                 WHERE NOT pg_visible_in_snapshot(s.stamped_xid, $1::pg_snapshot)",
            )
            .bind(before)
            .fetch_one(&pool)
            .await
            .expect("the stamps read")
        }
    };
    let changed = [
        [
            "INSERT INTO party.binding_identifier \
             (party_id, selector, issuer, identifier_type, value, lifecycle_state, folded) \
             VALUES (gen_random_uuid(), 'key', 'urn:probe', 'guid', 'probe-1', '532', 'probe-1')",
            "UPDATE party.binding_identifier SET retired_at = now() WHERE issuer = 'urn:probe'",
        ],
        [
            "INSERT INTO party.binding_membership (group_id, member_id) \
             VALUES (gen_random_uuid(), gen_random_uuid())",
            "UPDATE party.binding_membership SET retired_at = now()",
        ],
        [
            "INSERT INTO party.binding_representation (representative_id, subject_id, \
             validity, relationship_id, basis_terminology, basis_code, provider_issuer, \
             provider_id) VALUES (gen_random_uuid(), gen_random_uuid(), '{}', \
             gen_random_uuid(), 'local', 'probe', 'urn:probe', 'probe')",
            "DELETE FROM party.binding_representation WHERE basis_code = 'probe'",
        ],
        [
            "INSERT INTO party.binding_key_space (issuer, state) VALUES ('urn:probe', 'pending')",
            "UPDATE party.binding_key_space SET state = 'active' WHERE issuer = 'urn:probe'",
        ],
    ];
    let number: i32 =
        sqlx::query_scalar("SELECT party.binding_key_number('urn:probe', 'guid', 'probe-1')")
            .fetch_one(&pool)
            .await
            .expect("the number of the key");
    let named = [
        (format!(r#"{{"k": {number}}}"#), 2),
        (r#"{"p": "#.to_owned(), 2),
        (r#"{"p": "#.to_owned(), 2),
        (r#"["*"]"#.to_owned(), 1),
    ];
    for (statements, (named, stamps)) in changed.into_iter().zip(named) {
        let before = snapshot().await;
        let mut tx = pool.begin().await.expect("begin");
        for statement in statements {
            let rows = sqlx::query(statement)
                .execute(&mut *tx)
                .await
                .expect("the change applies")
                .rows_affected();
            assert!(rows > 0, "{statement} changes a row");
        }
        tx.commit().await.expect("commit");
        let (count, transactions, stamped) = unseen(before).await;
        assert_eq!(
            (count, transactions),
            (stamps, 1),
            "{statements:?} stamps each change once, all with its transaction id"
        );
        let stamped = stamped.expect("the stamps name the change set");
        assert!(stamped.contains(&named), "{statements:?}: {stamped}");
        assert_eq!(
            heard_now(&mut heard).await,
            Vec::<String>::new(),
            "{statements:?} notifies nothing"
        );
    }
    let before = snapshot().await;
    for unchanged in [
        "UPDATE party.binding_identifier SET value = value WHERE false",
        "DELETE FROM party.binding_identifier WHERE false",
        "INSERT INTO party.binding_identifier SELECT * FROM party.binding_identifier WHERE false",
        "UPDATE party.binding_membership SET member_id = member_id WHERE false",
        "UPDATE party.binding_representation SET subject_id = subject_id WHERE false",
        "DELETE FROM party.binding_representation WHERE false",
        "UPDATE party.binding_key_space SET state = state WHERE false",
        "UPDATE party.binding_key_space SET state = state",
        "UPDATE party.binding_key_space SET fill_after = fill_after",
    ] {
        sqlx::query(unchanged)
            .execute(&pool)
            .await
            .expect("the statement applies");
    }
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query(changed[1][0])
        .execute(&mut *tx)
        .await
        .expect("the change applies");
    tx.rollback().await.expect("rollback");
    assert_eq!(
        unseen(before).await,
        (0, 0, None),
        "a statement that changes no row, an unchanged state, a fill and a rolled-back change \
         stamp nothing"
    );
    assert_eq!(
        heard_now(&mut heard).await,
        Vec::<String>::new(),
        "and nothing notifies"
    );
}

/// The payloads `heard` receives until none arrives for half a second.
async fn heard_now(heard: &mut sqlx::postgres::PgListener) -> Vec<String> {
    let mut payloads = Vec::new();
    while let Ok(notification) =
        tokio::time::timeout(Duration::from_millis(500), heard.recv()).await
    {
        payloads.push(
            notification
                .expect("the listener receives")
                .payload()
                .to_owned(),
        );
    }
    payloads
}

/// A version of a bound `PERSON` stamps its party, so every replica's next
/// lookup drops its name, and notifies nothing; a version of a `PERSON` that
/// holds no binding key stamps nothing, since no replica holds its name
/// (#7003).
#[tokio::test]
async fn a_bound_person_version_stamps_its_party_and_notifies_nothing() {
    let (db, svc) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let svc = svc.with_binding_mapping(named());
    let pool = db.pool();
    let value = "6071a2b3-c4d5-4e6f-8a7b-9c0d1e2f3a4b";
    let (bound, uid) = professional(&svc, value).await;
    let (unbound, other_uid) = create(&svc, PartyKind::Person, &person(OTHER_TEMPLATE, &[])).await;
    let mut heard = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .expect("a listener connects");
    heard
        .listen("ferroehr_party_binding")
        .await
        .expect("the listener listens");
    let stamped_since = |before: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT party.binding_changes($1::pg_snapshot)::text",
            )
            .bind(before)
            .fetch_one(&pool)
            .await
            .expect("the stamps read")
        }
    };
    let snapshot = || async {
        sqlx::query_scalar::<_, String>("SELECT pg_current_snapshot()::text")
            .fetch_one(&pool)
            .await
            .expect("the snapshot reads")
    };

    let before = snapshot().await;
    let mut renamed = person(PERSON_TEMPLATE, &[key(value)]);
    renamed["identities"] = identities("renamed");
    update(&svc, PartyKind::Person, bound, &uid, &renamed, "532").await;
    let changes = stamped_since(before).await.expect("the rename stamps");
    assert!(
        changes.contains(&format!(r#"{{"p": "{bound}"}}"#)),
        "the rename stamps the bound PERSON: {changes}"
    );

    let before = snapshot().await;
    let mut other = person(OTHER_TEMPLATE, &[]);
    other["identities"] = identities("someone else");
    update(&svc, PartyKind::Person, unbound, &other_uid, &other, "532").await;
    assert_eq!(
        stamped_since(before).await,
        None,
        "a PERSON with no binding key stamps nothing"
    );
    assert_eq!(
        heard_now(&mut heard).await,
        Vec::<String>::new(),
        "and nothing notifies"
    );
}

/// Takes what `party/0040` makes out of the store, for [`erased_person`] to make again.
/// `binding_changed` stays, which the file replaces.
async fn before_erased_person(pool: &sqlx::PgPool) {
    let mut conn = acquire(pool).await.expect("a connection");
    sqlx::raw_sql(
        "DROP TRIGGER head_follows_a_version ON party.vo_head; \
         DROP FUNCTION party.head_follows_a_version(), party.pmir_forget(uuid[]), \
           party.binding_key_number(text, text, text); \
         ALTER TABLE party.pmir_identity DROP COLUMN erased_at",
    )
    .execute(&mut *conn)
    .await
    .expect("the store goes back");
}

/// Runs the migration `party/0040` over a store without it, as its one transaction.
async fn erased_person(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    let mut conn = acquire(pool).await.expect("a connection");
    let mut tx = conn.begin().await?;
    let sql = format!(
        "SET LOCAL search_path = party, ext, public; {}",
        include_str!("../../migrations/party/0040_erased_person.sql")
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// The stamps that name a login key by its text, and those that name no row.
async fn old_and_nameless(pool: &sqlx::PgPool) -> (i64, i64) {
    let mut conn = acquire(pool).await.expect("a connection");
    sqlx::query_as(
        "SELECT count(*) FILTER (WHERE jsonb_typeof(change -> 'k') = 'array'), \
                count(*) FILTER (WHERE change = '\"*\"') FROM party.binding_stamp",
    )
    .fetch_one(&mut *conn)
    .await
    .expect("the stamps read")
}

/// The stamp of the login `value` as the last candidate wrote it.
fn old_stamp(value: &str) -> String {
    format!(
        "INSERT INTO party.binding_stamp (change, stamped_xid) \
         VALUES (jsonb_build_object('k', jsonb_build_array('{LOGIN}', '{GUID}', '{value}')), \
                 pg_current_xact_id())"
    )
}

/// A store that holds the stamp of a login key loses it to `party/0040`, and a replica
/// that holds a lookup reads it again. A store without one gets no stamp, and the held
/// lookup stands (#8686).
#[tokio::test]
async fn the_migration_takes_the_old_stamps_and_drops_the_lookups_only_then() {
    for held in [true, false] {
        let (db, first, second) = replicas().await;
        let pool = db.pool();
        let value = "718293a4-b5c6-4d7e-8f9a-0b1c2d3e4f5a";
        let (vo, _) = professional(&first, value).await;
        before_erased_person(&pool).await;
        // The commit above stamped the key by its number.
        unheard(
            &db,
            "DELETE FROM party.binding_stamp WHERE change ? 'k' OR change = '\"*\"'",
        )
        .await;
        if held {
            unheard(&db, &old_stamp(value)).await;
        }
        assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);
        assert_eq!(old_and_nameless(&pool).await, (i64::from(held), 0));
        unheard(
            &db,
            "UPDATE party.binding_identifier SET value = 'elsewhere' WHERE selector = 'key'",
        )
        .await;

        erased_person(&pool).await.expect("the migration runs");

        assert_eq!(old_and_nameless(&pool).await, (0, i64::from(held)));
        let stands = if held { vec![] } else { vec![person_ref(vo)] };
        assert_eq!(parties(&lookup(&second, value).await), stands, "{held}");
    }
}

/// A commit of a replica of the last candidate that runs beside `party/0040` ends first,
/// so the stamp it writes is not left behind. The file steps back meanwhile (#8686).
#[tokio::test]
async fn a_stamp_written_beside_the_migration_does_not_stay() {
    let (db, first, _second) = replicas().await;
    let pool = db.pool();
    let value = "8293a4b5-c6d7-4e8f-9a0b-1c2d3e4f5a6b";
    professional(&first, value).await;
    before_erased_person(&pool).await;

    let mut conn = acquire(&pool).await.expect("a connection");
    let mut running = conn.begin().await.expect("a transaction");
    sqlx::query("UPDATE party.binding_identifier SET retired_at = NULL WHERE selector = 'key'")
        .execute(&mut *running)
        .await
        .expect("the identifier is written");
    sqlx::query(sqlx::AssertSqlSafe(old_stamp(value)))
        .execute(&mut *running)
        .await
        .expect("the stamp is written");

    let refused = erased_person(&pool).await.expect_err("the file steps back");
    assert_eq!(
        refused
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .as_deref(),
        Some("55P03"),
        "{refused}"
    );
    running.commit().await.expect("the commit");
    assert_eq!(old_and_nameless(&pool).await.0, 1);

    erased_person(&pool)
        .await
        .expect("the migration runs after it");
    assert_eq!(old_and_nameless(&pool).await, (0, 1));
}
