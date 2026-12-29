// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one write of an EHR's access settings an application has: a
//! CONTRIBUTION with an `EHR_ACCESS` version, alone or beside other versions
//! (#8418). Who may not write the settings may not write them in any set, a
//! set is stored whole or not at all (RM common
//! `master06-change_control_package.adoc` §Contributions), and the record of
//! the act is stored with it or not at all. The gate-keepers and the record
//! are our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::fixtures::{change_type, composition};
use crate::operator_acts::{drained, recording};
use crate::service_ehr_access::{
    Caller, access_contribution, administrator, as_caller, kept, marked, professional,
    representative, setup, subject, write,
};

/// The act the access log names for a commit of the settings.
const ACT: &str = "ehr-access:ehr-wide";

/// A `PERSON` the settings name nowhere.
const STRANGER: uuid::Uuid = uuid::Uuid::from_u128(0x0190_b3a2_5a3e_7c1d_9e2f_3b4c_5d6e_7f82);

/// What a set commits beside the version of the settings.
#[derive(Debug, Clone, Copy)]
enum Beside {
    Nothing,
    /// A new COMPOSITION before the settings.
    CompositionFirst,
    /// A new COMPOSITION after the settings.
    CompositionLast,
}

const SETS: [Beside; 3] = [
    Beside::Nothing,
    Beside::CompositionFirst,
    Beside::CompositionLast,
];

/// The CONTRIBUTION, committed by `caller`, of `settings` over the version
/// `preceding` with what stands `beside` it.
async fn set(
    svc: &FerroEhrService,
    ehr: EhrId,
    caller: &Caller,
    (preceding, settings): (u32, &Value),
    beside: Beside,
) -> Value {
    let mut set = access_contribution(svc, ehr, caller, preceding, settings).await;
    let mut added = set["versions"][0].clone();
    added["commit_audit"]["change_type"] = change_type("249", "creation");
    added["data"] = composition("an invented note");
    added
        .as_object_mut()
        .expect("a member")
        .remove("preceding_version_uid");
    let members = set["versions"].as_array_mut().expect("the members");
    match beside {
        Beside::Nothing => {}
        Beside::CompositionFirst => members.insert(0, added),
        Beside::CompositionLast => members.push(added),
    }
    set
}

/// How many versions and CONTRIBUTIONs `ehr` holds.
async fn stored(pool: &PgPool, ehr: EhrId) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM clinical.version WHERE ehr_id = $1), \
                (SELECT count(*) FROM clinical.contribution WHERE ehr_id = $1)",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the stored versions")
}

/// The action of each record of the act in the access log.
async fn acts(pool: &PgPool) -> Vec<Option<String>> {
    sqlx::query_scalar("SELECT action FROM audit.access_trail WHERE resource_id = $1")
        .bind(ACT)
        .fetch_all(pool)
        .await
        .expect("the access trail reads")
}

/// Whoever the settings in force do not name is refused `403` with the
/// settings alone and with them in any place of a larger set, of which nothing
/// is stored and no act is recorded. The same caller's COMPOSITION commits
/// without the settings, so it is the settings the set is refused for.
#[tokio::test]
async fn no_set_carries_the_settings_past_the_gate_keepers() {
    let (db, svc, ehr, guardian) = setup().await;
    let pool = db.pool();
    write(&svc, ehr, &administrator(), 1, &kept(guardian))
        .await
        .expect("the controller names the gate-keepers");
    let (svc, handle) = recording(svc, &pool).await;
    let before = stored(&pool, ehr).await;

    // A representative writes no COMPOSITION of a professional, so theirs is the settings alone.
    for (who, caller, sets) in [
        ("a professional", professional(), &SETS[..]),
        (
            "a stranger",
            representative(STRANGER),
            &[Beside::Nothing][..],
        ),
    ] {
        for &beside in sets {
            let set = set(&svc, ehr, &caller, (2, &kept(guardian)), beside).await;
            let refused = as_caller(&caller, svc.create_ehr_contribution(ehr, set)).await;
            assert!(
                matches!(&refused, Err(e @ ServiceError::Forbidden(_)) if e.message().contains("gate-keeper")),
                "{who}, {beside:?}: {refused:?}"
            );
            assert_eq!(stored(&pool, ehr).await, before, "{who}, {beside:?}");
        }
    }

    let caller = professional();
    let mut alone = set(
        &svc,
        ehr,
        &caller,
        (2, &kept(guardian)),
        Beside::CompositionLast,
    )
    .await;
    alone["versions"].as_array_mut().expect("members").remove(0);
    as_caller(&caller, svc.create_ehr_contribution(ehr, alone))
        .await
        .expect("the composition alone commits");
    drained(svc, handle).await;
    assert_eq!(acts(&pool).await, Vec::new(), "nobody wrote the settings");
}

