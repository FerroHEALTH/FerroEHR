// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The marks that stand beside the versions of an EHR, through a dump and a load (#8828):
//! a restriction of processing (GDPR Art. 18), a hold on a result (Regulation (EU)
//! 2025/327 Art. 3(3)), an objection to research (GDPR Art. 21(6)) and what holds a record
//! from disposal. Each case asks the same questions of both repositories, so what the first
//! refuses the second refuses. No openEHR spec governs an archive or these marks: our own
//! design.

use std::path::Path;

use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::dump_load::marks::Marked;
use ferroehr::service::admin::types::{DumpLoadFailReport, ExportSpec};
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};

use crate::admin_fixture::{archive_dir, repository};
use crate::fixtures::{composition, create_ehr, uv};
use crate::whole_repository::WholeRepository as _;

/// A repository whose policy lets a hold on a result be placed.
async fn holding() -> (testkit::TestDb, FerroEhrService) {
    let (db, _pool, svc) = repository().await;
    svc.put_policy_register(
        Register::AccessDelay,
        0,
        r#"{"enabled": true, "categories": [], "max_delay": "72h"}"#,
    )
    .await
    .expect("the delay is on");
    (db, svc)
}

/// An EHR with two documents.
async fn recorded(svc: &FerroEhrService) -> (EhrId, [VoId; 2]) {
    let ehr = create_ehr(svc).await;
    let mut documents = [VoId(uuid::Uuid::nil()); 2];
    for (document, name) in documents.iter_mut().zip(["first", "second"]) {
        *document = svc
            .create_composition(ehr, uv(&composition(name), "249", None))
            .await
            .expect("the document commits")
            .vo_id;
    }
    (ehr, documents)
}

/// The repository's archive, loaded into another repository, and what that load reported.
async fn moved(svc: &FerroEhrService) -> (testkit::TestDb, FerroEhrService) {
    let dir = archive_dir();
    svc.export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("the dump");
    let (db, target) = holding().await;
    let reports: Vec<DumpLoadFailReport> = target.load_ehrs(dir.clone()).await.expect("the load");
    assert!(reports.is_empty(), "{reports:?}");
    std::fs::remove_dir_all(&dir).expect("the archive goes");
    (db, target)
}

/// What an answer is, without its content: served, or the refusal in its words.
fn told<T>(answer: Result<T, ServiceError>) -> String {
    match answer {
        Ok(_) => "served".to_owned(),
        Err(refusal) => format!("{refusal:?}"),
    }
}

/// What the repository answers about `ehr` and its documents to a reader, a query, an
/// export and the person, and what its registers hold.
async fn answers(svc: &FerroEhrService, ehr: EhrId, documents: &[VoId]) -> Vec<String> {
    let mut all = vec![
        told(svc.ehr_object(ehr, EhrObject::Status, None).await),
        told(svc.export_ehr(ehr, &Unscoped).await),
    ];
    for ehr_ids in [Vec::new(), vec![ehr]] {
        let rows = svc
            .execute_aql(
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c ORDER BY c/uid/value",
                None,
                &AqlQueryRequest {
                    ehr_ids,
                    ..AqlQueryRequest::default()
                },
            )
            .await
            .expect("the query runs")
            .result_set
            .to_value()
            .expect("its rows");
        all.push(rows["rows"].to_string());
    }
    for document in documents {
        all.push(told(svc.composition_revision_history(ehr, *document).await));
        let withheld = svc.is_object_withheld(*document).await.expect("it reads");
        all.push(format!("withheld from the person: {withheld}"));
    }
    all.push(format!(
        "{:?}",
        svc.restriction_register(ehr).await.expect("the register")
    ));
    all.push(format!(
        "{:?}",
        svc.access_delay_register(ehr).await.expect("the register")
    ));
    all.push(format!(
        "{:?}",
        svc.research_objection(ehr).await.expect("the objection")
    ));
    all.push(format!(
        "{:?}",
        svc.retention_anchor(ehr).await.expect("the anchor")
    ));
    all.push(format!(
        "{:?}",
        svc.retention_holds(ehr).await.expect("the holds")
    ));
    all
}

