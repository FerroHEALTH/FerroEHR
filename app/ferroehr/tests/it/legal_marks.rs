// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The legal marks against a real `PostgreSQL` 18 (shared testkit harness):
//! restriction of processing, the research objection, and the retention
//! register.
//!
//! **No openEHR spec governs any of this — our own design/extension.** What the
//! RM does settle is what these marks may NOT be built out of, and the suite
//! asserts the consequences: `EHR_STATUS.is_queryable` limits population
//! queries only (RM ehr `master04-ehr_package.adoc` §EHR Status), so it cannot
//! stand in for a restriction that also refuses a point read; and content is
//! indelible (RM common `master06-change_control_package.adoc` §Logical
//! Deletion), so a retention period yields a LIST and never a deletion.
//!
//! The obligations under test are GDPR Art. 4(3) and Art. 18 (the mark, and
//! storage as the only processing left), Art. 18(3) (a lift is a later act on
//! a register that still holds the request), Art. 21(6) (the research
//! objection, which reaches research processing and not the care record), and
//! Art. 5(1)(e) with Art. 30(1)(f) (the periods and what has fallen due) —
//! `docs/law/eu/gdpr/text.html`.

use ferroehr::error::refusal::{Malformed, Missing};
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use serde_json::json;

use ferroehr::error::ServiceError;
use ferroehr::extensions::outbox::{After, OutboxDomain};
use ferroehr::ids::{EhrId, VoId};
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::storage::marks::RetentionPeriod;
use ferroehr::system_log::config::{AuditConfig, StoreConfig};
use ferroehr::system_log::sender;

use crate::fixtures::uv;

/// A fresh repository plus one EHR carrying an `EHR_STATUS` and a directory
/// `FOLDER`, and the `EHR_STATUS` version-container id.
async fn seed(svc: &FerroEhrService) -> (EhrId, VoId) {
    let ehr_id = crate::fixtures::create_ehr(svc).await;
    let status = svc
        .ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("status get");
    let status_ovid = status["uid"]["value"].as_str().expect("uid").to_owned();
    let status_vo = VoId(
        status_ovid
            .split("::")
            .next()
            .expect("object id")
            .parse()
            .expect("vo uuid"),
    );
    svc.create_directory(
        ehr_id,
        uv(
            &json!({
                "_type": "FOLDER",
                "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" },
                    "rm_version": "1.1.0"
                },
                "name": { "_type": "DV_TEXT", "value": "root" }
            }),
            "249",
            None,
        ),
    )
    .await
    .expect("directory");
    (ehr_id, status_vo)
}

/// The number of `EHR_STATUS` rows a population query (no `ehr_id` scope) can
/// see.
async fn population_rows(svc: &FerroEhrService) -> usize {
    let result = svc
        .execute_aql(
            "SELECT e/ehr_id/value FROM EHR e",
            None,
            &AqlQueryRequest::default(),
        )
        .await
        .expect("population query")
        .result_set
        .to_value()
        .unwrap();
    result["rows"].as_array().map_or(0, Vec::len)
}

/// The rows a query scoped to one EHR can see.
async fn scoped_rows(svc: &FerroEhrService, ehr_id: EhrId) -> usize {
    let result = svc
        .execute_aql(
            "SELECT e/ehr_id/value FROM EHR e",
            None,
            &AqlQueryRequest {
                ehr_ids: vec![ehr_id],
                ..AqlQueryRequest::default()
            },
        )
        .await
        .expect("scoped query")
        .result_set
        .to_value()
        .unwrap();
    result["rows"].as_array().map_or(0, Vec::len)
}

/// The outbox feed's events of one EHR, for a reader that has acknowledged
/// nothing.
async fn feed_rows(svc: &FerroEhrService, ehr_id: EhrId) -> usize {
    crate::policy_fixtures::grant_reader(svc, "legal-marks").await;
    let ehr = ehr_id.to_string();
    svc.outbox_events(OutboxDomain::Clinical, "legal-marks", After::Cursor, 1000)
        .await
        .expect("read the feed")
        .expect("no row is pruned")
        .iter()
        .filter(|event| {
            event.envelope.get("ehr_id").and_then(|id| id.as_str()) == Some(ehr.as_str())
        })
        .count()
}