/// A set over a version that is not the current one is refused as a version
/// conflict for whoever may write the settings, and one whose other member is
/// refused leaves the settings as they are: nothing is stored or recorded.
#[tokio::test]
async fn a_refused_set_leaves_the_settings_and_no_record() {
    let (db, svc, ehr, guardian) = setup().await;
    let pool = db.pool();
    for preceding in [1, 2] {
        write(&svc, ehr, &administrator(), preceding, &kept(guardian))
            .await
            .expect("the controller writes");
    }
    let (svc, handle) = recording(svc, &pool).await;
    let before = stored(&pool, ehr).await;

    // A person writes no COMPOSITION of a professional, so theirs is the settings alone.
    for (who, caller, sets) in [
        ("the controller", administrator(), &SETS[..]),
        ("the subject", subject(), &[Beside::Nothing][..]),
    ] {
        for &beside in sets {
            for preceding in [1, 2, 9] {
                let set = set(&svc, ehr, &caller, (preceding, &kept(guardian)), beside).await;
                let refused = as_caller(&caller, svc.create_ehr_contribution(ehr, set)).await;
                assert!(
                    matches!(refused, Err(ServiceError::VersionConflict(_))),
                    "{who} over version {preceding}, {beside:?}: {refused:?}"
                );
            }
        }
    }
    for beside in [Beside::CompositionFirst, Beside::CompositionLast] {
        let caller = administrator();
        let mut set = set(&svc, ehr, &caller, (3, &kept(guardian)), beside).await;
        for member in set["versions"].as_array_mut().expect("the members") {
            if member["data"]["_type"] == json!("COMPOSITION") {
                member["data"]["name"]["value"] = json!("");
            }
        }
        let refused = as_caller(&caller, svc.create_ehr_contribution(ehr, set)).await;
        assert!(refused.is_err(), "{beside:?}: an empty name is refused");
    }
    assert_eq!(stored(&pool, ehr).await, before);
    drained(svc, handle).await;
    assert_eq!(acts(&pool).await, Vec::new(), "nothing was written");
}

/// Every set that writes the settings leaves one record of the act, and a set
/// without them leaves none.
#[tokio::test]
async fn each_commit_of_the_settings_is_recorded_once() {
    let (db, svc, ehr, guardian) = setup().await;
    let pool = db.pool();
    let (svc, handle) = recording(svc, &pool).await;
    let caller = administrator();
    for (preceding, beside) in (1..).zip(SETS) {
        let set = set(&svc, ehr, &caller, (preceding, &kept(guardian)), beside).await;
        as_caller(&caller, svc.create_ehr_contribution(ehr, set))
            .await
            .expect("the controller writes");
    }
    let mut alone = set(
        &svc,
        ehr,
        &caller,
        (4, &kept(guardian)),
        Beside::CompositionLast,
    )
    .await;
    alone["versions"].as_array_mut().expect("members").remove(0);
    as_caller(&caller, svc.create_ehr_contribution(ehr, alone))
        .await
        .expect("a composition commits");
    drained(svc, handle).await;
    assert_eq!(acts(&pool).await, vec![Some("U".to_owned()); SETS.len()]);
}