/// GDPR Art. 18(2): of a restricted EHR only storage is left, in the other repository too.
#[tokio::test]
async fn a_restricted_ehr_is_restricted_where_it_is_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    source
        .restrict_processing(ehr, None, "gdpr-18-1-b", Some("under review"))
        .await
        .expect("restricted");
    let before = answers(&source, ehr, &documents).await;
    assert!(before[0].contains("Restricted"), "{}", before[0]);
    let (_other, target) = moved(&source).await;
    assert_eq!(answers(&target, ehr, &documents).await, before);
    target.lift_restriction(ehr, None).await.expect("lifted");
    assert_eq!(answers(&target, ehr, &documents).await[0], "served");
}

/// A restriction on one document stays on that one, and one that was lifted stays in the
/// register (GDPR Art. 5(2)).
#[tokio::test]
async fn a_restricted_document_is_restricted_where_it_is_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    for document in documents {
        source
            .restrict_processing(ehr, Some(document), "gdpr-18-1-a", Some("contested"))
            .await
            .expect("restricted");
    }
    source
        .lift_restriction(ehr, Some(documents[1]))
        .await
        .expect("lifted");
    let before = answers(&source, ehr, &documents).await;
    let (_other, target) = moved(&source).await;
    assert_eq!(answers(&target, ehr, &documents).await, before);
}

/// Regulation (EU) 2025/327 Art. 3(3): the person waits for the explanation, and one who
/// was given it reads the result.
#[tokio::test]
async fn a_result_is_held_from_the_person_where_it_is_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    for document in documents {
        source
            .delay_person_access(ehr, document, None, Some("to discuss"))
            .await
            .expect("held");
    }
    source
        .release_person_access(ehr, documents[1])
        .await
        .expect("explained");
    let before = answers(&source, ehr, &documents).await;
    let (_other, target) = moved(&source).await;
    assert_eq!(answers(&target, ehr, &documents).await, before);
}

/// GDPR Art. 21(6): an objection keeps the record out of a query over the population and
/// out of an export, where it is loaded too.
#[tokio::test]
async fn an_objection_to_research_stands_where_it_is_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    source
        .set_research_objection(ehr, true, None)
        .await
        .expect("objected");
    let before = answers(&source, ehr, &documents).await;
    let (_other, target) = moved(&source).await;
    assert_eq!(answers(&target, ehr, &documents).await, before);
}

/// GDPR Art. 21(6): the ground that overrides an objection goes along with it.
#[tokio::test]
async fn an_overridden_objection_is_overridden_where_it_is_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    source
        .set_research_objection(ehr, true, None)
        .await
        .expect("objected");
    source
        .set_research_objection(ehr, true, Some("public health act, section 1"))
        .await
        .expect("overridden");
    let before = answers(&source, ehr, &documents).await;
    let (_other, target) = moved(&source).await;
    assert_eq!(answers(&target, ehr, &documents).await, before);
}

/// What a record is held from disposal by, and what its period runs from.
#[tokio::test]
async fn a_hold_on_disposal_stands_where_it_is_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    let hold = ("2026-03-01T00:00:00Z", "a claim before a court");
    source
        .put_retention_anchor(ehr, "NL", Some("2020-01-01T00:00:00Z"), Some(hold))
        .await
        .expect("anchored");
    source
        .set_retention_hold(documents[0], true)
        .await
        .expect("held");
    let before = answers(&source, ehr, &documents).await;
    let (_other, target) = moved(&source).await;
    assert_eq!(answers(&target, ehr, &documents).await, before);
}

/// The archive under `dir` as `change` leaves its manifest and its first record.
fn changed(dir: &str, change: impl FnOnce(&mut Value, &mut Value)) {
    let read = |name: &str| -> Value {
        let bytes = std::fs::read(Path::new(dir).join(name)).expect("the entry");
        serde_json::from_slice(&bytes).expect("its JSON")
    };
    let (mut manifest, mut segment) = (read("manifest.json"), read("segment-0000.json"));
    change(&mut manifest, &mut segment[0]);
    for (name, entry) in [("manifest.json", manifest), ("segment-0000.json", segment)] {
        std::fs::write(Path::new(dir).join(name), entry.to_string()).expect("the entry");
    }
}

/// An archive of one EHR under a restriction of processing.
async fn restricted_archive(source: &FerroEhrService) -> (String, EhrId, [VoId; 2]) {
    let (ehr, documents) = recorded(source).await;
    source
        .restrict_processing(ehr, None, "gdpr-18-1-a", None)
        .await
        .expect("restricted");
    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("the dump");
    (dir, ehr, documents)
}

