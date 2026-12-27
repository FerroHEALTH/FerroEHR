// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The latest version of a composition is the one added last, on the trunk or a
//! branch (RM common `VERSIONED_OBJECT.latest_version`), for every read and
//! precondition that says "latest".
//!
//! A change to a version copied from another system is a branch (RM common
//! master06 §Subsequent Local Modifications), so each case corrects a received
//! composition. No openEHR spec governs the head row: our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::storage::version_repo::read::{Body, StoredVersion, VersionAt, read_one};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::fixtures::{commit_audit, composition, db_now, deleting, first_version_uid, uv};
use crate::latest_head::head_on_trunk;
use crate::service_branching::{FOREIGN, foreign_extract, import_foreign};

/// The id this system gives the versions it creates.
const LOCAL: &str = ferroehr::service::DEFAULT_SYSTEM_ID;

/// A store that holds a composition received from [`FOREIGN`] at version 2.
struct Received {
    db: testkit::TestDb,
    svc: FerroEhrService,
    ehr: EhrId,
    object: VoId,
    /// The extract it came in.
    extract: Value,
}

impl Received {
    async fn new() -> Self {
        let (_source_db, source) = crate::fixtures::service().await;
        let (db, svc) = crate::fixtures::service().await;
        let (extract, vo) = foreign_extract(&source).await;
        let (ehr, object) = import_foreign(&svc, extract.clone(), &vo).await;
        Self {
            db,
            svc,
            ehr,
            object,
            extract,
        }
    }

    /// The uid of the version `tree` that `system` created.
    fn uid(&self, system: &str, tree: &str) -> String {
        format!("{}::{system}::{tree}", self.object)
    }

    /// Corrects the version `preceding`; the uid of the correction.
    async fn correct(&self, preceding: &str) -> Result<String, ServiceError> {
        self.svc
            .update_composition(
                self.ehr,
                self.object,
                uv(&composition("corrected"), "251", Some(preceding)),
            )
            .await
            .map(|committed| committed.version_uid())
    }

    /// Logically deletes the received version.
    async fn delete(&self) {
        let received = self.uid(FOREIGN, "2").parse().expect("a version uid");
        self.svc
            .delete_composition(self.ehr, &received, deleting(None), &Unscoped)
            .await
            .expect("the delete");
    }

    /// Changes the version `preceding` in a CONTRIBUTION; the uid of the change.
    async fn contribute(&self, preceding: &str) -> String {
        let change = json!({
            "versions": [{
                "data": composition("contributed"),
                "preceding_version_uid": { "value": preceding },
                "lifecycle_state": crate::fixtures::lifecycle("532"),
                "commit_audit": commit_audit("251", "modification", "a tester")
            }],
            "audit": commit_audit("251", "modification", "a tester")
        });
        let answer = self
            .svc
            .create_ehr_contribution(self.ehr, change)
            .await
            .expect("the CONTRIBUTION commits");
        first_version_uid(&answer.body)
    }

    /// Receives version 3 of the trunk from [`FOREIGN`].
    async fn receive_the_next(&self) {
        let mut extract = self.extract.clone();
        extract["chapters"][0]["items"]
            .as_array_mut()
            .expect("the items")
            .retain(|item| item["item"]["uid"]["value"] == json!(self.object.to_string()));
        let next = extract
            .to_string()
            .replace(&self.uid(FOREIGN, "2"), &self.uid(FOREIGN, "3"));
        let next: Value = serde_json::from_str(&next).expect("the extract parses");
        self.svc
            .import_ehr_extract(
                self.ehr,
                openehr_its::json::from_canonical_value(&next).expect("EXTRACT deserializes"),
            )
            .await
            .expect("the next trunk version lands");
    }

    /// The version `at` addresses.
    async fn version(&self, at: VersionAt) -> StoredVersion {
        read_one(&self.db.pool(), at, Body::Parsed)
            .await
            .expect("the read")
            .expect("a version")
    }

    /// The uid of the latest version.
    async fn latest(&self) -> String {
        named(&self.version(VersionAt::Current(self.object)).await)
    }
}

/// The uid of `version`.
fn named(version: &StoredVersion) -> String {
    let (trunk, branch, at) = (
        version.trunk_version,
        version.branch_number,
        version.branch_version,
    );
    let tree = if branch == 0 {
        trunk.to_string()
    } else {
        format!("{trunk}.{branch}.{at}")
    };
    format!("{}::{}::{tree}", version.vo_id, version.creating_system_id)
}

/// ITS-REST `composition_update`: "The existing latest `version_uid` […] must be
/// specified in the `If-Match` header", and `412_COMPOSITION` names the latest.
#[tokio::test]
async fn a_second_correction_names_the_first_and_goes_on_from_it() {
    let store = Received::new().await;
    let received = store.uid(FOREIGN, "2");
    let first = store.correct(&received).await.expect("the correction");
    assert_eq!(first, store.uid(LOCAL, "2.1.1"));
    assert_eq!(store.latest().await, first);

    let refused = store
        .correct(&received)
        .await
        .expect_err("the received version is not the latest");
    assert!(matches!(refused, ServiceError::VersionConflict(_)));
    assert!(
        refused.message().contains(&first),
        "the refusal names the latest version: {}",
        refused.message()
    );

    let second = store.correct(&first).await.expect("the second correction");
    assert_eq!(second, store.uid(LOCAL, "2.1.2"));
    assert_eq!(store.latest().await, second);
}