#[tokio::test]
async fn a_restricted_object_is_refused_on_every_read_and_write_path() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (ehr_id, status_vo) = seed(&svc).await;

    // Before the mark: the EHR_STATUS reads, and the population query sees it.
    let mut update_body = svc
        .ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("an unrestricted status reads");
    let status_ovid = update_body["uid"]["value"]
        .as_str()
        .expect("status uid")
        .to_owned();
    update_body
        .as_object_mut()
        .expect("status object")
        .remove("uid");
    update_body["is_queryable"] = json!(false);
    assert_eq!(
        population_rows(&svc).await,
        1,
        "the EHR is in the population"
    );

    svc.restrict_processing(ehr_id, Some(status_vo), "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR_STATUS");

    // The point read is a 403 that NAMES the restriction — not a 404, which
    // would deny the record exists, and not a 403 from the access layer, which
    // would send the caller to fix their credentials.
    let refusal = svc
        .ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect_err("a restricted status is refused");
    assert!(matches!(&refusal, ServiceError::Restricted(_)));
    assert!(
        refusal.message().contains("restricted") && refusal.message().contains("Art. 18"),
        "the refusal names the restriction: {}",
        refusal.message()
    );

    // The revision history is the same object's change record, refused alike.
    let history = svc
        .ehr_object_revision_history(ehr_id, EhrObject::Status)
        .await
        .map(|r| r.body)
        .expect_err("a restricted object's revision history is refused");
    assert!(matches!(&history, ServiceError::Restricted(_)));

    // A write to it is refused: Art. 18(2) leaves only storage. The body is
    // the one read back before the mark, so the refusal is the restriction's
    // and not a validation failure standing in for it.
    let write =
        Box::pin(svc.replace_ehr_status(ehr_id, uv(&update_body, "251", Some(&status_ovid))))
            .await
            .map(|m| m.uid)
            .expect_err("a write to a restricted object is refused");
    assert!(matches!(&write, ServiceError::Restricted(_)));

    // An EHR Extract that brings the next version of it is a write too.
    let next = crate::extract_parties::item(
        "X_VERSIONED_EHR_STATUS",
        status_vo.0,
        &[crate::extract_parties::received(
            status_vo.0,
            2,
            &update_body,
        )],
    );
    let next = crate::extract_parties::extract_of(&[next]);
    let import = Box::pin(svc.import_ehr_extract(ehr_id, next, &Unscoped))
        .await
        .expect_err("an import onto a restricted object is refused");
    assert!(matches!(&import, ServiceError::Restricted(_)));

    // The stored rows are untouched: a restriction limits processing, it does
    // not remove anything.
    let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM version WHERE vo_id = $1")
        .bind(status_vo.0)
        .fetch_one(&pool)
        .await
        .expect("version count");
    assert!(versions >= 1, "the stored versions stay in storage");

    // The lift is a later act on the same register, and the read works again.
    svc.lift_restriction(ehr_id, Some(status_vo))
        .await
        .expect("lift");
    svc.ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("a lifted status reads again");

    // Art. 18(3) needs the sequence, so the register still carries the request.
    let register = svc.restriction_register(ehr_id).await.expect("register");
    assert_eq!(register.len(), 1, "the lift did not erase the request");
    assert_eq!(register[0].ground, "gdpr-18-1-a");
    assert!(
        register[0].lifted_at.is_some(),
        "the lift is recorded on the row it lifted"
    );
}