/// An archive as v6.0.0-rc21 writes it cannot say that a record is restricted, so it is
/// refused before anything is stored, and an operator who loads it all the same is told of
/// how many EHRs nobody knows it.
#[tokio::test]
async fn an_archive_that_does_not_know_the_marks_loads_only_when_that_is_said() {
    let (_db, source) = holding().await;
    let (dir, ehr, _) = restricted_archive(&source).await;
    changed(&dir, |manifest, record| {
        manifest["archive_version"] = json!(3);
        manifest["segments"] = manifest["ehr_segments"].take();
        record.as_object_mut().expect("a record").remove("marks");
    });
    let (_other, target) = holding().await;
    let refused = target.load_ehrs(dir.clone()).await.expect_err("refused");
    assert!(refused.to_string().contains("--marks-unknown"), "{refused}");
    let missing = target.ehr_object(ehr, EhrObject::Status, None).await;
    assert!(missing.is_err(), "nothing was stored");
    let done = target.load_marks_unknown(&dir).await.expect("the load");
    assert_eq!((done.marks_unknown, done.reports.len()), (1, 0));
    let read = target.ehr_object(ehr, EhrObject::Status, None).await;
    assert_eq!(told(read), "served");
}

/// The flag is for an archive that cannot say it: one that lost the marks is damaged.
#[tokio::test]
async fn an_archive_that_lost_the_marks_of_a_record_is_refused() {
    let (_db, source) = holding().await;
    let (dir, ..) = restricted_archive(&source).await;
    changed(&dir, |_, record| {
        record.as_object_mut().expect("a record").remove("marks");
    });
    let (_other, target) = holding().await;
    let refused = target.load_marks_unknown(&dir).await.expect_err("refused");
    assert!(
        refused.to_string().contains("segment-0000.json"),
        "{refused}"
    );
}

/// A newer archive may hold what this server would leave out.
#[tokio::test]
async fn an_archive_of_a_newer_version_is_refused() {
    let (_db, source) = holding().await;
    let (dir, ..) = restricted_archive(&source).await;
    changed(&dir, |manifest, _| manifest["archive_version"] = json!(7));
    let (_other, target) = holding().await;
    let refused = target.load_ehrs(dir).await.expect_err("refused");
    assert!(
        refused.to_string().contains("archive_version 7"),
        "{refused}"
    );
}

/// A mark that would bind nothing here is no mark: the EHR is reported and not stored, and
/// the others are.
#[tokio::test]
async fn a_record_whose_mark_would_not_be_in_force_is_not_loaded() {
    let (_db, source) = holding().await;
    let (ehr, documents) = recorded(&source).await;
    let (other, _) = recorded(&source).await;
    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("the dump");
    changed(&dir, |_, record| {
        record["marks"]["kept"] = json!([
            {"vo_id": ehr.0, "held_at": "2026-01-01T00:00:00Z"}
        ]);
    });
    let (_other, target) = holding().await;
    let reports = target.load_ehrs(dir).await.expect("the load ends");
    let [report] = reports.as_slice() else {
        panic!("one report: {reports:?}");
    };
    assert!(!report.dump_status, "{report:?}");
    let error = report.error.as_deref().unwrap_or_default();
    assert!(error.contains("would not be in force"), "{error}");
    let stored = target.composition_revision_history(ehr, documents[0]).await;
    assert!(
        matches!(stored, Err(ServiceError::NotFound(_))),
        "nothing of it is stored"
    );
    let beside = target.ehr_object(other, EhrObject::Status, None).await;
    assert_eq!(told(beside), "served");
}

/// What a dump tells its operator: how many of its EHRs carry a mark in force.
#[tokio::test]
async fn a_dump_counts_the_records_under_a_mark() {
    let (_db, source) = holding().await;
    let (dir, ..) = restricted_archive(&source).await;
    std::fs::remove_dir_all(&dir).expect("the first archive goes");
    let (held, documents) = recorded(&source).await;
    source
        .delay_person_access(held, documents[0], None, Some("to discuss"))
        .await
        .expect("held");
    let (lifted, _) = recorded(&source).await;
    source
        .set_research_objection(lifted, true, None)
        .await
        .expect("objected");
    source
        .set_research_objection(lifted, false, None)
        .await
        .expect("withdrawn");
    let spec = ExportSpec::canonical_json(1024);
    let prepared = FerroEhrService::prepare_export(&dir, &spec).expect("the location");
    let done = source
        .run_export(prepared, &|_| {})
        .await
        .expect("the dump");
    let counted = Marked {
        restricted: 1,
        withheld: 1,
        objected: 0,
    };
    assert_eq!((done.progress.ehrs, done.marked), (3, counted));
    assert_eq!(done.erased_before, 0);
}

