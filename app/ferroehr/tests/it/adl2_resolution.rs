// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored release an ADL2 archetype reference resolves to, with several
//! releases of one archetype stored, against a real `PostgreSQL` 18
//! (shared testkit harness).
//!
//! BASE Artefact Identification
//! (`BASE/docs/artefact_identification/master07-referencing.adoc`
//! §Referencing): an interface reference, the identifier down to its major
//! version, "will match the latest release available of that major version".

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;

const FAMILY: &str = "openEHR-EHR-OBSERVATION.res_obs";
const TEMPLATE: &str = "openEHR-EHR-COMPOSITION.res_uses_v1.v1.0.0";

/// The COMPOSITION every template here specialises, as AOM2 `TEMPLATE`
/// `Inv_is_specialised` asks, and its interface id.
pub(crate) const TEMPLATE_PARENT: &str =
    include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls");
const TEMPLATE_PARENT_ID: &str = "openEHR-EHR-COMPOSITION.cnf_encounter.v1";

/// An ADL2 archetype of `FAMILY` at `version` whose root term names it.
fn release(version: &str) -> String {
    format!(
        "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    {FAMILY}.v{version}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    OBSERVATION[id1] matches {{ *}}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1\"] = <text = <\"Release {version}\"> description = <\"Root.\">>\n        \
         >\n    >\n"
    )
}

/// An ADL2 template `hrid` filling its content with `reference`.
pub(crate) fn template_using(hrid: &str, reference: &str) -> String {
    format!(
        "template (adl_version=2.0.6; rm_release=1.1.0)\n    {hrid}\n\n\
         specialize\n    {TEMPLATE_PARENT_ID}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    COMPOSITION[id1.1] matches {{\n        \
         content matches {{\n            \
         use_archetype OBSERVATION[id2.1, {reference}]\n        }}\n    }}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1.1\"] = <text = <\"Root\"> description = <\"Root.\">>\n            \
         [\"id2.1\"] = <text = <\"Filler\"> description = <\"Filler.\">>\n        >\n    >\n"
    )
}

/// A service over a fresh database holding `versions` of `FAMILY`, uploaded
/// in that order.
async fn store(versions: &[&str]) -> (testkit::TestDb, FerroEhrService) {
    let (db, svc) = crate::fixtures::service().await;
    svc.template_adl2_upload(TEMPLATE_PARENT)
        .await
        .expect("upload the templates' parent");
    for version in versions {
        svc.template_adl2_upload(&release(version))
            .await
            .unwrap_or_else(|e| panic!("upload {FAMILY}.v{version}: {e:?}"));
    }
    (db, svc)
}

/// The operational template of `TEMPLATE`, as canonical JSON.
async fn compiled(svc: &FerroEhrService) -> String {
    svc.template_adl2_opt_json(TEMPLATE.to_owned(), None)
        .await
        .expect("the template compiles")
        .payload
}

/// A template referencing `….v1` compiles against release 1.10.0, the newest
/// of major version 1 by number, never 1.9.0 nor 2.0.0, in either upload
/// order.
#[tokio::test]
async fn an_interface_reference_resolves_to_the_newest_release_of_its_major_version() {
    let ascending = ["1.0.0", "1.9.0", "1.10.0", "2.0.0"];
    let mut descending = ascending;
    descending.reverse();
    for order in [ascending, descending] {
        let (_db, svc) = store(&order).await;
        svc.template_adl2_upload(&template_using(TEMPLATE, &format!("{FAMILY}.v1")))
            .await
            .unwrap_or_else(|e| panic!("upload the template after {order:?}: {e:?}"));
        let opt = compiled(&svc).await;
        assert!(opt.contains("Release 1.10.0"), "{order:?}: {opt}");
        for other in ["Release 1.0.0", "Release 1.9.0", "Release 2.0.0"] {
            assert!(!opt.contains(other), "{order:?} resolved {other}: {opt}");
        }
    }
}

/// A reference to a major version no stored release carries resolves to
/// nothing, although other major versions of its archetype are stored.
#[tokio::test]
async fn a_reference_to_an_absent_major_version_is_refused() {
    let (_db, svc) = store(&["1.0.0", "2.0.0"]).await;
    let refused = svc
        .template_adl2_upload(&template_using(TEMPLATE, &format!("{FAMILY}.v3")))
        .await
        .expect_err("no release of major version 3 is stored");
    assert!(
        matches!(&refused, ServiceError::ValidationFailed(v) if v.iter().any(|v| v.path == "VARXR")),
        "got {refused:?}"
    );
}

/// A release stored beside its release candidate answers every read that
/// does not name the candidate in full, in either upload order; the full
/// candidate version reads the candidate (BASE `master07-referencing.adoc`
/// §Referencing: "a pre-release version is referenced by its full
/// identifier").
#[tokio::test]
async fn a_release_outranks_its_release_candidate_in_either_upload_order() {
    let release_id = format!("{FAMILY}.v1.0.0");
    let candidate_id = format!("{FAMILY}.v1.0.0-rc.1");
    for order in [["1.0.0", "1.0.0-rc.1"], ["1.0.0-rc.1", "1.0.0"]] {
        let (_db, svc) = store(&order).await;
        let reads: [(String, Option<&str>, &str); 7] = [
            (format!("{FAMILY}.v1"), None, &release_id),
            (format!("{FAMILY}.v1.0"), None, &release_id),
            (FAMILY.to_owned(), None, &release_id),
            (FAMILY.to_owned(), Some("1"), &release_id),
            (FAMILY.to_owned(), Some("1.0"), &release_id),
            (FAMILY.to_owned(), Some("1.0.0"), &release_id),
            (FAMILY.to_owned(), Some("1.0.0-rc.1"), &candidate_id),
        ];
        for (template_id, version, want) in reads {
            let read = svc
                .template_adl2_source(template_id.clone(), version.map(str::to_owned))
                .await
                .unwrap_or_else(|e| panic!("{order:?}: read {template_id} at {version:?}: {e:?}"));
            assert_eq!(read.hrid, want, "{order:?}: {template_id} at {version:?}");
        }
    }
}

