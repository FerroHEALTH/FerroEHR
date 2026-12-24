// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ENTRY.subject_is_self` in an AQL path (#8198), executed against a real
//! PostgreSQL (shared testkit harness).
//!
//! RM `ehr` §The Entry class: the function is true when the entry is about
//! the subject of the EHR, whose `subject` is then a `PARTY_SELF`. AQL takes
//! its paths from the BASE Architecture Overview, whose paths follow
//! "attribute and function names" (§Paths within Top-level Structures).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use ferroehr::aql::error::{AnalysisError, AqlError};
use ferroehr::aql::ir::Params;
use ferroehr::config::profile::SpecProfile;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{create_ehr, observation_composition, setup, uv};
use crate::storage_plans::{analyze_as_autovacuum, aql_sql, explain_aql, render, scans};

/// The archetype every entry of this file is of.
const ENTRY: &str = "openEHR-EHR-OBSERVATION.minimal.v1";

/// A reference to an invented party.
fn external_ref() -> Value {
    json!({
        "_type": "PARTY_REF",
        "namespace": "demographic",
        "type": "PERSON",
        "id": { "_type": "HIER_OBJECT_ID", "value": uuid::Uuid::now_v7().to_string() }
    })
}

/// A `PARTY_RELATED` of the openEHR `subject relationship` code `code`.
fn related(code: &str, rubric: &str) -> Value {
    json!({
        "_type": "PARTY_RELATED",
        "external_ref": external_ref(),
        "relationship": {
            "_type": "DV_CODED_TEXT",
            "value": rubric,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code
            }
        }
    })
}

/// Commits a composition named `name` whose one entry is about `subject`.
async fn commit_about(svc: &FerroEhrService, ehr: EhrId, name: &str, subject: Value) {
    let mut body = observation_composition(name, 120.0);
    body["content"][0]["subject"] = subject;
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .unwrap_or_else(|e| panic!("{name} commits: {e:?}"));
}

/// The rows `aql` answers over the EHR `ehr`.
async fn rows(svc: &FerroEhrService, ehr: EhrId, aql: &str) -> Vec<Value> {
    let request = AqlQueryRequest {
        ehr_ids: vec![ehr],
        ..AqlQueryRequest::default()
    };
    svc.execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
        .result_set
        .to_value()
        .expect("a result set")["rows"]
        .as_array()
        .expect("rows array")
        .clone()
}

/// The names of the compositions `aql` answers, sorted.
async fn names(svc: &FerroEhrService, ehr: EhrId, aql: &str) -> Vec<String> {
    let mut names: Vec<String> = rows(svc, ehr, aql)
        .await
        .iter()
        .map(|row| row[0].as_str().expect("a name").to_owned())
        .collect();
    names.sort();
    names
}

/// One entry per way a subject can be written.
async fn seed(svc: &FerroEhrService, ehr: EhrId) {
    let mut own = json!({ "_type": "PARTY_SELF" });
    commit_about(svc, ehr, "a self", own.clone()).await;
    own["external_ref"] = external_ref();
    commit_about(svc, ehr, "b self by reference", own).await;
    let donor = json!({ "_type": "PARTY_IDENTIFIED", "external_ref": external_ref() });
    commit_about(svc, ehr, "c donor by reference", donor).await;
    commit_about(svc, ehr, "d related", related("10", "mother")).await;
    commit_about(svc, ehr, "e related self", related("0", "self")).await;
}

/// The function answers by the class of the subject alone, so a donor known
/// by a reference is told from the patient known by one.
#[tokio::test]
async fn the_function_answers_by_the_class_of_the_subject() {
    let (_db, svc, ehr) = setup().await;
    seed(&svc, ehr).await;
    let selected = format!(
        "SELECT c/name/value, o/subject_is_self \
         FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{ENTRY}] \
         ORDER BY c/name/value"
    );
    assert_eq!(
        rows(&svc, ehr, &selected).await,
        [
            json!(["a self", true]),
            json!(["b self by reference", true]),
            json!(["c donor by reference", false]),
            json!(["d related", false]),
            json!(["e related self", false]),
        ]
    );
}

