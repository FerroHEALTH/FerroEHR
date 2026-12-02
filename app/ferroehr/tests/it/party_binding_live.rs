// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each replica's copy of the binding lookups and the bound `PERSON`s' names
//! (#5771), over a real PostgreSQL 19 with two services on one store: a held
//! lookup reads nothing, a deprovisioning and a binding change hold on the
//! next request of every replica by the binding stamps, which no
//! notification is needed for, a rename holds once the `PERSON`'s
//! notification arrives, a request whose commit changed the side table marks
//! it for its own replica, and with the listener down every request reads the
//! store. No openEHR spec governs resolving a login to a party: our own
//! design.

use std::sync::Arc;
use std::time::Duration;

use ferrohealth_smart::party::PartyRef;
use ferrohealth_smart::party::source::Lookup;

use crate::party_binding_source::{
    GROUPS, GUID, LOGIN, NAMESPACE, PERSON_TEMPLATE, TODAY, delete, identities, key, mapping,
    person, professional, update,
};
use ferroehr::db::domain::DomainPools;
use ferroehr::ids::VoId;
use ferroehr::party_binding::live::tracking;
use ferroehr::party_binding::{IdentifierSelector, NameSelector, PersonSelectors};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;

/// How long a replica may take to hear a notification.
const HEARD: Duration = Duration::from_secs(5);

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

