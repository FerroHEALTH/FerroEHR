// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end service tests for the ADMIN dump/load API against a real
//! `PostgreSQL` 18 (shared testkit harness).
//!
//! The operations are `export_ehrs` / `load_ehrs`, with the export spec
//! (`segment_split_size` kb) and the per-entity fail report. The acceptance
//! properties:
//!
//! 1. **Round-trip fidelity** — export N EHRs from a source repository, load the
//!    archive into a *fresh* database, and every EHR's content reads back
//!    byte-equal at the canonical JSON level (`EHR_STATUS` + directory), with the
//!    same version/row counts.
//! 2. **Duplicate-id failure path** — loading an EHR whose id already exists is
//!    recorded in a `DUMP_LOAD_FAIL_REPORT` (`dump_status = false`) and skipped,
//!    never a crash, and leaves the repository unchanged.
//! 3. **Promoted-column re-derivation** — the `ehr.subject_*` columns are a
//!    projection of `EHR_STATUS.subject` (RM ehr master04 §EHR Status), so the
//!    load re-derives them from the loaded status: a loaded EHR is found by the
//!    subject lookup (`operations/ehr_get_by_subject.yaml`) even when the
//!    archive's projection
//!    was stale, and a PARTIAL load carrying a subject this repository already
//!    holds is reported like a duplicate id, never silently duplicated
//!    (one EHR per subject).
//! 4. **Both export formats** — the
//!    `openehr_canonical_xml` archive externalizes each version payload as an
//!    `ORIGINAL_VERSION` document under the ITS-XML published `<version>` root
//!    (`its-xml-1.0.2-nsv1/ALL/Version.xsd`), and the round trip through
//!    storage-JSON → RM → canonical XML → RM → storage-JSON is byte-equal at
//!    the served-version level, in all three containers.

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::{ArchiveDefect, Malformed};
use ferroehr::error::unread::UnreadJson;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::version_update::WriteRequest;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;

use crate::admin_fixture::{
    archive_dir, count_for_ehr, repository, seed_full_ehr, truncate_to_half,
};
use crate::fixtures::status_for_subject;
use crate::fixtures::{attestation_by, commit_audit};
use crate::fixtures::{change_type, committer, composition, source_chain, uid, uv};
use crate::typed_body::typed;
use crate::whole_repository::WholeRepository as _;
use ferroehr::service::admin::types::{
    CompressionFormat, DumpLoadFailReport, ExportFormat, ExportSpec,
};

/// An `EXPORT_SPEC` in `logical_format`/`compression_format` whose
/// `segment_split_size` of one kilobyte forces several segment entries — the
/// segmenting path every container test wants exercised.
fn split_spec(
    logical_format: Option<ExportFormat>,
    compression_format: Option<CompressionFormat>,
) -> ExportSpec {
    ExportSpec {
        logical_format,
        compression_format,
        segment_split_size: 1,
    }
}

/// Assert that a dump/load operation reported no per-entity failure.
fn assert_clean(reports: &[DumpLoadFailReport], what: &str) {
    assert!(
        reports.is_empty(),
        "a clean {what} reports no failures, got {reports:?}"
    );
}

/// The per-EHR row counts across the versioned-object tables (used to prove the
/// load reproduced the same storage shape).
async fn counts(pool: &PgPool, ehr_id: Uuid) -> (i64, i64, i64, i64) {
    (
        count_for_ehr(
            pool,
            "SELECT count(*) FROM version WHERE ehr_id = $1",
            ehr_id,
        )
        .await,
        count_for_ehr(pool, "SELECT count(*) FROM node WHERE ehr_id = $1", ehr_id).await,
        count_for_ehr(
            pool,
            "SELECT count(*) FROM contribution WHERE ehr_id = $1",
            ehr_id,
        )
        .await,
        count_for_ehr(
            pool,
            "SELECT count(*) FROM item_tag WHERE ehr_id = $1",
            ehr_id,
        )
        .await,
    )
}

/// Read the current `EHR_STATUS` and directory `FOLDER` of `ehr_id` as canonical
/// JSON, serialized in storage (jsonb-normalized) key order — the byte-equal
/// comparison surface.
async fn canonical_snapshot(svc: &FerroEhrService, ehr_id: EhrId) -> (String, String) {
    let status = svc
        .ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("status read");
    let directory = svc
        .get_directory_at_time(ehr_id, None, None)
        .await
        .expect("directory read")
        .body;
    (
        serde_json::to_string(&status).expect("status json"),
        serde_json::to_string(&directory).expect("directory json"),
    )
}