/// `WHERE`, a predicate in `FROM`, a predicate on a path step and an
/// aggregate read the same answer.
#[tokio::test]
async fn every_clause_reads_the_function() {
    let (_db, svc, ehr) = setup().await;
    seed(&svc, ehr).await;
    let from = format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{ENTRY}]");
    let own = ["a self", "b self by reference"];
    let other = ["c donor by reference", "d related", "e related self"];
    for (filter, expected) in [
        ("o/subject_is_self = true", own.as_slice()),
        ("NOT o/subject_is_self = false", own.as_slice()),
        ("o/subject_is_self = false", other.as_slice()),
        ("o/subject_is_self != true", other.as_slice()),
    ] {
        let aql = format!("SELECT c/name/value {from} WHERE {filter}");
        assert_eq!(names(&svc, ehr, &aql).await, expected, "{filter}");
    }
    let in_from = "SELECT c/name/value \
         FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[subject_is_self = true]";
    assert_eq!(names(&svc, ehr, in_from).await, own);

    let step = "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c \
         WHERE EXISTS c/content[subject_is_self = true]";
    assert_eq!(names(&svc, ehr, step).await, own);

    let counted = format!("SELECT COUNT(o/subject_is_self) {from} WHERE o/subject_is_self = true");
    assert_eq!(rows(&svc, ehr, &counted).await, [json!([2])]);
}

/// The condition the book gives for a cohort: an entry coded `0 self` in the
/// openEHR `subject relationship` group is about the patient too.
#[tokio::test]
async fn the_cohort_condition_keeps_what_the_relationship_calls_self() {
    let (_db, svc, ehr) = setup().await;
    seed(&svc, ehr).await;
    let aql = format!(
        "SELECT c/name/value \
         FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{ENTRY}] \
         WHERE o/subject_is_self = true \
            OR (o/subject/relationship/defining_code/terminology_id/value = 'openehr' \
                AND o/subject/relationship/defining_code/code_string = '0')"
    );
    assert_eq!(
        names(&svc, ehr, &aql).await,
        ["a self", "b self by reference", "e related self"]
    );
}

/// The same condition in one predicate, on a class and on a path step, where
/// each side of the `OR` names the entry: the step the viewer's query builder
/// writes for one of two entries (#8249).
#[tokio::test]
async fn one_predicate_keeps_what_the_relationship_calls_self() {
    let (_db, svc, ehr) = setup().await;
    seed(&svc, ehr).await;
    let own = ["a self", "b self by reference", "e related self"];
    let predicate = format!(
        "{ENTRY} and subject_is_self = true or {ENTRY} \
         and subject/relationship/defining_code/terminology_id/value = 'openehr' \
         and subject/relationship/defining_code/code_string = '0'"
    );
    let in_from = format!(
        "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{predicate}]"
    );
    assert_eq!(names(&svc, ehr, &in_from).await, own);
    let step = format!(
        "SELECT c/name/value, c/content[{predicate}]/name/value \
         FROM EHR e CONTAINS COMPOSITION c ORDER BY c/name/value"
    );
    let filled: Vec<Value> = rows(&svc, ehr, &step)
        .await
        .into_iter()
        .filter(|row| !row[1].is_null())
        .map(|row| row[0].clone())
        .collect();
    assert_eq!(filled, own);
}

/// A path that reaches no entry answers no value.
#[tokio::test]
async fn a_path_that_reaches_no_entry_answers_null() {
    let (_db, svc, ehr) = setup().await;
    commit_about(&svc, ehr, "a self", json!({ "_type": "PARTY_SELF" })).await;
    let aql = "SELECT c/name/value, \
                      c/content[openEHR-EHR-OBSERVATION.absent.v1]/subject_is_self \
               FROM EHR e CONTAINS COMPOSITION c";
    assert_eq!(rows(&svc, ehr, aql).await, [json!(["a self", Value::Null])]);
}

/// Plans `path` read off the variable of `class` under `profile`.
fn planned(class: &str, path: &str, profile: SpecProfile) -> Result<(), AqlError> {
    let aql = format!("SELECT x/{path} FROM EHR e CONTAINS {class} x");
    let ast = openehr_query::parser::parse_str(&aql).expect("the AQL parses");
    ferroehr::aql::plan(&ast, &Params::default(), profile).map(|_| ())
}