#[tokio::test]
async fn a_received_version_deleted_here_is_read_as_deleted() {
    let store = Received::new().await;
    store.delete().await;
    let latest = store.version(VersionAt::Current(store.object)).await;
    assert_eq!(named(&latest), store.uid(LOCAL, "2.1.1"));
    assert_eq!(latest.lifecycle_state, "523");
    assert_eq!(latest.canonical, Value::Null);
}

#[tokio::test]
async fn a_version_at_a_time_is_the_latest_of_that_time() {
    let store = Received::new().await;
    let pool = store.db.pool();
    let before = db_now(&pool).await;
    let first = store
        .correct(&store.uid(FOREIGN, "2"))
        .await
        .expect("the correction");
    let between = db_now(&pool).await;
    let second = store.correct(&first).await.expect("the second correction");
    let after = db_now(&pool).await;
    for (at, expected) in [
        (before, store.uid(FOREIGN, "2")),
        (between, first),
        (after, second),
    ] {
        let then = store.version(VersionAt::Instant(store.object, at)).await;
        assert_eq!(named(&then), expected);
    }
}

#[tokio::test]
async fn a_trunk_version_received_later_is_the_latest() {
    let store = Received::new().await;
    store
        .correct(&store.uid(FOREIGN, "2"))
        .await
        .expect("the correction");
    store.receive_the_next().await;
    assert_eq!(store.latest().await, store.uid(FOREIGN, "3"));
}

/// Two branches of one number are two lines when they start at two forks (RM
/// common master06 §The 'Virtual Version Tree').
#[tokio::test]
async fn a_branch_goes_on_beside_one_of_the_same_number_at_another_fork() {
    let store = Received::new().await;
    let at_two = store.contribute(&store.uid(FOREIGN, "2")).await;
    store.receive_the_next().await;
    let at_three = store.contribute(&store.uid(FOREIGN, "3")).await;
    assert_eq!(at_three, store.uid(LOCAL, "3.1.1"));

    let next = store.contribute(&at_two).await;
    assert_eq!(next, store.uid(LOCAL, "2.1.2"));
    assert_eq!(store.latest().await, next);
}

/// A version made here that comes back in an import is continued on its line under
/// the id this system has now, and is a copy under any other.
#[tokio::test]
async fn a_version_of_this_system_imported_back_goes_on_on_its_line() {
    for (id, next) in [(LOCAL, "3"), ("renamed.example.org", "2.1.1")] {
        let (_source_db, source) = crate::fixtures::service().await;
        let (_db, svc) = crate::fixtures::service().await;
        let svc = svc.with_system_id(id);
        let (extract, vo) = foreign_extract(&source).await;
        let own: Value = serde_json::from_str(
            &extract
                .to_string()
                .replace(&format!("::{FOREIGN}::"), &format!("::{LOCAL}::")),
        )
        .expect("the extract parses");
        let (ehr, object) = import_foreign(&svc, own, &vo).await;
        let changed = svc
            .update_composition(
                ehr,
                object,
                uv(
                    &composition("changed"),
                    "251",
                    Some(&format!("{object}::{LOCAL}::2")),
                ),
            )
            .await
            .expect("the change")
            .version_uid();
        assert_eq!(changed, format!("{object}::{id}::{next}"));
    }
}

/// RM common master06 §Copying: branch versions "cannot be copied without their
/// corresponding preceding versions on the same branch (if any) and trunk versions
/// also being copied".
#[tokio::test]
async fn an_extract_of_the_latest_version_carries_its_branch_and_its_fork() {
    let store = Received::new().await;
    let first = store
        .correct(&store.uid(FOREIGN, "2"))
        .await
        .expect("the correction");
    let second = store.correct(&first).await.expect("the second correction");
    let extract = store.svc.export_ehr(store.ehr).await.expect("the export");

    let (_db, other) = crate::fixtures::service().await;
    let copy = EhrId(Uuid::now_v7());
    other
        .import_ehr(
            Some(copy),
            openehr_its::json::from_canonical_value(&extract).expect("EXTRACT deserializes"),
        )
        .await
        .expect("the copy closure holds");
    let latest = other
        .read_composition_raw(copy, store.object, None)
        .await
        .expect("the copy reads")
        .body
        .into_value()
        .expect("the stored COMPOSITION decodes");
    assert_eq!(latest["uid"]["value"], json!(second));
}

/// The lifecycle state the head row of `object` names.
async fn head_state(pool: &PgPool, object: VoId) -> String {
    sqlx::query_scalar("SELECT lifecycle_state FROM vo_head WHERE vo_id = $1")
        .bind(object.0)
        .fetch_one(pool)
        .await
        .expect("the head row")
}

#[tokio::test]
async fn a_start_brings_a_stored_composition_to_its_latest_version() {
    let store = Received::new().await;
    let pool = store.db.pool();
    store.delete().await;
    head_on_trunk(&pool, "clinical", store.object).await;
    assert_eq!(store.latest().await, store.uid(FOREIGN, "2"));

    let moved = store.svc.point_records_at_latest().await.expect("the step");
    assert_eq!(moved, 1);
    assert_eq!(store.latest().await, store.uid(LOCAL, "2.1.1"));
    assert_eq!(head_state(&pool, store.object).await, "523");
    let again = store.svc.point_records_at_latest().await.expect("the step");
    assert_eq!(again, 0, "a head at the latest version stays");
}