/// The record and the settings are one act: a commit the database refuses at
/// its very end leaves no record, and one whose record cannot be stored writes
/// no settings.
#[tokio::test]
async fn the_settings_and_their_record_are_stored_together_or_not_at_all() {
    for refused_at in [
        // The commit itself fails, after every row and the record are written
        // (PostgreSQL docs, `CREATE TRIGGER`, `INITIALLY DEFERRED`).
        "CREATE CONSTRAINT TRIGGER refuse AFTER INSERT ON clinical.contribution \
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION public.refuse()",
        // The record is refused before the commit.
        "CREATE TRIGGER refuse BEFORE INSERT ON audit.access_log_hold \
         FOR EACH ROW EXECUTE FUNCTION public.refuse()",
    ] {
        let (db, svc, ehr, guardian) = setup().await;
        let pool = db.pool();
        let (svc, handle) = recording(svc, &pool).await;
        let before = stored(&pool, ehr).await;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "CREATE FUNCTION public.refuse() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN RAISE EXCEPTION 'refused by the test'; END $$; {refused_at}"
        )))
        .execute(&pool)
        .await
        .expect("a trigger that refuses the write");

        let refused = write(&svc, ehr, &administrator(), 1, &kept(guardian)).await;
        assert!(refused.is_err(), "{refused_at}: {refused:?}");
        assert_eq!(stored(&pool, ehr).await, before, "{refused_at}");
        drained(svc, handle).await;
        assert_eq!(acts(&pool).await, Vec::new(), "{refused_at}");
    }
}

/// The level each record of the act names in the access log, oldest first.
async fn levels(pool: &PgPool) -> Vec<Option<String>> {
    let documents: Vec<String> = sqlx::query_scalar(
        "SELECT audit.access_log_document(r.content, sh.content, r.record_type, r.uid, \
         r.time_recorded, r.ehr_id, r.request_id, r.resource_id)::text \
         FROM audit.access_log_record r \
         LEFT JOIN audit.access_log_shared sh ON sh.digest = r.shared ORDER BY r.chain_seq",
    )
    .fetch_all(pool)
    .await
    .expect("the access log reads");
    documents
        .iter()
        .map(|document| crate::fixtures::canonical_entry(document))
        .filter(|entry| entry.contains(ACT))
        .map(|entry| {
            let entry: Value = serde_json::from_str(&entry).expect("an entry");
            entry["security_labels"][0]["defining_code"]["code_string"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

/// A controller's CONTRIBUTION that sets a marking is recorded with the level
/// it sets, and one that clears it, by `N` or by leaving it out, with the level
/// it clears (draft access control, Refusals). A representative's commit
/// carries a marking they are not shown, and its record names no level.
#[tokio::test]
async fn a_marking_is_recorded_with_its_level() {
    let (db, svc, ehr, guardian) = setup().await;
    let pool = db.pool();
    let (svc, handle) = recording(svc, &pool).await;
    let open = kept(guardian);
    let mut recorded = Vec::new();
    for (preceding, (caller, settings, level)) in (1..).zip([
        (administrator(), open.clone(), None),
        (administrator(), marked(open.clone(), "R"), Some("R")),
        (representative(guardian), open.clone(), None),
        (administrator(), marked(open.clone(), "V"), Some("V")),
        (administrator(), marked(open.clone(), "N"), Some("V")),
        (administrator(), marked(open.clone(), "R"), Some("R")),
        (administrator(), open.clone(), Some("R")),
        (administrator(), open.clone(), None),
    ]) {
        write(&svc, ehr, &caller, preceding, &settings)
            .await
            .unwrap_or_else(|refused| panic!("over version {preceding}: {refused:?}"));
        recorded.push(level.map(str::to_owned));
    }
    drained(svc, handle).await;
    assert_eq!(levels(&pool).await, recorded);
}