/// This one function is admitted, on an entry, in both generations of the RM;
/// every other function stays refused by name.
#[test]
fn no_other_function_is_admitted() {
    for profile in [SpecProfile::Stable, SpecProfile::Development] {
        for class in ["OBSERVATION", "ADMIN_ENTRY", "ENTRY"] {
            planned(class, "subject_is_self", profile)
                .unwrap_or_else(|e| panic!("{class} under {profile:?}: {e}"));
        }
        for (class, path, refused) in [
            ("COMPOSITION", "subject_is_self", "subject_is_self"),
            ("EHR_STATUS", "subject_is_self", "subject_is_self"),
            ("COMPOSITION", "is_persistent", "is_persistent"),
            ("OBSERVATION", "is_archetype_root", "is_archetype_root"),
            ("OBSERVATION", "concept", "concept"),
            ("OBSERVATION", "data/is_periodic", "is_periodic"),
            ("OBSERVATION", "subject_is_self/value", "value"),
        ] {
            let error = planned(class, path, profile).expect_err("the path is refused");
            assert!(
                matches!(
                    &error,
                    AqlError::Analysis(AnalysisError::UnresolvableAttribute { attribute, .. })
                        if attribute == refused
                ),
                "{class} {path}: {error}"
            );
        }
        let error = planned("OBSERVATION", "subject_is_self[at0001]", profile)
            .expect_err("a function takes no predicate");
        assert!(
            matches!(&error, AqlError::Analysis(AnalysisError::TypeMismatch(_))),
            "{error}"
        );
    }
}

/// The scans of a plan that ran, by relation and index.
fn ran(plan: &Value) -> BTreeSet<(String, Option<String>)> {
    scans(plan)
        .into_iter()
        .filter(|scan| scan.loops > 0.0)
        .map(|scan| (scan.relation, scan.index))
        .collect()
}

/// The shared buffers and the time a plan took.
fn cost(plan: &Value) -> (u64, f64) {
    let blocks = |member: &str| {
        plan.pointer(&format!("/0/Plan/{member}"))
            .and_then(Value::as_u64)
            .expect("the root plan node reports its buffers")
    };
    let time = plan
        .pointer("/0/Execution Time")
        .and_then(Value::as_f64)
        .expect("the plan reports its time");
    (
        blocks("Shared Hit Blocks") + blocks("Shared Read Blocks"),
        time,
    )
}

/// A cohort count that does not name the function reads nothing for it, and
/// one that does runs no scan the other does not run: a bare `PARTY_SELF` is
/// a marker on the entry's own row.
#[tokio::test]
async fn a_cohort_count_reads_the_subject_off_the_entrys_own_row() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    for _ in 0..20 {
        let ehr = create_ehr(&svc).await;
        for reading in 0..10 {
            let name = format!("reading {reading}");
            commit_about(&svc, ehr, &name, json!({ "_type": "PARTY_SELF" })).await;
        }
    }
    analyze_as_autovacuum(&pool).await;

    let count =
        format!("SELECT COUNT(DISTINCT e/ehr_id/value) FROM EHR e CONTAINS OBSERVATION o[{ENTRY}]");
    let without = aql_sql(&count, Vec::new());
    assert!(
        !without.sql.contains("party_self"),
        "a query that does not name the function reads no subject: {}",
        without.sql
    );
    let with = aql_sql(
        &format!("{count} WHERE o/subject_is_self = true"),
        Vec::new(),
    );
    let without = explain_aql(&pool, without).await;
    let with = explain_aql(&pool, with).await;
    let version: String = sqlx::query_scalar("SHOW server_version")
        .fetch_one(&pool)
        .await
        .expect("the server's version");
    let (before, after) = (cost(&without), cost(&with));
    println!(
        "cohort count on PostgreSQL {version}, 200 entries: without subject_is_self {} blocks in \
         {} ms, with it {} blocks in {} ms",
        before.0, before.1, after.0, after.1
    );
    let extra: Vec<_> = ran(&with).difference(&ran(&without)).cloned().collect();
    assert!(
        extra.is_empty(),
        "the condition ran {extra:?}:\nwithout\n{}\nwith\n{}",
        render(&scans(&without)),
        render(&scans(&with))
    );
}