/// Two replicas over one fresh store, each listening on its own connection.
async fn replicas() -> (testkit::TestDb, FerroEhrService, FerroEhrService) {
    let (db, first) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let first = first.with_binding_mapping(named());
    let second =
        FerroEhrService::new(&DomainPools::from_shared(&db.pool())).with_binding_mapping(named());
    for replica in [&first, &second] {
        let listened = replica.bindings().listened();
        crate::policy_fixtures::listen(&db, &[Arc::clone(listened)]);
        for _ in 0..250 {
            if listened.is_listening() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(listened.is_listening(), "the binding listener connects");
    }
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

/// Waits until `replica` has heard a notification after the `seen`th, which
/// only a write of a `PERSON`'s version sends.
async fn heard(replica: &FerroEhrService, seen: u64) {
    assert!(
        replica
            .bindings()
            .listened()
            .notified_after(seen, HEARD)
            .await,
        "the replica hears the change"
    );
}

/// Waits until `replica` has heard every notification of the commits before,
/// so a lookup held after it is dropped by none of them.
async fn settled(replica: &FerroEhrService) {
    let listened = replica.bindings().listened();
    loop {
        let seen = listened.notifications();
        if !listened
            .notified_after(seen, Duration::from_millis(300))
            .await
        {
            return;
        }
    }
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
/// replica holds on the other's next lookup, before and after it hears the
/// `PERSON`'s notification (#6972).
#[tokio::test]
async fn a_deprovisioning_holds_on_every_replica() {
    let (db, first, second) = replicas().await;
    let value = "1b2c3d4e-5f60-4a71-8b92-a3b4c5d6e7f8";
    let (vo, uid) = professional(&first, value).await;
    settled(&second).await;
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

    let seen = second.bindings().listened().notifications();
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
        "the stamps decide the next lookup, before any notification"
    );
    heard(&second, seen).await;
    assert_eq!(lookup(&second, value).await, Lookup::Deprovisioned);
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
    settled(&first).await;
    settled(&second).await;
    for replica in [&first, &second] {
        assert_eq!(parties(&lookup(replica, kept).await), [person_ref(held)]);
        assert_eq!(parties(&lookup(replica, moved).await), [person_ref(vo)]);
    }
    let seen = [&first, &second].map(|replica| replica.bindings().listened().notifications());
    delete(&first, PartyKind::Person, &uid).await;
    for (replica, seen) in [&first, &second].into_iter().zip(seen) {
        heard(replica, seen).await;
    }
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
/// unbound, before and after it hears the `PERSON`'s notification (#6972).
#[tokio::test]
async fn a_new_binding_holds_on_every_replica() {
    let (_db, first, second) = replicas().await;
    let value = "2c3d4e5f-6071-4b82-9ca3-b4c5d6e7f809";
    assert_eq!(parties(&lookup(&second, value).await), []);
    let seen = second.bindings().listened().notifications();
    let (vo, _) = professional(&first, value).await;
    assert_eq!(
        parties(&lookup(&second, value).await),
        [person_ref(vo)],
        "the stamps decide the next lookup, before any notification"
    );
    heard(&second, seen).await;
    assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);
}

/// A rename holds on the next name read of every replica.
#[tokio::test]
async fn a_rename_holds_on_every_replica() {
    let (_db, first, second) = replicas().await;
    let value = "3d4e5f60-7182-4c93-8db4-c5d6e7f8091a";
    let (vo, uid) = professional(&first, value).await;
    let name = |replica: &FerroEhrService| {
        let source = replica.party_source(NAMESPACE);
        async move { source.name(vo.0).await.expect("the name") }
    };
    assert_eq!(name(&second).await.as_deref(), Some("professional"));

    let mut renamed = person(PERSON_TEMPLATE, &[key(value)]);
    renamed["identities"] = identities("renamed");
    let seen = second.bindings().listened().notifications();
    update(&first, PartyKind::Person, vo, &uid, &renamed, "532").await;
    heard(&second, seen).await;
    assert_eq!(name(&second).await.as_deref(), Some("renamed"));
}

/// With the listener down, every lookup reads the store.
#[tokio::test]
async fn with_the_listener_down_every_lookup_reads_the_store() {
    let (db, svc) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let svc = svc.with_binding_mapping(named());
    assert!(!svc.bindings().listened().is_listening());
    let value = "4e5f6071-8293-4da4-9ec5-d6e7f8091a2b";
    let (vo, _) = professional(&svc, value).await;
    assert_eq!(parties(&lookup(&svc, value).await), [person_ref(vo)]);
    unheard(
        &db,
        "UPDATE party.binding_identifier SET value = 'elsewhere' WHERE selector = 'key'",
    )
    .await;
    assert_eq!(
        parties(&lookup(&svc, value).await),
        [],
        "the lookup read the store again"
    );
}

/// Two replicas over one fresh store, the second listening where no change
/// of the store is notified, with the database its listener connects to.
async fn deaf_second() -> (
    testkit::TestDb,
    FerroEhrService,
    FerroEhrService,
    testkit::TestDb,
) {
    let (db, first) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let first = first.with_binding_mapping(named());
    let second =
        FerroEhrService::new(&DomainPools::from_shared(&db.pool())).with_binding_mapping(named());
    let elsewhere = crate::policy_fixtures::deaf(&[Arc::clone(second.bindings().listened())]).await;
    (db, first, second, elsewhere)
}

/// A deprovisioning and a new binding committed on another replica decide
/// the next lookup of a replica whose notification never arrives: a held
/// lookup is taken only at the binding revision the request reads from the
/// store (#6048).
#[tokio::test]
async fn a_change_whose_notification_is_withheld_decides_the_next_lookup() {
    let (_db, first, second, _elsewhere) = deaf_second().await;
    let value = "4e5f6071-8293-4da4-9ec5-d6e7f8091a2b";
    let other = "5f607182-93a4-4eb5-8fd6-e7f8091a2b3c";
    let (vo, uid) = professional(&first, value).await;
    assert_eq!(parties(&lookup(&second, value).await), [person_ref(vo)]);
    assert_eq!(parties(&lookup(&second, other).await), []);

    delete(&first, PartyKind::Person, &uid).await;
    let (bound, _) = professional(&first, other).await;
    assert_eq!(
        second.bindings().listened().notifications(),
        0,
        "the second replica heard nothing"
    );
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
        .listen(ferroehr::party_binding::live::CHANNEL)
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
    let named = [
        (r#"{"k": ["urn:probe", "guid", "probe-1"]}"#, 2),
        (r#"{"p": "#, 2),
        (r#"{"p": "#, 2),
        (r#"["*"]"#, 1),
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
        assert!(stamped.contains(named), "{statements:?}: {stamped}");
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