#[tokio::test]
async fn a_whole_ehr_restriction_reaches_every_object_and_the_event_stream() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = crate::policy_fixtures::granting(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    ))
    .await;
    let (ehr_id, _status_vo) = seed(&svc).await;

    svc.restrict_processing(ehr_id, None, "gdpr-18-1-b", Some("under review"))
        .await
        .expect("restrict the whole EHR");

    assert!(
        svc.ehr_object(ehr_id, EhrObject::Status, None)
            .await
            .map(|r| r.body)
            .is_err(),
        "the status of a restricted EHR is refused"
    );
    assert!(
        svc.get_directory_at_time(ehr_id, None, None).await.is_err(),
        "the directory of a restricted EHR is refused"
    );
    assert_eq!(
        population_rows(&svc).await,
        0,
        "a restricted EHR contributes no row to a population query"
    );
    assert_eq!(
        scoped_rows(&svc, ehr_id).await,
        0,
        "the restriction is not a population-only gate: it holds under an \
         ehr_id scope too, unlike is_queryable"
    );
    let extract = svc
        .export_ehr(ehr_id, &Unscoped)
        .await
        .expect_err("an Extract of a restricted EHR is refused");
    assert!(matches!(&extract, ServiceError::Restricted(_)));
    assert_eq!(
        feed_rows(&svc, ehr_id).await,
        0,
        "no event of a restricted EHR is in the feed"
    );

    // Lifting the whole-EHR restriction restores every path.
    svc.lift_restriction(ehr_id, None).await.expect("lift");
    svc.ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("the status reads again");
    assert_eq!(population_rows(&svc).await, 1);
    assert!(
        feed_rows(&svc, ehr_id).await > 0,
        "the withheld events are served once the restriction is lifted"
    );
}

#[tokio::test]
async fn an_object_restriction_survives_a_whole_ehr_lift() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr_id, status_vo) = seed(&svc).await;

    svc.restrict_processing(ehr_id, None, "gdpr-18-1-c", None)
        .await
        .expect("whole-EHR restriction");
    svc.restrict_processing(ehr_id, Some(status_vo), "gdpr-18-1-a", None)
        .await
        .expect("object restriction");

    svc.lift_restriction(ehr_id, None)
        .await
        .expect("lift the whole-EHR grain only");

    // The directory is free again; the separately restricted status is not.
    svc.get_directory_at_time(ehr_id, None, None)
        .await
        .expect("the directory is no longer restricted");
    assert!(
        svc.ehr_object(ehr_id, EhrObject::Status, None)
            .await
            .map(|r| r.body)
            .is_err(),
        "the object-scoped restriction stands on its own"
    );
}

#[tokio::test]
async fn an_unknown_target_or_ground_is_refused_before_anything_is_recorded() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr_id, status_vo) = seed(&svc).await;

    let bad_ground = svc
        .restrict_processing(ehr_id, None, "because-we-felt-like-it", None)
        .await
        .expect_err("a ground outside the closed list is refused");
    assert!(
        matches!(&bad_ground, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition)
    );

    let unknown_ehr = svc
        .restrict_processing(EhrId(uuid::Uuid::now_v7()), None, "national", None)
        .await
        .expect_err("an unknown EHR is refused");
    assert!(matches!(&unknown_ehr, ServiceError::NotFound(r) if r.kind == Missing::Ehr));

    let foreign = svc
        .restrict_processing(
            crate::fixtures::create_ehr(&svc).await,
            Some(status_vo),
            "national",
            None,
        )
        .await
        .expect_err("an object in another EHR is refused");
    assert!(matches!(&foreign, ServiceError::NotFound(r) if r.kind == Missing::VersionedObject));

    assert!(
        svc.restriction_register(ehr_id)
            .await
            .expect("register")
            .is_empty(),
        "a refused request records nothing"
    );
}