/// A stored archetype whose parent does not read stops the queries whose
/// answer could lack its data, with an error that names it, and no other.
///
/// Its RM class conforms to that of its parent (AM AOM2 master04.5, VSONCT),
/// so a query on another class, and one that names no archetype, is answered.
#[tokio::test]
async fn a_parent_that_does_not_read_stops_only_what_it_could_make_smaller() {
    let (db, svc) = store(&["1.0.0"]).await;
    let artefact = "openEHR-EHR-OBSERVATION.res_obs_child.v1.0.0";
    for (hrid, parent) in [(artefact, "res_obs"), ("no archetype id", FAMILY)] {
        sqlx::query(
            "INSERT INTO adl2_artefact (hrid, kind, adl, parent_hrid) \
             VALUES ($1, 'archetype', 'damaged', $2)",
        )
        .bind(hrid)
        .bind(parent)
        .execute(&db.pool())
        .await
        .expect("damage the store");
    }
    let request = ferroehr::service::query::request::AqlQueryRequest::default();
    let asked = |operand: &str| format!("SELECT o/name/value FROM EHR e CONTAINS {operand}");
    for operand in [
        "OBSERVATION o",
        "EVALUATION o[openEHR-EHR-EVALUATION.diagnosis.v1]",
        "OBSERVATION o[openEHR-EHR-OBSERVATION.res_obs_child.v1]",
    ] {
        svc.execute_aql(&asked(operand), None, &request)
            .await
            .unwrap_or_else(|e| panic!("{operand} is answered: {e:?}"));
    }
    for operand in [
        format!("OBSERVATION o[{FAMILY}.v1]"),
        "ENTRY o[openEHR-EHR-ENTRY.any_entry.v1]".to_owned(),
    ] {
        let refused = svc
            .execute_aql(&asked(&operand), None, &request)
            .await
            .expect_err("the answer could lack the data of the child");
        assert!(matches!(&refused, ServiceError::Fault(_)), "{refused:?}");
        assert!(refused.message().contains(artefact), "{refused:?}");
    }
}

/// An artefact in use whose stored parent or identifier does not read is
/// repaired from its own source, which stays as it was, and the queries on its
/// parent are answered again. One that is stored as its source says, or whose
/// source does not read either, is refused and left alone (#8229).
#[tokio::test]
async fn a_damaged_artefact_in_use_is_repaired_from_its_own_source() {
    let (db, svc) = store(&["1.0.0"]).await;
    // No `-` in its concept: a query in the ADL 1.4 form selects a hyphenated one by its
    // name (BASE Artefact Identification, Legacy ADL 1.4 Semantics), whatever its parent.
    let child = "openEHR-EHR-OBSERVATION.res_obs_child.v1.0.0";
    let parent = format!("{FAMILY}.v1");
    svc.template_adl2_upload(&crate::adl2_fixture::adl2_source(
        "archetype",
        child,
        Some(&parent),
    ))
    .await
    .expect("the child is stored");
    svc.template_adl2_upload(&template_using(
        TEMPLATE,
        "openEHR-EHR-OBSERVATION.res_obs_child.v1",
    ))
    .await
    .expect("a template depends on the child");
    let request = ferroehr::service::query::request::AqlQueryRequest::default();
    let query = format!("SELECT o/name/value FROM EHR e CONTAINS OBSERVATION o[{parent}]");
    let row = async || {
        sqlx::query_as::<_, (String, Option<String>, String)>(
            "SELECT hrid, parent_hrid, adl FROM adl2_artefact WHERE hrid LIKE '%child%'",
        )
        .fetch_one(&db.pool())
        .await
        .expect("the child is stored")
    };
    let whole = row().await;

    let refused = svc.repair_artefact(child).await;
    assert!(
        matches!(&refused, Err(ServiceError::Conflict(_))),
        "it reads: {refused:?}"
    );
    for (damage, stored_under) in [
        ("SET parent_hrid = 'damaged'", child),
        ("SET hrid = 'damaged child'", "damaged child"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE adl2_artefact {damage} WHERE hrid = $1"
        )))
        .bind(child)
        .execute(&db.pool())
        .await
        .expect("damage the store");
        svc.confirm_policy(true, true)
            .await
            .expect("a request reads the revision");
        if stored_under == child {
            svc.execute_aql(&query, None, &request)
                .await
                .expect_err("the answer could lack the data of the child");
            let deleted = svc.delete_artefact(child).await;
            assert!(
                matches!(&deleted, Err(ServiceError::Conflict(_))),
                "it is in use: {deleted:?}"
            );
        }
        let repaired = svc
            .repair_artefact(stored_under)
            .await
            .expect("the source says both");
        assert_eq!(repaired, child);
        assert_eq!(row().await, whole, "as it was uploaded");
        svc.execute_aql(&query, None, &request)
            .await
            .expect("the query is answered again");
    }

    sqlx::query(
        "UPDATE adl2_artefact SET adl = 'damaged', parent_hrid = 'damaged' WHERE hrid = $1",
    )
    .bind(child)
    .execute(&db.pool())
    .await
    .expect("damage the source too");
    let refused = svc.repair_artefact(child).await;
    assert!(
        matches!(&refused, Err(ServiceError::Unprocessable { .. })),
        "nothing to derive from: {refused:?}"
    );
    assert_eq!(row().await.2, "damaged", "nothing is written");
}