#[tokio::test]
async fn export_then_load_into_fresh_db_round_trips_byte_equal() {
    let (_src_db, src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    // Seed two EHRs in the source repository.
    let ehr1 = seed_full_ehr(&source).await;
    let ehr2 = seed_full_ehr(&source).await;

    // Snapshot the source canonical content before export.
    let src1 = canonical_snapshot(&source, ehr1).await;
    let src2 = canonical_snapshot(&source, ehr2).await;
    let src_counts1 = counts(&src_pool, ehr1.into()).await;
    let src_counts2 = counts(&src_pool, ehr2.into()).await;

    // Export to a canonical-JSON archive (small segment size forces multiple
    // segment files, exercising the segmenting path).
    let dir = archive_dir();
    let export_reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("export");
    assert_clean(&export_reports, "export");
    // The archive exists on disk (manifest + at least one segment).
    assert!(
        std::path::Path::new(&dir).join("manifest.json").exists(),
        "manifest written"
    );

    // Load into the fresh target repository.
    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load into an empty repository");

    // Both EHRs read back byte-equal at the canonical JSON level.
    assert_eq!(
        canonical_snapshot(&target, ehr1).await,
        src1,
        "ehr1 content must round-trip byte-equal"
    );
    assert_eq!(
        canonical_snapshot(&target, ehr2).await,
        src2,
        "ehr2 content must round-trip byte-equal"
    );

    // And the storage shape (version/node/contribution/tag counts) matches.
    assert_eq!(counts(&dst_pool, ehr1.into()).await, src_counts1);
    assert_eq!(counts(&dst_pool, ehr2.into()).await, src_counts2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn load_duplicate_ehr_ids_is_reported_not_fatal() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let ehr1 = seed_full_ehr(&source).await;
    let ehr2 = seed_full_ehr(&source).await;

    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");

    // First load into the empty target: both EHRs land, no failures.
    let first = target.load_ehrs(dir.clone()).await.expect("first load");
    assert_clean(&first, "first load");
    let after_first = counts(&dst_pool, ehr1.into()).await;

    // Second load of the same archive: every EHR id now already exists, so each
    // is recorded in a DUMP_LOAD_FAIL_REPORT (dump_status = false) and skipped —
    // no crash, no duplicate rows.
    let second = target.load_ehrs(dir.clone()).await.expect("second load");
    assert_eq!(second.len(), 2, "both EHRs reported as duplicates");
    for report in &second {
        assert_eq!(report.entity_type, "EHR");
        assert!(
            !report.dump_status,
            "a duplicate load fails for that entity"
        );
        assert!(report.error.is_some(), "with an explanatory error");
    }
    let reported: std::collections::BTreeSet<String> =
        second.iter().map(|r| r.entity_id.clone()).collect();
    assert!(reported.contains(&ehr1.to_string()));
    assert!(reported.contains(&ehr2.to_string()));

    // The repository is unchanged by the failed re-load (idempotent skip).
    assert_eq!(
        counts(&dst_pool, ehr1.into()).await,
        after_first,
        "a duplicate re-load must not add or remove rows"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn load_promotes_the_subject_from_the_loaded_status() {
    // The promoted `ehr.subject_*` columns are only a projection of
    // `EHR_STATUS.subject` (RM ehr master04 §EHR Status), so the load re-derives
    // them from the loaded status instead of trusting the archived projection:
    // an archive whose projection is absent — the shape an EHR landed by a path
    // that never promoted has — still yields an EHR the subject lookup finds
    // (the EHR read by subject).
    let (_src_db, src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;

    let ehr = Box::pin(source.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject("patient-dump-1"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("source EHR for the subject");

    // Fixture: clear the promoted projection, leaving the subject only in the
    // EHR_STATUS content — what an EHR landed without promotion looks like.
    sqlx::query("UPDATE ehr SET subject_id = NULL, subject_namespace = NULL WHERE id = $1")
        .bind(Uuid::from(ehr))
        .execute(&src_pool)
        .await
        .expect("clear the promoted subject columns");
    assert!(
        crate::fixtures::subject_ehr_ids(&source, "patient-dump-1", "patients")
            .await
            .is_empty(),
        "fixture: the source no longer finds the EHR by subject"
    );

    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    let reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&reports, "load");

    let found = crate::fixtures::subject_ehr_ids(&target, "patient-dump-1", "patients").await;
    assert_eq!(
        found.len(),
        1,
        "the loaded EHR must be found by the subject its EHR_STATUS names"
    );
    assert_eq!(found[0], ehr.to_string());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn load_reports_an_ehr_whose_subject_the_repository_already_holds() {
    // A dump of a self-consistent repository cannot clash with itself, but a
    // PARTIAL load into a NON-EMPTY repository can: one EHR per subject (RM ehr
    // master04 §EHR Status). The clash is reported per record
    // (`DUMP_LOAD_FAIL_REPORT`, `dump_status = false`) and skipped exactly like
    // a duplicate EHR id — never fatal, never a silent duplicate — and the rest
    // of the archive still loads.
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;

    let clashing = Box::pin(source.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject("patient-dump-2"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("source EHR for the subject");
    let innocent = seed_full_ehr(&source).await;

    // The target already holds that subject under a DIFFERENT EHR.
    let owner = Box::pin(target.create_ehr_meta(WriteRequest::new(Some(typed(
        &status_for_subject("patient-dump-2"),
    )))))
    .await
    .map(|(id, _)| id)
    .expect("target EHR for the same subject");

    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    let reports = target.load_ehrs(dir.clone()).await.expect("load");

    assert_eq!(
        reports.len(),
        1,
        "only the subject clash fails, got {reports:?}"
    );
    assert_eq!(reports[0].entity_type, "EHR");
    assert_eq!(reports[0].entity_id, clashing.to_string());
    assert!(!reports[0].dump_status);
    let error = reports[0].error.as_deref().expect("an explanatory error");
    assert!(
        error.contains("patient-dump-2"),
        "the report must name the clashing subject, got: {error}"
    );

    // The clashing record was skipped whole; everything else loaded.
    assert!(
        !crate::fixtures::ehr_exists(&target, clashing).await,
        "a reported record must not be partially loaded"
    );
    assert!(
        crate::fixtures::ehr_exists(&target, innocent).await,
        "the rest of the archive still loads"
    );
    let found = crate::fixtures::subject_ehr_ids(&target, "patient-dump-2", "patients").await;
    assert_eq!(found.len(), 1, "the subject still resolves to its holder");
    assert_eq!(found[0], owner.to_string());

    let _ = std::fs::remove_dir_all(&dir);
}

/// Compression `zip`: the archive is one `archive.zip`
/// container carrying the identical entry set, and `load_ehrs` — which is
/// passed no format (`load_ehrs(file_sys_loc)`) —
/// detects and reads it, round-tripping byte-equal.
#[tokio::test]
async fn zip_compressed_export_round_trips_through_the_detected_container() {
    let (_src_db, src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let ehr = seed_full_ehr(&source).await;
    let src = canonical_snapshot(&source, ehr).await;
    let src_counts = counts(&src_pool, ehr.into()).await;

    let dir = archive_dir();
    let spec = split_spec(
        Some(ExportFormat::OpenehrCanonicalJson),
        Some(CompressionFormat::Zip),
    );
    let reports = source
        .export_ehrs(dir.clone(), spec)
        .await
        .expect("zip export");
    assert_clean(&reports, "export");

    // The packed container is the ONLY thing written — no loose manifest.
    let root = std::path::Path::new(&dir);
    assert!(root.join("archive.zip").is_file(), "archive.zip written");
    assert!(
        !root.join("manifest.json").exists(),
        "the packed form writes no loose manifest"
    );

    let load_reports = target.load_ehrs(dir.clone()).await.expect("zip load");
    assert_clean(&load_reports, "load into an empty repository");
    assert_eq!(
        canonical_snapshot(&target, ehr).await,
        src,
        "a zip round-trip must be byte-equal at the canonical JSON level"
    );
    assert_eq!(
        counts(&dst_pool, ehr.into()).await,
        src_counts,
        "the loaded target must hold the same row counts as the source"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Compression `7z` (owner-approved 2026-07-29,
/// `sevenz-rust2`): the archive is one `archive.7z` container carrying the
/// identical entry set, and the format-less `load_ehrs` detects and reads it,
/// round-tripping byte-equal — the exact mirror of the `zip` sibling above.
#[tokio::test]
async fn sevenz_compressed_export_round_trips_through_the_detected_container() {
    let (_src_db, src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let ehr = seed_full_ehr(&source).await;
    let src = canonical_snapshot(&source, ehr).await;
    let src_counts = counts(&src_pool, ehr.into()).await;

    let dir = archive_dir();
    let spec = split_spec(
        Some(ExportFormat::OpenehrCanonicalJson),
        Some(CompressionFormat::SevenZip),
    );
    let reports = source
        .export_ehrs(dir.clone(), spec)
        .await
        .expect("7z export");
    assert_clean(&reports, "export");

    // The packed container is the ONLY thing written — no loose manifest.
    let root = std::path::Path::new(&dir);
    assert!(root.join("archive.7z").is_file(), "archive.7z written");
    assert!(
        !root.join("manifest.json").exists(),
        "the packed form writes no loose manifest"
    );

    let load_reports = target.load_ehrs(dir.clone()).await.expect("7z load");
    assert_clean(&load_reports, "load into an empty repository");
    assert_eq!(
        canonical_snapshot(&target, ehr).await,
        src,
        "a 7z round-trip must be byte-equal at the canonical JSON level"
    );
    assert_eq!(
        counts(&dst_pool, ehr.into()).await,
        src_counts,
        "the loaded target must hold the same row counts as the source"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ── EXPORT_FORMAT.openehr_canonical_xml ──────────────────────────────────────
//
// The battery below covers the round trip for this member. The refusal branches
// are unrelated to the member set and keep their own tests — a value outside the
// enumeration never reaches this layer (the command line refuses it,
// `app/ferroehr-server/tests/it/operator_commands.rs`) and a non-positive `segment_split_size` is proved
// below.

/// Every versioned-object kind an EHR-scoped dump can carry, in one EHR:
/// `EHR_STATUS` (two versions), a directory `FOLDER`, a `COMPOSITION` with two
/// versions, and a second `COMPOSITION` that is logically DELETED (a version
/// with no content at all — RM common master06 §Logical Deletion), plus an
/// item tag. Every version is server-signed by the default service config, so
/// the round trip also proves the payload survives the XML transit unchanged:
/// the served signature is a digest over the version's own canonical form.
async fn seed_mixed_kind_ehr(svc: &FerroEhrService) -> (EhrId, Vec<String>) {
    let ehr = crate::fixtures::create_ehr(svc).await;

    let mut status = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("status get");
    let status_ovid = uid(&status).to_owned();
    let status_vo = status_ovid.split("::").next().unwrap().to_owned();
    status.as_object_mut().expect("status obj").remove("uid");
    svc.target_tags_replace(
        ehr,
        crate::fixtures::at(status_vo),
        "EHR_STATUS",
        vec![crate::item_tag_fixture::ehr_tag(
            "priority",
            Some("high"),
            None,
        )],
        None,
    )
    .await
    .expect("tag");

    svc.create_directory(
        ehr,
        uv(
            &json!({ "_type": "FOLDER", "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1", "archetype_details": { "_type": "ARCHETYPED", "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" }, "rm_version": "1.1.0" }, "name": { "_type": "DV_TEXT", "value": "root" } }),
            "249",
            None,
        ),
    )
    .await
    .expect("directory");

    let created = svc
        .create_composition(ehr, uv(&composition("encounter v1"), "249", None))
        .await
        .expect("create_composition")
        .version_uid();
    let vo: ferroehr::ids::VoId = created.split("::").next().unwrap().parse().expect("vo id");
    let updated = svc
        .update_composition(
            ehr,
            vo,
            uv(&composition("encounter v2"), "251", Some(&created)),
        )
        .await
        .expect("update_composition")
        .version_uid();

    // A second COMPOSITION, logically deleted: the deleted version stores no
    // node rows, so the archive must carry it with NO payload document.
    let doomed = svc
        .create_composition(ehr, uv(&composition("to be deleted"), "249", None))
        .await
        .expect("create_composition")
        .version_uid();
    let deleted = svc
        .delete_composition(
            ehr,
            &doomed.parse().expect("ovid"),
            WriteRequest::new(()),
            &Unscoped,
        )
        .await
        .expect("delete_composition")
        .version_uid();

    // The EHR_STATUS' second version lands LAST: it deactivates the EHR
    // (`is_modifiable = false`, RM ehr master04 §EHR Active Status), which
    // forbids every content write above.
    status["is_modifiable"] = json!(false);
    Box::pin(svc.replace_ehr_status(ehr, uv(&status, "251", Some(&status_ovid))))
        .await
        .map(|m| m.uid)
        .expect("status update");

    (ehr, vec![created, updated, doomed, deleted])
}

/// The full comparison surface of a mixed-kind EHR: the current `EHR_STATUS`
/// and directory (the shared [`canonical_snapshot`]) plus the complete served
/// `ORIGINAL_VERSION` of every COMPOSITION version — envelope, provenance,
/// signature and data.
async fn mixed_snapshot(svc: &FerroEhrService, ehr: EhrId, ovids: &[String]) -> Vec<String> {
    let (status, directory) = canonical_snapshot(svc, ehr).await;
    let mut out = vec![status, directory];
    for ovid in ovids {
        let ov = svc
            .composition_version_envelope(ehr, ovid.parse().expect("ovid"))
            .await
            .expect("composition ORIGINAL_VERSION")
            .body;
        out.push(serde_json::to_string(&ov).expect("version json"));
    }
    out
}

/// Export/load one mixed-kind EHR as `openehr_canonical_xml` in `compression`
/// and assert the whole served surface is byte-equal afterwards.
async fn assert_xml_round_trip(compression: Option<CompressionFormat>, container: &str) {
    let (_src_db, src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let (ehr, ovids) = seed_mixed_kind_ehr(&source).await;
    let src = mixed_snapshot(&source, ehr, &ovids).await;
    let src_counts = counts(&src_pool, ehr.into()).await;

    let dir = archive_dir();
    // The externalized version documents are per-document and never split.
    let spec = split_spec(Some(ExportFormat::OpenehrCanonicalXml), compression);
    let reports = source
        .export_ehrs(dir.clone(), spec)
        .await
        .expect("canonical-XML export");
    assert_clean(&reports, "export");

    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load into an empty repository");

    assert_eq!(
        mixed_snapshot(&target, ehr, &ovids).await,
        src,
        "a canonical-XML round trip in the {container} container must be byte-equal at the \
         served-version level"
    );
    assert_eq!(
        counts(&dst_pool, ehr.into()).await,
        src_counts,
        "the loaded target must hold the same row counts as the source"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// `EXPORT_FORMAT.openehr_canonical_xml`, loose entries: storage-JSON → RM →
/// canonical XML → RM → storage-JSON is lossless over every versioned-object
/// kind an EHR owns.
#[tokio::test]
async fn canonical_xml_export_round_trips_byte_equal_over_a_mixed_kind_ehr() {
    Box::pin(assert_xml_round_trip(None, "loose")).await;
}

/// The logical format and the container are independent axes: the identical
/// entry set travels in `archive.zip`.
#[tokio::test]
async fn canonical_xml_export_round_trips_through_the_zip_container() {
    Box::pin(assert_xml_round_trip(Some(CompressionFormat::Zip), "zip")).await;
}

/// …and in `archive.7z`.
#[tokio::test]
async fn canonical_xml_export_round_trips_through_the_sevenz_container() {
    Box::pin(assert_xml_round_trip(
        Some(CompressionFormat::SevenZip),
        "7z",
    ))
    .await;
}

/// The archive's SHAPE, not just its round trip: the manifest records the
/// requested `EXPORT_FORMAT` member; every live version's payload is an
/// `ORIGINAL_VERSION` document under the ITS-XML published `<version>` root
/// (`its-xml-1.0.2-nsv1/ALL/Version.xsd` declares `<xs:element name="version"
/// type="VERSION"/>` over an ABSTRACT `VERSION`, so the instance must name its
/// concrete type with `xsi:type`); the skeleton carries no inline body; and a
/// logically-deleted version gets no document at all.
#[tokio::test]
async fn the_canonical_xml_archive_holds_original_version_documents_under_the_published_root() {
    let (_db, _pool, source) = repository().await;
    let (_ehr, ovids) = seed_mixed_kind_ehr(&source).await;

    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_xml(1024))
        .await
        .expect("canonical-XML export");
    let root = std::path::Path::new(&dir);

    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("manifest.json")).expect("manifest"),
    )
    .expect("manifest json");
    assert_eq!(
        manifest["format"], "openehr_canonical_xml",
        "the manifest records the EXPORT_FORMAT member the export was written in"
    );

    // Every COMPOSITION version but the deleted one has a document; the
    // deleted one has none.
    let deleted = ovids.last().expect("the deleted version uid");
    for ovid in &ovids {
        let entry = root.join("versions").join(format!("{ovid}.xml"));
        if ovid == deleted {
            assert!(
                !entry.exists(),
                "a logically-deleted version stores no content, so it gets no document"
            );
            continue;
        }
        let xml = std::fs::read_to_string(&entry)
            .unwrap_or_else(|e| panic!("version document {}: {e}", entry.display()));
        assert!(xml.starts_with("<version "), "published root, got:\n{xml}");
        assert!(
            xml.contains(r#"xsi:type="ORIGINAL_VERSION""#),
            "the abstract VERSION root must name its concrete subtype, got:\n{xml}"
        );
        assert!(
            xml.contains(r#"xmlns="http://schemas.openehr.org/v1""#),
            "the archive always writes the released-STABLE nsv1 lineage, got:\n{xml}"
        );
        assert!(
            xml.contains("<commit_audit") && xml.contains("<uid"),
            "a complete ORIGINAL_VERSION envelope, got:\n{xml}"
        );
    }

    // The skeleton references the documents and inlines no payload.
    let segment = std::fs::read_to_string(root.join("segment-0000.json")).expect("segment");
    assert!(
        segment.contains("\"body_entry\":\"versions/"),
        "the skeleton references the externalized payloads"
    );
    assert!(
        !segment.contains("\"body\":"),
        "an openehr_canonical_xml skeleton carries no inline body"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A corrupt version document is a PER-RECORD failure, not an operation
/// failure: the EHR it belongs to is reported in a fail report and skipped
/// whole — nothing of it committed — while the rest of the archive still
/// loads. That is the same per-entity shape as a duplicate EHR id, which is
/// what a payload belonging to
/// exactly one EHR warrants; a mangled MANIFEST or SEGMENT stays a
/// whole-operation refusal, because neither belongs to one entity.
#[tokio::test]
async fn a_corrupt_version_document_reports_that_record_and_commits_nothing() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let (spoiled, ovids) = seed_mixed_kind_ehr(&source).await;
    let intact = seed_full_ehr(&source).await;

    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_xml(1024))
        .await
        .expect("canonical-XML export");

    // Truncate ONE document mid-element: readable bytes, unparseable XML. It
    // belongs to a known EHR, so the report is checked by identity.
    let victim = std::path::Path::new(&dir)
        .join("versions")
        .join(format!("{}.xml", ovids.first().expect("a version uid")));
    truncate_to_half(&victim);

    let reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_eq!(
        reports.len(),
        1,
        "only the record owning the corrupt document fails, got {reports:?}"
    );
    assert_eq!(reports[0].entity_type, "EHR");
    assert_eq!(reports[0].entity_id, spoiled.to_string());
    assert!(!reports[0].dump_status);
    assert!(
        reports[0]
            .error
            .as_deref()
            .expect("an explanatory error")
            .contains("versions/"),
        "the report must name the unreadable entry, got {:?}",
        reports[0].error
    );

    assert!(
        !ehr_row_exists(&dst_pool, spoiled.into()).await,
        "a reported record must not be partially loaded"
    );
    assert!(
        crate::fixtures::ehr_exists(&target, intact).await,
        "the rest of the archive still loads"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// `segment_split_size` is a mandatory integer in kb; a non-positive size
/// names no segment size at all and
/// is a `precondition_violation`, distinct from the unrealized-member branch.
#[tokio::test]
async fn non_positive_segment_split_size_is_a_precondition_violation() {
    let (_db, _pool, service) = repository().await;

    let dir = archive_dir();
    let err = service
        .export_ehrs(
            dir.clone(),
            ExportSpec {
                logical_format: None,
                compression_format: None,
                segment_split_size: 0,
            },
        )
        .await
        .expect_err("a non-positive split size is refused");
    assert!(matches!(&err, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An export into a location that holds an archive is refused, whichever
/// containers the two take, and the archive there still loads.
#[tokio::test]
async fn an_export_never_writes_over_an_archive() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;
    let (dir, _ehr) = exported(&source).await;
    let before = manifest_of(&dir);

    for compression in [
        None,
        Some(CompressionFormat::Zip),
        Some(CompressionFormat::SevenZip),
    ] {
        let err = source
            .export_ehrs(
                dir.clone(),
                split_spec(Some(ExportFormat::OpenehrCanonicalJson), compression),
            )
            .await
            .expect_err("the location holds an archive");
        assert!(
            matches!(&err, ServiceError::Conflict(_)),
            "{compression:?}: {err:?}"
        );
    }

    assert_eq!(manifest_of(&dir), before, "the archive is left as it is");
    let reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&reports, "load of the archive that was there");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A second dump into a location, and a second load of an archive, are refused
/// while the first runs, and go on once it ended.
#[tokio::test]
async fn one_location_takes_one_dump_and_one_load_at_a_time() {
    let (_db, _pool, service) = repository().await;
    let _ehr = seed_full_ehr(&service).await;
    let dir = archive_dir();
    let spec = ExportSpec::canonical_json(1024);

    let first = FerroEhrService::prepare_export(&dir, &spec).expect("the first dump");
    let err = FerroEhrService::prepare_export(&dir, &spec).expect_err("the first still runs");
    assert!(matches!(&err, ServiceError::Conflict(_)), "{err:?}");
    drop(first);
    let next = FerroEhrService::prepare_export(&dir, &spec).expect("the first ended");
    service
        .run_export(next, &|_| {})
        .await
        .expect("the next dump");
    assert!(
        !std::path::Path::new(&dir).join(".dump.lock").exists(),
        "a finished dump leaves the archive alone at its location"
    );

    let first = FerroEhrService::prepare_load(&dir).expect("the first load");
    let err = FerroEhrService::prepare_load(&dir).expect_err("the first still runs");
    assert!(matches!(&err, ServiceError::Conflict(_)), "{err:?}");
    drop(first);
    let reports = service.load_ehrs(dir.clone()).await.expect("the next load");
    assert_eq!(reports.len(), 1, "the EHR is there already: {reports:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The manifest says when the reading of the repository began and ended.
#[tokio::test]
async fn the_manifest_says_between_which_moments_the_repository_was_read() {
    let (_db, pool, service) = repository().await;
    let before = crate::fixtures::db_now(&pool).await;
    let (dir, _ehr) = exported(&service).await;
    let after = crate::fixtures::db_now(&pool).await;
    let manifest = manifest_of(&dir);
    let moment = |member: &str| -> jiff::Timestamp {
        manifest[member]
            .as_str()
            .and_then(|text| text.parse().ok())
            .unwrap_or_else(|| panic!("{member} is no instant: {manifest}"))
    };
    let (from, until) = (moment("read_from"), moment("read_until"));
    assert!(
        before <= from && from <= until && until <= after,
        "{before} {from} {until} {after}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// An EHR that names a party neither the archive nor the repository holds, as
/// one removed while the dump ran, loads and is reported with that party.
#[tokio::test]
async fn a_loaded_ehr_that_names_a_missing_party_is_reported() {
    let (_src_db, _src_pool, source) = repository().await;
    let party = crate::fixtures::create_party(&source, wave_uv(&wave_person("Wava")))
        .await
        .expect("create_party");
    let ehr = crate::fixtures::create_ehr_for_party(&source, party).await;
    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");

    let (_whole_db, _whole_pool, whole) = repository().await;
    let reports = whole.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&reports, "load of an archive that holds the party");

    let mut manifest = manifest_of(&dir);
    manifest["demographic_segments"] = json!([]);
    manifest["demographic_commons"] = Value::Null;
    std::fs::write(
        std::path::Path::new(&dir).join("manifest.json"),
        manifest.to_string(),
    )
    .expect("leave the parties out");
    let (_db, _pool, without) = repository().await;
    let reports = without.load_ehrs(dir.clone()).await.expect("load");
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].entity_id, ehr.to_string());
    assert!(reports[0].dump_status, "the EHR is loaded: {reports:?}");
    let said = reports[0].error.as_deref().unwrap_or_default();
    assert!(said.contains(&party.to_string()), "{said}");
    assert!(crate::fixtures::ehr_exists(&without, ehr).await);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An export that stops part way leaves no archive a load would open, and the
/// location takes the next export.
#[tokio::test]
async fn an_export_that_stops_part_way_leaves_no_archive() {
    let (_db, _pool, service) = repository().await;
    let _ehr = seed_full_ehr(&service).await;
    let dir = archive_dir();
    let root = std::path::Path::new(&dir);
    // A directory in the place of the first segment stops the export there.
    let blocked = root.join("segment-0000.json");
    std::fs::create_dir_all(&blocked).expect("block the segment");

    let spec = ExportSpec::canonical_json(1024);
    let err = service
        .export_ehrs(dir.clone(), spec)
        .await
        .expect_err("the segment cannot be written");
    assert!(matches!(&err, ServiceError::Fault(_)), "{err:?}");
    let err = service
        .load_ehrs(dir.clone())
        .await
        .expect_err("no archive is there");
    assert!(matches!(&err, ServiceError::Fault(_)), "{err:?}");

    std::fs::remove_dir(&blocked).expect("clear the segment");
    let reports = service
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("the next export");
    assert_clean(&reports, "export");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `load_ehrs` against a location holding neither container is
/// `file_not_writable`, never a panic or a silent empty load.
#[tokio::test]
async fn load_from_a_location_with_no_archive_is_file_not_writable() {
    let (_db, _pool, service) = repository().await;

    let dir = archive_dir();
    let err = service
        .load_ehrs(dir.clone())
        .await
        .expect_err("no archive at the location");
    assert!(matches!(&err, ServiceError::Fault(_)));
    // The SERVER FILESYSTEM PATH never reaches the body: it is deployment
    // layout, and the caller supplied only the configured location name. The
    // path + the OS diagnostic ride the trace record instead.
    assert!(
        !err.message().contains(&dir),
        "the configured server path must not reach the wire body, got {err:?}"
    );
    assert!(
        !err.message().contains('/'),
        "no filesystem path fragment reaches the wire body, got {err:?}"
    );
}

/// Whether the target repository holds an EHR row — the no-partial-write proof
/// the corrupt-archive loads below assert.
async fn ehr_row_exists(pool: &PgPool, ehr_id: Uuid) -> bool {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ehr WHERE id = $1)")
        .bind(ehr_id)
        .fetch_one(pool)
        .await
        .expect("ehr probe")
}

/// The [`ArchiveDefect`] a malformed-archive `400` names.
fn archive_defect(err: &ServiceError) -> &ArchiveDefect {
    match err {
        ServiceError::BadRequest(refusal) => match &refusal.kind {
            Malformed::Archive(defect) => defect,
            Malformed::Precondition => {
                panic!("an archive refusal, got {err:?}")
            }
        },
        other => panic!("a malformed archive is a 400 refusal, got {other:?}"),
    }
}

/// The entry an [`ArchiveDefect::Entry`] names.
fn refused_entry(err: &ServiceError) -> &str {
    match archive_defect(err) {
        ArchiveDefect::Entry(entry) => entry,
        other @ ArchiveDefect::Format(_) => panic!("an entry refusal, got {other:?}"),
    }
}

/// Whether the source chain of `err`'s refusal carries a `T`.
fn caused_by<T: std::error::Error + 'static>(err: &ServiceError) -> bool {
    let ServiceError::BadRequest(refusal) = err else {
        return false;
    };
    let mut current = std::error::Error::source(refusal);
    while let Some(cause) = current {
        if cause.downcast_ref::<T>().is_some() {
            return true;
        }
        current = cause.source();
    }
    false
}

/// A canonical-JSON export of one EHR under a fresh location, returning the
/// location and the EHR.
async fn exported(source: &FerroEhrService) -> (String, EhrId) {
    let ehr = seed_full_ehr(source).await;
    let dir = archive_dir();
    let reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert_eq!(
        reports,
        Vec::<DumpLoadFailReport>::new(),
        "a clean export reports no failures"
    );
    (dir, ehr)
}

/// The manifest of the loose archive under `dir`, as JSON.
fn manifest_of(dir: &str) -> Value {
    let bytes = std::fs::read(std::path::Path::new(dir).join("manifest.json")).expect("manifest");
    serde_json::from_slice(&bytes).expect("manifest json")
}

/// The archive is the caller's input: a `manifest.json` that will not parse as
/// this format is a `400` naming the entry, never a `500` blaming the server,
/// and never a partial load.
#[tokio::test]
async fn load_from_an_archive_with_a_mangled_manifest_is_a_bad_request() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let (dir, ehr) = exported(&source).await;

    // Truncate the manifest mid-object: readable bytes, unparseable JSON.
    let manifest = std::path::Path::new(&dir).join("manifest.json");
    truncate_to_half(&manifest);

    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("a mangled manifest is refused");
    assert_eq!(refused_entry(&err), "manifest.json");
    assert!(
        caused_by::<UnreadJson>(&err),
        "the parse failure rides the chain as its typed cause, got {err:?}"
    );
    // The body names the entry and nothing else: no server path, no serde
    // offsets or field names.
    assert!(err.message().contains("manifest.json"), "got {err:?}");
    assert!(!err.message().contains(&dir), "got {err:?}");
    assert!(
        !err.message().contains("column") && !err.message().contains("line "),
        "the serde diagnostic must not reach the wire body, got {err:?}"
    );
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A segment the manifest lists but the archive does not hold is the caller's
/// incomplete archive: a `400` naming that segment.
#[tokio::test]
async fn load_from_an_archive_missing_a_listed_segment_is_a_bad_request() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let (dir, ehr) = exported(&source).await;

    let manifest = manifest_of(&dir);
    let segment = manifest["ehr_segments"][0]
        .as_str()
        .expect("a listed segment")
        .to_owned();
    std::fs::remove_file(std::path::Path::new(&dir).join(&segment)).expect("drop the segment");

    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("a missing segment is refused");
    assert_eq!(refused_entry(&err), segment);
    assert!(!err.message().contains(&dir), "got {err:?}");
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A manifest whose `format` names no `EXPORT_FORMAT` member is a `400`
/// carrying the declared format.
#[tokio::test]
async fn load_from_an_archive_declaring_an_unknown_format_is_a_bad_request() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let (dir, ehr) = exported(&source).await;

    let mut manifest = manifest_of(&dir);
    manifest["format"] = json!("openehr_flat_json");
    std::fs::write(
        std::path::Path::new(&dir).join("manifest.json"),
        serde_json::to_vec(&manifest).expect("manifest bytes"),
    )
    .expect("rewrite the manifest");

    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("an unknown format is refused");
    assert_eq!(
        archive_defect(&err),
        &ArchiveDefect::Format("openehr_flat_json".to_owned()),
        "the refusal carries the declared format"
    );
    assert!(err.message().contains("openehr_flat_json"), "got {err:?}");
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The archive under `dir` with the first record of `segment` as `change`
/// leaves it.
fn with_first_record(dir: &str, segment: &str, change: impl FnOnce(&mut Value)) {
    let path = std::path::Path::new(dir).join(segment);
    let mut records: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("the segment")).expect("its records");
    change(&mut records[0]);
    std::fs::write(&path, records.to_string()).expect("write the segment");
}

/// A record that lost one of the members a dump writes, or the content of a
/// version, is a `400` that names its segment, and nothing is loaded.
#[tokio::test]
async fn a_record_without_one_of_its_members_is_a_bad_request() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let ehr = seed_full_ehr(&source).await;
    crate::fixtures::create_party(&source, wave_uv(&wave_person("Wava")))
        .await
        .expect("create_party");
    let dir = archive_dir();
    source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");

    for segment in ["segment-0000.json", "demographic-0000.json"] {
        let path = std::path::Path::new(&dir).join(segment);
        let whole = std::fs::read(&path).expect("the segment");
        let records: Value = serde_json::from_slice(&whole).expect("its records");
        let members: Vec<String> = records[0]
            .as_object()
            .expect("a record")
            .keys()
            .cloned()
            .collect();
        let of_a_row = [
            ("versions", "body"),
            ("versions", "signature"),
            ("audits", "attestation"),
        ];
        let lost = members
            .iter()
            .map(|member| (member.as_str(), None))
            .chain(of_a_row.iter().map(|(rows, member)| (*rows, Some(*member))));
        for (member, of_row) in lost {
            with_first_record(&dir, segment, |record| {
                let holder = match of_row {
                    Some(_) => &mut record[member][0],
                    None => record,
                };
                let removed = holder
                    .as_object_mut()
                    .and_then(|object| object.remove(of_row.unwrap_or(member)));
                assert!(removed.is_some(), "{segment} {member} {of_row:?}");
            });
            let err = target
                .load_ehrs(dir.clone())
                .await
                .expect_err("a damaged record is refused");
            assert_eq!(refused_entry(&err), segment, "{member} {of_row:?}");
            std::fs::write(&path, &whole).expect("mend the segment");
        }
    }
    assert!(!ehr_row_exists(&dst_pool, ehr.into()).await);

    // The archive of 6.0.0-rc15 has every one of those members but the marks, and no moments.
    with_first_record(&dir, "segment-0000.json", |record| {
        record.as_object_mut().expect("a record").remove("marks");
    });
    let mut manifest = manifest_of(&dir);
    manifest["archive_version"] = json!(3);
    manifest["segments"] = manifest["ehr_segments"].take();
    for member in ["read_from", "read_until"] {
        manifest.as_object_mut().expect("an object").remove(member);
    }
    std::fs::write(
        std::path::Path::new(&dir).join("manifest.json"),
        manifest.to_string(),
    )
    .expect("write the manifest");
    let done = target.load_marks_unknown(&dir).await.expect("load");
    assert_clean(&done.reports, "load of an archive as rc15 writes it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A segment the server's filesystem refuses to read is the server's fault:
/// still the `500` `file_not_writable`, with curated text and no path.
#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_segment_file_stays_a_server_fault() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;
    let (dir, _ehr) = exported(&source).await;

    let manifest = manifest_of(&dir);
    let segment = std::path::Path::new(&dir).join(
        manifest["ehr_segments"][0]
            .as_str()
            .expect("a listed segment"),
    );
    std::fs::set_permissions(&segment, std::fs::Permissions::from_mode(0o000))
        .expect("make the segment unreadable");
    if std::fs::read(&segment).is_ok() {
        // A superuser reads through the mode bits, so there is no fault to observe.
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("an unreadable segment is refused");
    assert!(matches!(&err, ServiceError::Fault(_)), "got {err:?}");
    assert!(!err.message().contains(&dir), "got {err:?}");

    std::fs::set_permissions(&segment, std::fs::Permissions::from_mode(0o644))
        .expect("restore the mode");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The packed half: a TRUNCATED `archive.zip` cannot be opened as a container,
/// a `400` naming the container entry with nothing loaded.
#[tokio::test]
async fn load_from_a_truncated_container_is_a_bad_request() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let ehr = seed_full_ehr(&source).await;
    let dir = archive_dir();
    let spec = split_spec(
        Some(ExportFormat::OpenehrCanonicalJson),
        Some(CompressionFormat::Zip),
    );
    // The export step has failed once under parallel suite load with the
    // curated internal-database message (#3250); the chain names the cause.
    let reports = source
        .export_ehrs(dir.clone(), spec)
        .await
        .unwrap_or_else(|e| panic!("export: {}", source_chain(&e)));
    assert_eq!(reports, Vec::<DumpLoadFailReport>::new());

    // Drop the ZIP central directory (the trailing bytes): the file still
    // exists, so detection picks it, but it is no longer an archive.
    let container = std::path::Path::new(&dir).join("archive.zip");
    truncate_to_half(&container);

    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("a truncated container is refused");
    assert_eq!(refused_entry(&err), "archive.zip");
    assert!(
        !err.message().contains(&dir),
        "the server path must not reach the wire body, got {err:?}"
    );
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The admin archive is lossless for an `IMPORTED_VERSION` too: a row committed by
/// an EHR-Extract import carries TWO acts — the local one on the wrapper and
/// the source system's inside the wrapped `ORIGINAL_VERSION` (RM common
/// master06 §Committal and Audits) — and a dump/load round trip must reproduce
/// both. Regression for #1679: before the wrapper existed there was only one
/// act to carry, so the archive had nothing to lose.
#[tokio::test]
async fn an_imported_version_round_trips_through_the_archive() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_mid_db, _mid_pool, middle) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;

    // Source → extract → import: the middle repository now holds imported rows.
    let ehr = seed_full_ehr(&source).await;
    let extract = {
        let exported = source
            .export_ehr(ehr, &Unscoped)
            .await
            .expect("export_ehrs");
        openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&exported)
            .expect("EXTRACT")
    };
    middle
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("import_ehr");

    // Middle → archive → target.
    let dir = archive_dir();
    let export_reports = middle
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert_clean(&export_reports, "export");
    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load into an empty repository");

    // The loaded copy serves the same IMPORTED_VERSION the middle repository
    // does — wrapper act and wrapped original alike.
    let status_vo = middle
        .versioned_ehr_object(ehr, EhrObject::Status)
        .await
        .expect("VERSIONED_EHR_STATUS");
    let vo_id: ferroehr::ids::VoId = uid(&openehr_its::json::to_canonical_value(&status_vo.body))
        .parse()
        .expect("container uid");
    let version = middle
        .ehr_object_revision_history(ehr, EhrObject::Status)
        .await
        .map(|r| r.body)
        .expect("REVISION_HISTORY")["items"][0]["version_id"]["value"]
        .as_str()
        .expect("version id")
        .rsplit("::")
        .next()
        .expect("version_tree_id")
        .to_owned();

    let before = middle
        .ehr_object_version_envelope(ehr, EhrObject::Status, vo_id, &version)
        .await
        .expect("pre-dump version")
        .body;
    let after = target
        .ehr_object_version_envelope(ehr, EhrObject::Status, vo_id, &version)
        .await
        .expect("post-load version")
        .body;
    assert_eq!(before["_type"], json!("IMPORTED_VERSION"));
    assert_eq!(
        after, before,
        "the archive must reproduce the IMPORTED_VERSION wrapper AND its wrapped original"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// An imported version whose own commit audit names no instant is refused, and
/// nothing of its EHR is loaded.
///
/// `PostgreSQL` reads `-infinity` as a time, and a version stored with it would be
/// in no answer at an instant.
#[tokio::test]
async fn an_imported_version_committed_at_no_instant_is_refused() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_mid_db, _mid_pool, middle) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let ehr = seed_full_ehr(&source).await;
    let exported = source
        .export_ehr(ehr, &Unscoped)
        .await
        .expect("export_ehrs");
    let extract =
        openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&exported)
            .expect("EXTRACT");
    middle
        .import_ehr(None, extract, &Unscoped)
        .await
        .expect("import_ehr");
    let dir = archive_dir();
    let reports = middle
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert_clean(&reports, "export");

    let manifest = manifest_of(&dir);
    let segment = manifest["ehr_segments"][0].as_str().expect("a segment");
    with_first_record(&dir, segment, |record| {
        let imported = record["versions"]
            .as_array()
            .expect("the versions")
            .iter()
            .find(|version| version["wrapped_original"].is_object())
            .expect("an imported version")["commit_audit_id"]
            .clone();
        let audit = record["audits"]
            .as_array_mut()
            .expect("the audits")
            .iter_mut()
            .find(|audit| audit["id"] == imported)
            .expect("its audit");
        audit["time_committed"] = json!("-infinity");
    });

    target
        .load_ehrs(dir.clone())
        .await
        .expect_err("a commit time that is no instant is refused");
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// #1685: the archive carries the `vo_attestation` rows, so a restored version
/// keeps BOTH attestation classes — one committed WITH the version
/// (`UPDATE_VERSION.attestations`, inside the signed canonical form — RM
/// common master06 §Attestation "Signing content at committal" / §Digital
/// Signature) and one attached afterwards by a `666|attestation|`-only
/// CONTRIBUTION — and a strict `verify_on_read` of the restored version
/// passes, which it cannot if the at-committal attestation was dropped.
/// The at-committal CONTRIBUTION fixture of
/// [`attestations_round_trip_and_the_restored_signature_verifies`]: one
/// COMPOSITION version carrying an `UPDATE_ATTESTATION`.
fn attested_contribution() -> Value {
    json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": commit_audit("249", "creation", "author"),
            "lifecycle_state": change_type("532", "complete"),
            "data": composition("attested encounter"),
            "attestations": [{
                "_type": "UPDATE_ATTESTATION",
                "change_type": change_type("666", "attestation"),
                "committer": committer("attesting clinician"),
                "reason": { "_type": "DV_TEXT", "value": "witnessed" },
                "is_pending": false,
                "proof": "proof-bytes"
            }]
        }],
        "audit": commit_audit("251", "modification", "author")
    })
}

/// The 666-only after-committal CONTRIBUTION attesting `ovid` — fixture of the
/// same test.
fn later_attest_contribution(ovid: &str) -> Value {
    json!({
        "versions": [{
            "preceding_version_uid": { "value": ovid },
            "lifecycle_state": change_type("532", "complete"),
            "commit_audit": commit_audit("666", "attestation", "senior reviewer"),
            "attestations": [attestation_by("senior reviewer", "authorised", false)]
        }],
        "audit": commit_audit("666", "attestation", "senior reviewer")
    })
}

#[tokio::test]
async fn attestations_round_trip_and_the_restored_signature_verifies() {
    use ferroehr::versioning::signature::config::{Mode, SigningConfig, VerifyOnRead};
    use ferroehr::versioning::signature::signer::Signer;
    use std::sync::Arc;

    let config = SigningConfig {
        enabled: true,
        mode: Mode::Digest,
        key_file: None,
        key_passphrase: None,
        key_passphrase_file: None,
        retired_key_files: Vec::new(),
        verify_on_read: Some(VerifyOnRead::Strict),
    };
    let (_src_db, src_pool, source) = repository().await;
    let source = source.with_signer(Arc::new(Signer::from_config(&config).expect("signer")));
    let (_dst_db, dst_pool, target) = repository().await;
    let target = target.with_signer(Arc::new(Signer::from_config(&config).expect("signer")));

    let ehr_id = crate::fixtures::create_ehr(&source).await;
    let contribution = attested_contribution();

    let created = source
        .create_ehr_contribution(ehr_id, contribution)
        .await
        .expect("contribution with an at-committal attestation");
    let ovid = created.body["versions"][0]["id"]["value"]
        .as_str()
        .expect("committed version uid")
        .to_owned();

    // (b) The same version attested AFTERWARDS by a 666-only CONTRIBUTION.
    let attest = later_attest_contribution(&ovid);
    source
        .create_ehr_contribution(ehr_id, attest)
        .await
        .expect("after-committal 666 attestation");

    let served_before = source
        .composition_version_envelope(ehr_id, ovid.parse().expect("ovid"))
        .await
        .expect("source read verifies")
        .body;

    // Round trip.
    let dir = archive_dir();
    let export_reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1))
        .await
        .expect("export");
    assert_clean(&export_reports, "export");
    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load");

    let row_counts = |pool: &PgPool| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM vo_attestation")
                .fetch_one(&pool)
                .await
                .expect("count")
        }
    };
    assert_eq!(
        row_counts(&dst_pool).await,
        row_counts(&src_pool).await,
        "every vo_attestation row is restored"
    );

    // The strict read is the integrity assertion: a restored version whose
    // at-committal attestation vanished cannot recompute its stored signature.
    let served_after = target
        .composition_version_envelope(ehr_id, ovid.parse().expect("ovid"))
        .await
        .expect("the restored version verifies under strict verify_on_read")
        .body;
    let atts = served_after["attestations"]
        .as_array()
        .expect("restored attestations");
    assert_eq!(atts.len(), 2, "both attestation classes restore");
    assert_eq!(atts[0]["reason"]["value"], "witnessed");
    assert_eq!(atts[1]["reason"]["value"], "authorised");
    assert_eq!(
        served_after, served_before,
        "the restored served document is identical to the source's"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// An archived EHR and an archived standalone party both come back ARCHIVED:
/// the dumped `archived_at` and `archive_reason` survive, and the rows sit in
/// the cold partition rather than the hot one.
///
/// The two halves are one fact: a marker without the tier placement makes an
/// archived object queryable again, and the tier without the marker loses the
/// instant it was archived at. No openEHR spec governs archival — our own
/// design/extension.
#[tokio::test]
async fn an_archived_ehr_and_party_round_trip_with_their_marker_and_tier() {
    let (_src_db, src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;

    let ehr = seed_full_ehr(&source).await;
    let person_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Archie")))
        .await
        .expect("create_party");
    source.archive_ehrs(&[ehr]).await.expect("archive the EHR");
    source
        .archive_parties(&[person_vo])
        .await
        .expect("archive the party");

    let src_ehr_marker = archive_marker(&src_pool, "clinical", ehr.0).await;
    let src_party_marker = archive_marker(&src_pool, "party", person_vo.0).await;
    assert!(src_ehr_marker.is_some(), "the EHR really is archived");
    assert!(src_party_marker.is_some(), "the party really is archived");

    let dir = archive_dir();
    assert_clean(
        &source
            .export_ehrs(dir.clone(), ExportSpec::canonical_json(64))
            .await
            .expect("export"),
        "export",
    );
    assert_clean(
        &target.load_ehrs(dir.clone()).await.expect("load"),
        "load into an empty repository",
    );

    assert_eq!(
        archive_marker(&dst_pool, "clinical", ehr.0).await,
        src_ehr_marker,
        "the EHR's archive marker and tier must survive the round trip"
    );
    assert_eq!(
        archive_marker(&dst_pool, "party", person_vo.0).await,
        src_party_marker,
        "the party's archive marker and tier must survive the round trip"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The `(archived_at, archive_reason, tier)` of every archived versioned object
/// the id names in `schema`: the EHR's objects by `ehr_id`, a party by its own
/// `vo_id`. `None` when nothing under that id is archived.
async fn archive_marker(
    pool: &PgPool,
    schema: &'static str,
    id: Uuid,
) -> Option<Vec<(String, Option<String>, String)>> {
    // `schema` is one of two literals at the call sites, never input.
    let sql = format!(
        "SELECT archived_at::text, archive_reason, tier FROM {schema}.vo_head \
         WHERE (ehr_id = $1 OR vo_id = $1) AND archived_at IS NOT NULL \
         ORDER BY vo_id"
    );
    let rows: Vec<(String, Option<String>, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(pool)
        .await
        .expect("archive markers");
    (!rows.is_empty()).then_some(rows)
}

/// An archive of a version before 6 is refused by the version it declares,
/// rather than failing somewhere inside the load on a member it lacks.
#[tokio::test]
async fn an_archive_from_before_version_6_is_refused_by_the_version_it_declares() {
    let (_db, _pool, target) = repository().await;
    let dir = archive_dir();
    std::fs::create_dir_all(&dir).expect("archive dir");
    // A manifest of archive_version 1, and no segments, so the
    // refusal cannot be reached by an unrelated read failure.
    std::fs::write(
        std::path::Path::new(&dir).join("manifest.json"),
        br#"{"format":"openehr_canonical_json","archive_version":1,"segment_split_size_kb":64,
             "ehr_count":0,"segments":[]}"#,
    )
    .expect("write manifest");

    let error = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("an archive from before version 6 must be refused");
    let message = error.to_string();
    assert!(
        message.contains("archive_version 1") && message.contains("version before 6"),
        "the refusal names the version it read and why: {message}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A member every archive of version 6 carries has no default: a version record
/// that does not say whose signature it carries is refused, naming the member.
#[tokio::test]
async fn an_archive_without_a_member_version_6_always_writes_is_refused_naming_it() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;
    seed_full_ehr(&source).await;
    let dir = archive_dir();
    let reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert_clean(&reports, "export");
    for segment in manifest_of(&dir)["ehr_segments"]
        .as_array()
        .expect("segments")
    {
        let path = std::path::Path::new(&dir).join(segment.as_str().expect("segment entry"));
        let mut records: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("segment")).expect("segment json");
        for record in records.as_array_mut().expect("records") {
            for version in record["versions"].as_array_mut().expect("versions") {
                version
                    .as_object_mut()
                    .expect("a version record")
                    .remove("signature_client_supplied")
                    .expect("the export writes the member");
            }
        }
        std::fs::write(&path, serde_json::to_vec(&records).expect("segment bytes"))
            .expect("rewrite the segment");
    }

    let error = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("an archive that lacks the member must be refused");
    let refusal: &dyn std::error::Error = &error;
    let mut causes = std::iter::successors(Some(refusal), |e| e.source());
    assert!(
        causes.any(|cause| cause.to_string().contains("signature_client_supplied")),
        "the refusal names the member: {error:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ── the demographic wave (issue #2457) ───────────────────────────────────────

/// A minimal PERSON body for the wave round-trip, its legal-name identity
/// carrying one family-name `ELEMENT`.
fn wave_person(name: &str) -> Value {
    crate::admin_fixture::person(
        name,
        &json!([{
            "_type": "ELEMENT",
            "archetype_node_id": "at0003",
            "name": { "_type": "DV_TEXT", "value": "family" },
            "value": { "_type": "DV_TEXT", "value": name }
        }]),
    )
}

/// A minimal `PARTY_RELATIONSHIP` body between two party containers, archetyped
/// like the PERSON containers the wave carries beside it.
fn wave_relationship(name: &str, source: &str, target: &str) -> Value {
    let mut relationship = crate::admin_fixture::party_relationship(name, source, target);
    relationship["archetype_details"] = json!({
        "_type": "ARCHETYPED",
        "archetype_id": { "_type": "ARCHETYPE_ID",
                          "value": "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.relationship.v1" },
        "rm_version": "1.1.0"
    });
    relationship
}

/// The wire-shaped commit envelope for a demographic create.
fn wave_uv<T: serde::de::DeserializeOwned, R: crate::fixtures::Envelope<T>>(data: &Value) -> R {
    R::from_version({
        let v = json!({
            "lifecycle_state": {
                "value": "complete",
                "defining_code": { "terminology_id": { "value": "openehr" }, "code_string": "532" }
            },
            "data": data,
            "commit_audit": {
                "change_type": {
                    "value": "creation",
                    "defining_code": { "terminology_id": { "value": "openehr" }, "code_string": "249" }
                },
                "committer": committer("wave tester")
            }
        });
        openehr_its::json::from_canonical_value(&v).expect("UpdateVersion")
    })
}

#[tokio::test]
async fn demographic_wave_round_trips_standalone_party_and_relationship() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;

    // Seed an EHR (so the archive carries both waves), a standalone person and
    // a relationship whose source is that person's container.
    let ehr = seed_full_ehr(&source).await;
    let person_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Wava")))
        .await
        .expect("create_party");
    // The relationship's target is a party container the source holds too
    // (RM demographic master02 §Party Relationships).
    let target_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Wava Target")))
        .await
        .expect("create the target party");
    let rel_vo = Box::pin(crate::fixtures::create_relationship(
        &source,
        wave_uv(&wave_relationship(
            "parent-of",
            &person_vo.to_string(),
            &target_vo.to_string(),
        )),
    ))
    .await
    .expect("create_party_relationship");

    let src_person = source
        .party_get(
            ferroehr::service::demographic::types::PartyKind::Person,
            crate::fixtures::at(person_vo.to_string()),
            None,
        )
        .await
        .map(|(read, _)| read)
        .map(|r| r.body)
        .expect("source party")
        .into_value()
        .expect("the stored body parses");
    let src_rel = crate::fixtures::relationship_now(&source, rel_vo.to_string())
        .await
        .expect("source relationship");
    let src_ehr_snapshot = canonical_snapshot(&source, ehr).await;

    let dir = archive_dir();
    let export_reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(64))
        .await
        .expect("export");
    assert_clean(&export_reports, "export");

    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load into an empty repository");

    // The EHR wave still round-trips, and the demographic wave restores the
    // standalone containers verbatim (the archive ⇒ repository identity the
    // module documents).
    assert_eq!(canonical_snapshot(&target, ehr).await, src_ehr_snapshot);
    assert_eq!(
        target
            .party_get(
                ferroehr::service::demographic::types::PartyKind::Person,
                crate::fixtures::at(person_vo.to_string()),
                None,
            )
            .await
            .map(|(read, _)| read)
            .map(|r| r.body)
            .expect("loaded party")
            .into_value()
            .expect("the stored body parses"),
        src_person,
        "the standalone PARTY must round-trip verbatim"
    );
    assert_eq!(
        crate::fixtures::relationship_now(&target, rel_vo.to_string())
            .await
            .expect("loaded relationship")["data"],
        src_rel["data"],
        "the PARTY_RELATIONSHIP must round-trip verbatim"
    );

    // A second load reports the demographic duplicates per entity, not fatally.
    let dup_reports = target.load_ehrs(dir.clone()).await.expect("re-load");
    assert!(
        dup_reports
            .iter()
            .any(|r| r.entity_id == person_vo.to_string() && !r.dump_status),
        "the duplicate standalone party is reported: {dup_reports:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn demographic_wave_round_trips_in_canonical_xml() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;

    let person_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Xara")))
        .await
        .expect("create_party");
    // The relationship's target is a party container the source holds too
    // (RM demographic master02 §Party Relationships).
    let target_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Xara Target")))
        .await
        .expect("create the target party");
    let rel_vo = Box::pin(crate::fixtures::create_relationship(
        &source,
        wave_uv(&wave_relationship(
            "cares-for",
            &person_vo.to_string(),
            &target_vo.to_string(),
        )),
    ))
    .await
    .expect("create_party_relationship");
    let src_person = source
        .party_get(
            ferroehr::service::demographic::types::PartyKind::Person,
            crate::fixtures::at(person_vo.to_string()),
            None,
        )
        .await
        .map(|(read, _)| read)
        .map(|r| r.body)
        .expect("source party")
        .into_value()
        .expect("the stored body parses");
    let src_rel = crate::fixtures::relationship_now(&source, rel_vo.to_string())
        .await
        .expect("source relationship");

    let dir = archive_dir();
    let spec = split_spec(Some(ExportFormat::OpenehrCanonicalXml), None);
    let reports = source.export_ehrs(dir.clone(), spec).await.expect("export");
    assert_clean(&reports, "export");
    assert!(
        std::fs::read_dir(std::path::Path::new(&dir).join("versions"))
            .expect("versions dir")
            .count()
            >= 2,
        "the demographic versions are externalized as versions/*.xml"
    );

    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load");

    assert_eq!(
        target
            .party_get(
                ferroehr::service::demographic::types::PartyKind::Person,
                crate::fixtures::at(person_vo.to_string()),
                None,
            )
            .await
            .map(|(read, _)| read)
            .map(|r| r.body)
            .expect("loaded party")
            .into_value()
            .expect("the stored body parses"),
        src_person,
        "the canonical-XML demographic wave must round-trip the PARTY verbatim"
    );
    assert_eq!(
        crate::fixtures::relationship_now(&target, rel_vo.to_string())
            .await
            .expect("loaded relationship")["data"],
        src_rel["data"],
        "the canonical-XML demographic wave must round-trip the relationship verbatim"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn demographic_wave_round_trips_inside_a_7z_container() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, _dst_pool, target) = repository().await;

    let ehr = seed_full_ehr(&source).await;
    let person_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Zena")))
        .await
        .expect("create_party");
    // The relationship's target is a party container the source holds too
    // (RM demographic master02 §Party Relationships).
    let target_vo = crate::fixtures::create_party(&source, wave_uv(&wave_person("Zena Target")))
        .await
        .expect("create the target party");
    let rel_vo = Box::pin(crate::fixtures::create_relationship(
        &source,
        wave_uv(&wave_relationship(
            "employs",
            &person_vo.to_string(),
            &target_vo.to_string(),
        )),
    ))
    .await
    .expect("create_party_relationship");
    let src_person = source
        .party_get(
            ferroehr::service::demographic::types::PartyKind::Person,
            crate::fixtures::at(person_vo.to_string()),
            None,
        )
        .await
        .map(|(read, _)| read)
        .map(|r| r.body)
        .expect("source party")
        .into_value()
        .expect("the stored body parses");
    let src_rel = crate::fixtures::relationship_now(&source, rel_vo.to_string())
        .await
        .expect("source relationship");
    let src_ehr_snapshot = canonical_snapshot(&source, ehr).await;

    let dir = archive_dir();
    let spec = split_spec(None, Some(CompressionFormat::SevenZip));
    let reports = source.export_ehrs(dir.clone(), spec).await.expect("export");
    assert_clean(&reports, "export");
    let root = std::path::Path::new(&dir);
    assert!(root.join("archive.7z").is_file(), "archive.7z written");
    assert!(
        !root.join("manifest.json").exists(),
        "the compressed container holds every entry — no loose manifest"
    );

    let load_reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert_clean(&load_reports, "load");

    assert_eq!(canonical_snapshot(&target, ehr).await, src_ehr_snapshot);
    assert_eq!(
        target
            .party_get(
                ferroehr::service::demographic::types::PartyKind::Person,
                crate::fixtures::at(person_vo.to_string()),
                None,
            )
            .await
            .map(|(read, _)| read)
            .map(|r| r.body)
            .expect("loaded party")
            .into_value()
            .expect("the stored body parses"),
        src_person,
        "the demographic wave must round-trip through the 7z container verbatim"
    );
    assert_eq!(
        crate::fixtures::relationship_now(&target, rel_vo.to_string())
            .await
            .expect("loaded relationship")["data"],
        src_rel["data"],
        "the relationship must round-trip through the 7z container verbatim"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Rewrite every archived `EHR_ACCESS` version under `dir` to carry `settings`.
fn store_access_settings(dir: &str, settings: &Value) {
    for segment in manifest_of(dir)["ehr_segments"]
        .as_array()
        .expect("segments")
    {
        let path = std::path::Path::new(dir).join(segment.as_str().expect("segment entry"));
        let mut records: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("segment")).expect("segment json");
        for record in records.as_array_mut().expect("records") {
            for version in record["versions"].as_array_mut().expect("versions") {
                if version["kind"] == "EHR_ACCESS" {
                    version["body"]["settings"] = settings.clone();
                }
            }
        }
        std::fs::write(&path, serde_json::to_vec(&records).expect("segment bytes"))
            .expect("rewrite the segment");
    }
}

/// An archive whose head `EHR_ACCESS` version, the one in force, has a
/// directive naming a party neither the target CDR nor the archive holds is
/// refused with the `422` a CONTRIBUTION writing it gets, naming the party
/// and the EHR, and nothing of it is written; so is a head gate-keeper
/// naming one. The same directive and gate-keeper in an earlier version, the
/// record of what was in force then, load, and the report names the party
/// (#8191). A head naming a party the archive carries loads too, although the
/// load writes the party after the EHR (#5517).
#[tokio::test]
async fn an_archive_whose_head_directive_names_an_unknown_party_is_refused() {
    const NOBODY: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f99";
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let person = crate::fixtures::create_party(&source, wave_uv(&wave_person("Dita")))
        .await
        .expect("create_party");
    let term = |code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID",
                    "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                "code_string": code } })
    };
    let provision = |code: &str| {
        let mut value = term(code);
        value["defining_code"]["terminology_id"]["value"] = serde_json::json!(
            openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE
        );
        value
    };
    let naming = |id: &str| {
        json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "default_access": term("open"),
            "directives": [{ "_type": "ACCESS_DIRECTIVE",
                "name": { "_type": "DV_TEXT", "value": "consent" }, "archetype_node_id": "at0001",
                "kind": term("consent"), "effect": provision("permit"), "emergency_override": false,
                "applies_to": [{ "party": { "_type": "PARTY_REF", "namespace": "demographic",
                    "type": "PERSON", "id": { "_type": "HIER_OBJECT_ID", "value": id } } }] }] })
    };
    let ehr = seed_full_ehr(&source).await;
    let versions = source
        .ehr_access_versions(ehr)
        .await
        .expect("the EHR_ACCESS versions");
    let (first, _) = versions.first().expect("the default EHR_ACCESS");
    source
        .commit_ehr_access_settings(ehr, first, naming(&person.0.to_string()))
        .await
        .expect("a second EHR_ACCESS version");
    let dir = archive_dir();
    let reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert_clean(&reports, "export");

    store_access_settings_of(&dir, 2, &naming(NOBODY));
    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("a head directive naming nobody is refused");
    let detail = format!("{err:?}");
    assert!(
        matches!(err, ServiceError::Unprocessable { .. }),
        "the write path's refusal, got {err:?}"
    );
    assert!(detail.contains(NOBODY), "the party is named: {detail}");
    assert!(
        detail.contains(&ehr.to_string()),
        "the EHR is named: {detail}"
    );
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let mut kept_by_nobody = naming(&person.0.to_string());
    kept_by_nobody["gate_keepers"] = json!([{ "_type": "PARTY_IDENTIFIED", "external_ref": {
        "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
        "id": { "_type": "HIER_OBJECT_ID", "value": NOBODY } } }]);
    store_access_settings_of(&dir, 2, &kept_by_nobody);
    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("a head gate-keeper naming nobody is refused");
    let detail = format!("{err:?}");
    assert!(
        matches!(err, ServiceError::Unprocessable { .. })
            && detail.contains("gate_keepers[0]")
            && detail.contains(NOBODY),
        "a 422 naming the gate-keeper: {detail}"
    );
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    let mut older = naming(NOBODY);
    older["gate_keepers"] = kept_by_nobody["gate_keepers"].clone();
    store_access_settings_of(&dir, 2, &naming(&person.0.to_string()));
    store_access_settings_of(&dir, 1, &older);
    let reports = target
        .load_ehrs(dir.clone())
        .await
        .expect("an earlier version naming nobody and a head naming an archived party load");
    assert!(
        matches!(&*reports, [one] if one.dump_status
            && one.error.as_deref().is_some_and(|said| said.contains(NOBODY))),
        "the EHR loaded, and its report names the party nobody holds: {reports:?}"
    );
    assert!(
        ehr_row_exists(&dst_pool, ehr.into()).await,
        "the EHR loaded"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Rewrite the archived `EHR_ACCESS` version of trunk `trunk` under `dir` to
/// carry `settings`.
fn store_access_settings_of(dir: &str, trunk: i64, settings: &Value) {
    let mut found = false;
    for segment in manifest_of(dir)["ehr_segments"]
        .as_array()
        .expect("segments")
    {
        let path = std::path::Path::new(dir).join(segment.as_str().expect("segment entry"));
        let mut records: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("segment")).expect("segment json");
        for record in records.as_array_mut().expect("records") {
            for version in record["versions"].as_array_mut().expect("versions") {
                if version["kind"] == "EHR_ACCESS" && version["trunk_version"] == json!(trunk) {
                    version["body"]["settings"] = settings.clone();
                    found = true;
                }
            }
        }
        std::fs::write(&path, serde_json::to_vec(&records).expect("segment bytes"))
            .expect("rewrite the segment");
    }
    assert!(found, "the archive carries EHR_ACCESS version {trunk}");
}

/// An archive whose `EHR_ACCESS` settings break an invariant is refused with
/// the `422` a CONTRIBUTION writing them gets, naming the invariant and the
/// EHR, and nothing of it is written; the same archive with settings that
/// hold loads.
/// Stored, the first would hold the EHR closed.
#[tokio::test]
async fn an_archive_whose_access_settings_break_an_invariant_is_refused() {
    let (_src_db, _src_pool, source) = repository().await;
    let (_dst_db, dst_pool, target) = repository().await;
    let (dir, ehr) = exported(&source).await;
    let settings = |default_access: &str| {
        json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS",
                "default_access": { "_type": "DV_CODED_TEXT", "value": default_access,
                    "defining_code": { "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID",
                            "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                        "code_string": default_access } } })
    };

    store_access_settings(&dir, &settings("bogus"));
    let err = target
        .load_ehrs(dir.clone())
        .await
        .expect_err("settings that break an invariant are refused");
    assert!(
        matches!(err, ServiceError::Unprocessable { .. }),
        "the write path's refusal, got {err:?}"
    );
    assert!(
        err.message()
            .contains("ACCESS_DIRECTIVE_SETTINGS.Default_access_valid"),
        "the refusal names the invariant, got {err:?}"
    );
    assert!(
        err.message().contains(&ehr.to_string()),
        "the refusal names the EHR, got {err:?}"
    );
    assert!(
        !ehr_row_exists(&dst_pool, ehr.into()).await,
        "a refused load commits nothing"
    );

    store_access_settings(&dir, &settings("restricted"));
    let reports = target
        .load_ehrs(dir.clone())
        .await
        .expect("settings that parse load");
    assert_clean(&reports, "load");
    assert!(
        ehr_row_exists(&dst_pool, ehr.into()).await,
        "the EHR loaded"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The parts of one record are read at one snapshot: a commit that lands
/// between two of the reads is in none of them.
///
/// So every version of the record has its contribution and its commit audit,
/// and the next record sees the commit.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
#[tokio::test]
async fn a_commit_between_two_reads_of_a_record_is_in_none_of_them() {
    use ferroehr::storage::dump_repo::{Scope, read};
    let (_db, pool, svc) = repository().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let commit = |name: &'static str| {
        let svc = &svc;
        async move {
            svc.create_composition(ehr, uv(&composition(name), "249", None))
                .await
                .expect("a composition commits");
        }
    };

    commit("committed before the reads").await;
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = read::snapshot(&mut conn).await.expect("the snapshot");
    let before = read::versions(&mut tx, Scope::Ehr(ehr))
        .await
        .expect("the versions");
    let earlier = read::contributions(&mut tx, ehr)
        .await
        .expect("the contributions so far");
    commit("committed between the reads").await;
    let contributions = read::contributions(&mut tx, ehr)
        .await
        .expect("the contributions");
    let audits = read::audits(&mut tx, Scope::Ehr(ehr))
        .await
        .expect("the audits");
    let after = read::versions(&mut tx, Scope::Ehr(ehr))
        .await
        .expect("the versions again");
    tx.commit().await.expect("the snapshot ends");

    assert_eq!(after.len(), before.len(), "the snapshot holds");
    for version in &before {
        assert!(
            contributions
                .iter()
                .any(|c| c.id == version.contribution_id),
            "a version without its contribution: {}",
            version.vo_id
        );
        assert!(
            audits.iter().any(|a| a.id == version.commit_audit_id),
            "a version without its audit: {}",
            version.vo_id
        );
    }
    assert_eq!(
        contributions.len(),
        earlier.len(),
        "the contribution committed between the reads is not among them"
    );
    let mut tx = read::snapshot(&mut conn).await.expect("the next snapshot");
    let next = read::versions(&mut tx, Scope::Ehr(ehr))
        .await
        .expect("the versions of the next");
    assert_eq!(next.len(), before.len() + 1, "the next one sees the commit");
}

/// Settings whose one deny names the care role `RESP` of `terminology`.
fn denying_a_role_of(terminology: &str) -> Value {
    let coded = |terminology: &str, code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code } })
    };
    let term = |code: &str| coded(ferroehr::party_binding::policy_mark::TERMINOLOGY, code);
    json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "default_access": term("open"),
        "directives": [{ "_type": "ACCESS_DIRECTIVE",
            "name": { "_type": "DV_TEXT", "value": "consent" }, "archetype_node_id": "at0001",
            "kind": term("consent"),
            "effect": coded(
                openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
                "deny"),
            "emergency_override": false,
            "applies_to": [{ "relationship": term("care"),
                "care_roles": [coded(terminology, "RESP")] }] }] })
}

/// [`denying_a_role_of`] the default code system, for an organisation type too,
/// which no policy binds a value set for (draft access control Terminology, Value
/// Sets: "none: the controller binds one before a rule names a type").
fn denying_an_organisation_type() -> Value {
    let mut settings = denying_a_role_of("HL7_ParticipationType");
    settings["directives"][0]["applies_to"][0]["organisation_type"] = json!({
        "_type": "DV_CODED_TEXT", "value": "GP",
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "urn:example:types" },
            "code_string": "GP" } });
    settings
}

/// A load restores the settings an archive holds, whatever roles they name, and
/// reports each EHR whose settings in force name one outside its value set as
/// loaded, with the path of the role; an archive that names none reports nothing.
#[tokio::test]
async fn an_archive_whose_settings_name_a_role_outside_its_value_set_loads_and_is_reported() {
    let (_src_db, _src_pool, source) = repository().await;
    let ehr = seed_full_ehr(&source).await;
    let dir = archive_dir();
    let reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert_clean(&reports, "export");

    for (settings, remarked) in [
        (denying_a_role_of("urn:example:roles"), Some("care_roles/0")),
        (denying_an_organisation_type(), Some("organisation_type")),
        (denying_a_role_of("HL7_ParticipationType"), None),
    ] {
        store_access_settings(&dir, &settings);
        let (_dst_db, dst_pool, target) = repository().await;
        let reports = target
            .load_ehrs(dir.clone())
            .await
            .expect("a restore is never refused for a role");
        assert_eq!(
            reports.len(),
            usize::from(remarked.is_some()),
            "{remarked:?}: {reports:?}"
        );
        for report in &reports {
            assert_eq!(report.entity_type, "EHR_ACCESS");
            assert_eq!(report.entity_id, ehr.to_string());
            assert!(report.dump_status, "the EHR is loaded: {report:?}");
            let remark = report.error.as_deref().unwrap_or_default();
            assert!(
                remarked.is_some_and(|attribute| remark
                    .contains(&format!("/settings/directives/0/applies_to/0/{attribute}"))),
                "the code is named by its path: {remark}"
            );
        }
        assert!(
            ehr_row_exists(&dst_pool, ehr.into()).await,
            "the EHR loaded"
        );
        let versions = target
            .ehr_access_versions(ehr)
            .await
            .expect("the EHR_ACCESS versions");
        let (_, held) = versions.first().expect("a current version");
        assert_eq!(held, &settings, "the settings are the archive's");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