#[tokio::test]
async fn a_research_objection_leaves_the_population_and_the_care_record_alone() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = crate::policy_fixtures::granting(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    ))
    .await;
    let (ehr_id, _status_vo) = seed(&svc).await;

    assert_eq!(population_rows(&svc).await, 1);

    svc.set_research_objection(ehr_id, true, None)
        .await
        .expect("record the objection");

    assert_eq!(
        population_rows(&svc).await,
        0,
        "an objected EHR leaves the research population (Art. 21(6))"
    );
    assert_eq!(
        scoped_rows(&svc, ehr_id).await,
        1,
        "a query naming the ehr_id is care, not research, and is untouched"
    );
    svc.ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("the treating clinician's read is untouched");
    let extract = svc
        .export_ehr(ehr_id, &Unscoped)
        .await
        .expect_err("an Extract of an objected EHR is refused");
    assert!(matches!(&extract, ServiceError::Restricted(_)));
    assert!(
        extract.message().contains("Art. 21(6)"),
        "the refusal names the objection rather than a restriction: {}",
        extract.message()
    );
    assert_eq!(
        feed_rows(&svc, ehr_id).await,
        0,
        "no event of an objected EHR is in the feed"
    );

    // The controller's Art. 21(6) public-interest override puts it back, and
    // says on whose authority.
    svc.set_research_objection(ehr_id, true, Some("public-health surveillance"))
        .await
        .expect("record the override");
    assert_eq!(population_rows(&svc).await, 1);
    svc.export_ehr(ehr_id, &Unscoped)
        .await
        .expect("an overridden objection exports again");
    assert!(feed_rows(&svc, ehr_id).await > 0);

    // Withdrawing carries no ground: there is nothing left to override.
    let bad = svc
        .set_research_objection(ehr_id, false, Some("still important"))
        .await
        .expect_err("a withdrawal with a ground is refused");
    assert!(matches!(&bad, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    svc.set_research_objection(ehr_id, false, None)
        .await
        .expect("withdraw");
    assert_eq!(population_rows(&svc).await, 1);
}

#[tokio::test]
async fn the_retention_register_lists_what_is_due_and_deletes_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (ehr_id, status_vo) = seed(&svc).await;

    // EPDV Art. 10 Abs. 1 lit. d asks a certified community to destroy the
    // medical data of the dossier after twenty years, so the category is the
    // whole EHR and the due row counts every object of it.
    svc.put_retention_policy(RetentionPeriod {
        kind: "EHR",
        jurisdiction: "CH",
        category: None,
        origin: None,
        period: "20 years",
        anchor: "last_commit",
        source: "EPDV Art. 10 Abs. 1 lit. d",
    })
    .await
    .expect("declare the CH period");
    let policies = svc.retention_policies().await.expect("register");
    assert_eq!(policies.len(), 1);
    assert_eq!(policies[0].source, "EPDV Art. 10 Abs. 1 lit. d");

    // A period the register refuses stays out of it.
    let bad = svc
        .put_retention_policy(RetentionPeriod {
            kind: "SOMETHING_ELSE",
            jurisdiction: "CH",
            category: None,
            origin: None,
            period: "20 years",
            anchor: "last_commit",
            source: "x",
        })
        .await
        .expect_err("an unknown content category is refused");
    assert!(matches!(&bad, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));

    // Anchored in the past, the EHR falls due.
    svc.put_retention_anchor(ehr_id, "CH", Some("1990-01-01T00:00:00Z"), None)
        .await
        .expect("anchor");
    let due = svc.retention_due(100).await.expect("due list");
    assert_eq!(due.len(), 1, "one category in force, one row");
    assert_eq!(due[0].ehr_id, ehr_id);
    assert_eq!(due[0].source, "EPDV Art. 10 Abs. 1 lit. d");
    assert_eq!(due[0].objects_held, 0);

    // Nothing was deleted by the listing: the record is indelible and disposal
    // is the controller's act.
    svc.ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("the due EHR still serves its content");

    // A per-object hold moves the object from due to held (EPDV Art. 10
    // Abs. 2 lit. b).
    let due_before = due[0].objects_due;
    svc.set_retention_hold(status_vo, true).await.expect("hold");
    let held = svc.retention_due(100).await.expect("due list");
    assert_eq!(held[0].objects_held, 1);
    assert_eq!(held[0].objects_due, due_before - 1);

    // An EHR-wide hold takes the EHR off the list entirely.
    svc.put_retention_anchor(
        ehr_id,
        "CH",
        Some("1990-01-01T00:00:00Z"),
        Some(("2026-09-15T00:00:00Z", "litigation hold")),
    )
    .await
    .expect("EHR-wide hold");
    assert!(
        svc.retention_due(100).await.expect("due list").is_empty(),
        "a held EHR is not due whatever its period says"
    );

    // A hold instant with no ground is refused: a hold nobody can account for
    // is not a record of anything.
    let bad_hold: Result<i64, sqlx::Error> = sqlx::query_scalar(
        "INSERT INTO retention_anchor (ehr_id, jurisdiction, hold_at) \
         VALUES ($1, 'CH', now()) RETURNING 1",
    )
    .bind(EhrId(uuid::Uuid::now_v7()))
    .fetch_one(&pool)
    .await;
    assert!(bad_hold.is_err(), "the CHECK refuses a groundless hold");
}