/// A party carries none of these marks: each names an object of an EHR.
#[tokio::test]
async fn no_mark_is_placed_on_a_party() {
    let (_db, source) = holding().await;
    let (ehr, _) = recorded(&source).await;
    let doctor = crate::access_eval_examples::person("Dr Nobody", &[]);
    let (party, _) = crate::policy_fixtures::create(&source, PartyKind::Person, &doctor)
        .await
        .expect("the person commits");
    let restricted = source
        .restrict_processing(ehr, Some(party), "gdpr-18-1-a", None)
        .await;
    assert!(
        matches!(restricted, Err(ServiceError::NotFound(_))),
        "{restricted:?}"
    );
    let kept = source.set_retention_hold(party, true).await;
    assert!(matches!(kept, Err(ServiceError::NotFound(_))), "{kept:?}");
}

/// An erased EHR that a replay after a restore held for a person, whose act is closed, is in
/// the dump as long as it stands: the dump says so, since the person was to be forgotten.
#[tokio::test]
async fn a_dump_says_that_it_holds_a_record_that_was_erased_before() {
    let (_db, pool, source) = repository().await;
    let (dir, ehr, _) = restricted_archive(&source).await;
    std::fs::remove_dir_all(&dir).expect("the first archive goes");
    sqlx::query(
        "INSERT INTO withdrawal (object_id, number, waits, held) VALUES ($1, 1, false, true)",
    )
    .bind(ehr.0)
    .execute(&pool)
    .await
    .expect("the closed act of a replay");
    let spec = ExportSpec::canonical_json(1024);
    let prepared = FerroEhrService::prepare_export(&dir, &spec).expect("the location");
    let done = source
        .run_export(prepared, &|_| {})
        .await
        .expect("the dump");
    assert_eq!((done.erased_before, done.marked.restricted), (1, 1));
}

/// The manifest as v6.0.0-rc15 to rc21 read it: a member it does not know passes, and each
/// member without a default has to be there. Copied from v6.0.0-rc21.
#[derive(Debug, serde::Deserialize)]
#[expect(dead_code, reason = "only whether it reads is asked")]
struct ManifestOfRc21 {
    format: String,
    archive_version: u32,
    read_from: Option<String>,
    read_until: Option<String>,
    segment_split_size_kb: i32,
    ehr_count: usize,
    segments: Vec<String>,
    blobs: Vec<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    demographic_commons: Option<String>,
    demographic_segments: Vec<String>,
}

/// A candidate that knows no marks would store a restricted record open to every reader, so
/// it must not read the archive at all.
#[tokio::test]
async fn a_candidate_that_knows_no_marks_cannot_read_the_archive() {
    let (_db, source) = holding().await;
    let (dir, ..) = restricted_archive(&source).await;
    let written = std::fs::read(Path::new(&dir).join("manifest.json")).expect("the manifest");
    let refused = serde_json::from_slice::<ManifestOfRc21>(&written).expect_err("refused");
    assert!(
        refused.to_string().contains("missing field `segments`"),
        "{refused}"
    );
}

/// A second load mends nothing on an EHR that is there, and says which mark it lacks.
#[tokio::test]
async fn a_load_over_an_open_record_names_the_marks_it_lacks() {
    let (_db, source) = holding().await;
    let (dir, ehr, _) = restricted_archive(&source).await;
    let (_other, target) = moved(&source).await;
    let there = |reports: &[DumpLoadFailReport]| {
        let [report] = reports else {
            panic!("one report: {reports:?}");
        };
        report.error.clone().unwrap_or_default()
    };
    let same = target.load_ehrs(dir.clone()).await.expect("the load ends");
    assert_eq!(there(&same), "an EHR with this id already exists");
    // One that was lifted here is known here, and is no mark that is lacking.
    target.lift_restriction(ehr, None).await.expect("lifted");
    let lifted = target.load_ehrs(dir.clone()).await.expect("the load ends");
    assert_eq!(there(&lifted), "an EHR with this id already exists");
    source
        .restrict_processing(ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("restricted once more");
    std::fs::remove_dir_all(&dir).expect("the first archive goes");
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("the dump");
    let lacks = there(&target.load_ehrs(dir).await.expect("the load ends"));
    assert!(
        lacks.contains("a restriction of processing on the EHR"),
        "{lacks}"
    );
}