/// The stored token of the priority category `code`, as `ehds-logging` writes
/// it (HL7 Europe's `EEHRxFDocumentPriorityCategoryCS`).
fn token(code: &str) -> String {
    format!(
        "http://hl7.eu/fhir/health-data-api/CodeSystem/eehrxf-document-priority-category-cs|{code}"
    )
}

/// A COMPOSITION period in DE keyed on `category` and on no origin.
fn de_composition<'a>(category: Option<&'a str>, period: &'a str) -> RetentionPeriod<'a> {
    RetentionPeriod {
        kind: "COMPOSITION",
        jurisdiction: "DE",
        category,
        origin: None,
        period,
        anchor: "last_commit",
        source: "test period",
    }
}

/// Declare three COMPOSITION periods in DE: ten years for test results, thirty
/// for imaging (the longest), and five keyed on no category, each priority
/// category named by its bare code.
async fn declare_category_periods(svc: &FerroEhrService) {
    for (category, period) in [
        (Some("Laboratory-Reports"), "10 years"),
        (Some("Medical-Imaging"), "30 years"),
        (None, "5 years"),
    ] {
        svc.put_retention_policy(de_composition(category, period))
            .await
            .expect("declare the period");
    }
}

/// A period keyed on an EHDS priority category lists the objects the
/// `[audit.categories]` map places in it, and an object the map cannot
/// classify takes the longest period configured for its kind (Regulation (EU)
/// 2025/327 Annex II 3.4, `docs/law/eu/ehds/text.html`, #3621).
#[tokio::test]
async fn a_category_keyed_period_lists_its_objects_and_unclassified_takes_the_longest() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (ehr_id, _status_vo) = seed(&svc).await;

    // Two templateless compositions, classified by their root archetype: the
    // encounter is mapped to test results, the report is not mapped at all.
    svc.create_composition(
        ehr_id,
        uv(&crate::fixtures::composition("lab"), "249", None),
    )
    .await
    .expect("the mapped composition");
    let mut report = crate::fixtures::composition("unmapped");
    report["archetype_node_id"] = json!("openEHR-EHR-COMPOSITION.report.v1");
    report["archetype_details"]["archetype_id"]["value"] =
        json!("openEHR-EHR-COMPOSITION.report.v1");
    svc.create_composition(ehr_id, uv(&report, "249", None))
        .await
        .expect("the unmapped composition");

    let map: ferroehr::system_log::categories::CategoryMapConfig = toml::from_str(
        r#"
        [archetypes]
        "openEHR-EHR-COMPOSITION.encounter.v1" = ["Laboratory-Reports"]
        "#,
    )
    .expect("the map parses");
    let document = serde_json::to_string(&map).expect("the map serializes");
    svc.put_policy_register(Register::AuditCategories, 0, &document)
        .await
        .expect("write the category register, which mirrors the map");

    declare_category_periods(&svc).await;
    let bad = svc
        .put_retention_policy(de_composition(Some("laboratory"), "1 year"))
        .await
        .expect_err("an unknown category is refused");
    assert!(matches!(&bad, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    let policies = svc.retention_policies().await.expect("register");
    assert_eq!(
        policies.len(),
        3,
        "one row per kind, category and jurisdiction"
    );

    svc.put_retention_anchor(ehr_id, "DE", Some("1990-01-01T00:00:00Z"), None)
        .await
        .expect("anchor");
    let due = svc.retention_due(100).await.expect("due list");
    let row = |category: Option<String>| {
        due.iter()
            .find(|row| row.category == category)
            .expect("a due row for every category in force")
    };
    assert_eq!(
        row(None).objects_due,
        2,
        "the period keyed on no category lists every composition"
    );
    assert_eq!(
        row(Some(token("Laboratory-Reports"))).objects_due,
        1,
        "the mapped composition is listed under its category"
    );
    assert_eq!(
        row(Some(token("Medical-Imaging"))).objects_due,
        1,
        "the unclassified composition takes the longest period for its kind"
    );
    assert_eq!(due.len(), 3, "{due:#?}");

    // A map that classifies the report moves it out of the longest period.
    let map: ferroehr::system_log::categories::CategoryMapConfig = toml::from_str(
        r#"
        [archetypes]
        "openEHR-EHR-COMPOSITION.encounter.v1" = ["Laboratory-Reports"]
        "openEHR-EHR-COMPOSITION.report.v1" = ["Laboratory-Reports"]
        "#,
    )
    .expect("the map parses");
    let document = serde_json::to_string(&map).expect("the map serializes");
    svc.put_policy_register(Register::AuditCategories, 1, &document)
        .await
        .expect("write the second category register version");
    let due = svc.retention_due(100).await.expect("due list");
    assert!(
        due.iter()
            .all(|row| row.category != Some(token("Medical-Imaging"))),
        "a category row with no object is left out: {due:#?}"
    );
    assert_eq!(
        due.iter()
            .find(|row| row.category == Some(token("Laboratory-Reports")))
            .expect("the test-results row")
            .objects_due,
        2
    );
}

/// A period keyed on an origin a `data_origin` grant in the CDR names lists
/// the objects whose latest version came from it, an origin no grant names is
/// refused, and the period keyed on no origin still lists every object
/// (Regulation (EU) 2025/327 Annex II 3.4, `docs/law/eu/ehds/text.html`,
/// #4299, #5439).
#[tokio::test]
async fn an_origin_keyed_period_lists_the_objects_of_its_origin() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = crate::policy_fixtures::granting(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    ))
    .await;
    crate::policy_fixtures::granted(
        &svc,
        "lab-feed",
        &[crate::policy_fixtures::capability(
            "data_origin",
            &[crate::policy_fixtures::identified("origin", "lab.example")],
        )],
    )
    .await;
    let (ehr_id, _status_vo) = seed(&svc).await;

    let mut fed = crate::fixtures::composition("fed by the lab");
    fed["feeder_audit"] = json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS",
            "system_id": "lab.example"
        }
    });
    svc.create_composition(ehr_id, uv(&fed, "249", None))
        .await
        .expect("the fed composition");
    svc.create_composition(
        ehr_id,
        uv(&crate::fixtures::composition("home grown"), "249", None),
    )
    .await
    .expect("the direct composition");

    let period = |origin: Option<&'static str>, period: &'static str| RetentionPeriod {
        kind: "COMPOSITION",
        jurisdiction: "DE",
        category: None,
        origin,
        period,
        anchor: "last_commit",
        source: "test period",
    };
    let bad = svc
        .put_retention_policy(period(Some("pacs.example"), "1 year"))
        .await
        .expect_err("an unregistered origin is refused");
    assert!(matches!(&bad, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    svc.put_retention_policy(period(Some("lab.example"), "10 years"))
        .await
        .expect("declare the origin period");
    svc.put_retention_policy(period(None, "30 years"))
        .await
        .expect("declare the every-origin period");
    let policies = svc.retention_policies().await.expect("register");
    assert_eq!(
        policies
            .iter()
            .filter(|p| p.origin.as_deref() == Some("lab.example"))
            .count(),
        1
    );

    svc.put_retention_anchor(ehr_id, "DE", Some("1950-01-01T00:00:00Z"), None)
        .await
        .expect("anchor");
    let due = svc.retention_due(100).await.expect("due list");
    let row = |origin: Option<&str>| {
        due.iter()
            .find(|row| row.origin.as_deref() == origin)
            .expect("a due row per origin dimension")
    };
    assert_eq!(
        row(Some("lab.example")).objects_due,
        1,
        "only the fed composition came from the lab"
    );
    assert_eq!(
        row(None).objects_due,
        2,
        "the period keyed on no origin lists every composition"
    );
    assert_eq!(due.len(), 2, "{due:#?}");
}

#[tokio::test]
async fn setting_and_lifting_a_mark_is_recorded_in_the_access_trail() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let config = AuditConfig {
        enabled: true,
        store: StoreConfig {
            verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            full_verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            max_verify_lag: ferrohealth_config::units::Duration::from_secs(0),
            ..StoreConfig::default()
        },
        ..AuditConfig::default()
    };
    let (sender, _handle) = sender::start(config, None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_audit(sender);
    let (ehr_id, _status_vo) = seed(&svc).await;

    svc.restrict_processing(ehr_id, None, "gdpr-18-1-d", None)
        .await
        .expect("restrict");
    svc.lift_restriction(ehr_id, None).await.expect("lift");
    svc.set_research_objection(ehr_id, true, None)
        .await
        .expect("object");

    // The sender drains in the background, so the trail is polled rather than
    // read once. These three acts are exactly what a supervisory authority asks
    // about after the fact, so their absence would be the one thing the
    // repository could not account for.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let recorded: Vec<String> = sqlx::query_scalar(
            "SELECT resource_id FROM audit.access_trail \
             WHERE resource_id IS NOT NULL ORDER BY recorded_at",
        )
        .fetch_all(&pool)
        .await
        .expect("audit read");
        let marks: Vec<&String> = recorded
            .iter()
            .filter(|id| id.starts_with("restriction:") || id.starts_with("research-objection:"))
            .collect();
        if marks.len() >= 3 {
            assert_eq!(
                marks
                    .iter()
                    .filter(|id| id.as_str() == "restriction:ehr-wide")
                    .count(),
                2,
                "the restriction and its lift are two acts, both recorded: {marks:?}"
            );
            assert!(
                marks
                    .iter()
                    .any(|id| id.as_str() == "research-objection:ehr-wide"),
                "the objection is recorded: {marks:?}"
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the three administrative acts never reached the trail: {recorded:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// A lookup by subject finds no EHR whose `EHR_STATUS` alone is restricted,
/// since the subject is a value of the status, and answers as for a subject no
/// EHR names; a restriction of the whole EHR is told, and the lift brings the
/// EHR back (GDPR Art. 18(2), `docs/law/eu/gdpr/text.html`).
#[tokio::test]
async fn a_lookup_by_subject_finds_no_ehr_whose_status_alone_is_restricted() {
    let (_db, svc) = crate::fixtures::service().await;
    let status = crate::fixtures::status_for_subject("0190b3a2-5a3e-7c1d-9e2f-000000000001");
    let ehr_id = Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(
        openehr_its::json::from_canonical_value(&status).expect("an EHR_STATUS"),
    ))))
    .await
    .expect("create an EHR with a subject")
    .0;
    let ehr = openehr_its::json::to_canonical_value(
        &svc.ehr_read(ehr_id).await.expect("the EHR reads").body,
    );
    let status = ehr["ehr_status"]["id"]["value"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .map(VoId)
        .expect("EHR.ehr_status");
    let (named, other) = (
        "0190b3a2-5a3e-7c1d-9e2f-000000000001",
        "0190b3a2-5a3e-7c1d-9e2f-000000000002",
    );
    let lookup =
        async |subject: &str| crate::fixtures::read_by_subject(&svc, subject, "patients").await;
    let unknown = lookup(other).await.expect_err("no EHR names it");
    lookup(named).await.expect("before the mark");
    svc.restrict_processing(ehr_id, Some(status), "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR_STATUS");
    let hidden = lookup(named).await.expect_err("the status is marked");
    assert!(matches!(&hidden, ServiceError::NotFound(_)), "{hidden:?}");
    assert_eq!(hidden.message(), unknown.message(), "as for no EHR at all");
    svc.lift_restriction(ehr_id, Some(status))
        .await
        .expect("lift");
    lookup(named).await.expect("after the lift");
    svc.restrict_processing(ehr_id, None, "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR");
    let whole = lookup(named).await.expect_err("the EHR is marked");
    assert!(matches!(&whole, ServiceError::Restricted(_)), "{whole:?}");
}

/// A restriction on the `EHR_STATUS` alone, with no rule on single objects in
/// force: no query shows a value of its subject, however it names it, while
/// the rest of the EHR and every other EHR are read, and the lift brings the
/// value back (GDPR Art. 18(2), `docs/law/eu/gdpr/text.html`).
#[tokio::test]
async fn a_restricted_ehr_status_shows_no_value_of_its_subject() {
    let (_db, svc) = crate::fixtures::service().await;
    let mut ehrs = Vec::new();
    for name in ["Ada Proef", "Bram Proef"] {
        let person = crate::admin_fixture::person(
            name,
            &json!([{ "_type": "ELEMENT", "archetype_node_id": "at0003",
                "name": { "_type": "DV_TEXT", "value": "family" },
                "value": { "_type": "DV_TEXT", "value": name } }]),
        );
        let subject = crate::fixtures::create_party(&svc, uv(&person, "249", None))
            .await
            .expect("the subject is created")
            .0
            .to_string();
        let status = crate::fixtures::status_for_subject(&subject);
        let ehr_id = Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(
            openehr_its::json::from_canonical_value(&status).expect("an EHR_STATUS"),
        ))))
        .await
        .map(|(id, _)| id)
        .expect("create an EHR with a subject");
        ehrs.push((ehr_id, subject));
    }
    let restricted = ehrs[0].0;
    let ehr = openehr_its::json::to_canonical_value(
        &svc.ehr_read(restricted).await.expect("the EHR").body,
    );
    let status = VoId(
        ehr["ehr_status"]["id"]["value"]
            .as_str()
            .expect("EHR.ehr_status")
            .parse()
            .expect("a uuid"),
    );
    let id = "e/ehr_status/subject/external_ref/id/value";
    let namespace = "e/ehr_status/subject/external_ref/namespace";
    // Whether a query names a value of the subject of the EHR `ehr_id`.
    let shown = async |(ehr_id, subject): &(EhrId, String), expected: bool, when: &str| {
        let from = format!("FROM EHR e[ehr_id/value='{ehr_id}']");
        for aql in [
            format!("SELECT {id} {from}"),
            format!("SELECT {namespace} {from}"),
            format!("SELECT MAX({id}) {from}"),
            format!("SELECT MIN({namespace}) {from}"),
            format!("SELECT e/ehr_id/value {from} ORDER BY {id}"),
            format!("SELECT e/ehr_id/value FROM EHR e WHERE {id} = '{subject}'"),
            format!("SELECT e/ehr_id/value FROM EHR e WHERE {id} LIKE '{subject}*'"),
            format!("SELECT e/ehr_id/value FROM EHR e WHERE {id} matches {{'{subject}'}}"),
            format!(
                "SELECT e/ehr_id/value FROM PERSON p CONTAINS EHR e \
                 WHERE p/uid/value LIKE '{subject}::*'"
            ),
            format!(
                "SELECT s/subject/external_ref/id/value {from} \
                 CONTAINS ((VERSION v CONTAINS EHR_STATUS s) OR FOLDER f)"
            ),
            format!(
                "SELECT e/ehr_id/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
                 CONTAINS EHR_STATUS s[subject/external_ref/id/value = '{subject}']"
            ),
            format!(
                "SELECT e/ehr_id/value FROM EHR e CONTAINS ((VERSION v[ALL_VERSIONS] \
                 CONTAINS EHR_STATUS s[subject/external_ref/id/value = '{subject}']) OR FOLDER f)"
            ),
        ] {
            let served = svc
                .execute_aql(&aql, None, &AqlQueryRequest::default())
                .await
                .unwrap_or_else(|error| panic!("{aql}: {error:?}"))
                .result_set
                .to_value()
                .expect("a result set");
            let shows = served["rows"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| !row[0].is_null()));
            assert_eq!(shows, expected, "{when}: {aql}: {}", served["rows"]);
        }
    };
    shown(&ehrs[0], true, "before the mark").await;
    svc.restrict_processing(restricted, Some(status), "gdpr-18-1-a", None)
        .await
        .expect("restrict the EHR_STATUS");
    shown(&ehrs[0], false, "restricted").await;
    shown(&ehrs[1], true, "another EHR").await;
    assert_eq!(population_rows(&svc).await, 2, "both EHRs are still read");
    svc.lift_restriction(restricted, Some(status))
        .await
        .expect("lift");
    shown(&ehrs[0], true, "lifted").await;
}
