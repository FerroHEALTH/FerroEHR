// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every part of a query changes its statement or is refused (#8492): a
//! predicate that does neither answers as if it were not written.
//!
//! QUERY master03 §Identified Paths: "a variable name followed by a predicate
//! and an openEHR path, which specifies a data item at a path within an object
//! satisfying the predicate". No database.

use std::sync::Arc;

use ferroehr::aql::error::{AnalysisError, AqlError, AqlFeatureError, SqlError};
use ferroehr::aql::ir::Params;
use ferroehr::aql::lineage::ArchetypeLineage;
use ferroehr::aql::sql::SqlCtx;
use ferroehr::config::profile::SpecProfile;
use ferroehr::ids::EhrId;

/// The statement text of `aql` over the population, or its refusal.
fn statement(aql: &str) -> Result<Arc<str>, AqlError> {
    built(aql, Vec::new(), None)
}

/// The statement text of `aql` over `ehr_ids`, all EHRs for none, with at most
/// `limit` rows, or its refusal.
fn built(aql: &str, ehr_ids: Vec<EhrId>, limit: Option<i64>) -> Result<Arc<str>, AqlError> {
    let ast = openehr_query::parser::parse_str(aql)
        .unwrap_or_else(|e| panic!("{aql} is no query of the grammar: {e}"));
    let params = Params::default();
    let ir = ferroehr::aql::plan(&ast, &params, SpecProfile::default())?;
    let ctx = SqlCtx {
        ehr_ids,
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit,
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: ferroehr::aql::sql::readers::PolicyParties::Served,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    };
    ferroehr::aql::sql::build(&ir, &params, &ctx).map(|built| built.sql)
}

/// The statement text of `aql`, which the server answers.
fn answered(aql: &str) -> Arc<str> {
    statement(aql).unwrap_or_else(|e| panic!("{aql} is answered, got {e}"))
}

/// Asserts that `with`, which is `without` and a predicate, has another
/// statement in every shape: over the population and over one named EHR, whole
/// and as a page.
fn predicate_reaches(without: &str, with: &str) {
    let named = || vec![EhrId(uuid::Uuid::from_u128(1))];
    for (ehr_ids, limit) in [
        (Vec::new(), None),
        (Vec::new(), Some(10)),
        (named(), None),
        (named(), Some(10)),
    ] {
        let of = |aql: &str| {
            built(aql, ehr_ids.clone(), limit)
                .unwrap_or_else(|e| panic!("{aql} is answered, got {e}"))
        };
        assert_ne!(
            of(without),
            of(with),
            "{with} drops its predicate over {} EHRs with the limit {limit:?}",
            ehr_ids.len()
        );
    }
}

const FROM: &str = "FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS OBSERVATION o";

/// A query per place `path` can stand in.
fn places(path: &str) -> Vec<String> {
    let uid = "c/uid/value";
    vec![
        format!("SELECT {path} {FROM}"),
        format!("SELECT CONCAT({path}, 'x') {FROM}"),
        format!("SELECT COUNT({path}) {FROM}"),
        format!("SELECT COUNT(DISTINCT {path}) {FROM}"),
        format!("SELECT MIN({path}) {FROM}"),
        format!("SELECT DISTINCT {path} {FROM} ORDER BY {path}"),
        format!("SELECT {uid} {FROM} WHERE {path} = '2020'"),
        format!("SELECT {uid} {FROM} WHERE {path} != '2020'"),
        format!("SELECT {uid} {FROM} WHERE LENGTH({path}) = 4"),
        format!("SELECT {uid} {FROM} WHERE {path} != {path}"),
        format!("SELECT {uid} {FROM} WHERE {path} LIKE '2020*'"),
        format!("SELECT {uid} {FROM} WHERE {path} matches {{'2020', '2021'}}"),
        format!("SELECT {uid} {FROM} WHERE EXISTS {path}"),
        format!("SELECT {uid} {FROM} WHERE NOT EXISTS {path}"),
        format!("SELECT {uid} {FROM} ORDER BY {path}"),
        format!("SELECT {path} {FROM} ORDER BY c/context/start_time/value"),
    ]
}

/// A predicate on a node of the record, on the variable or on a step, reaches
/// the statement wherever the path stands.
#[test]
fn a_predicate_in_a_path_reaches_the_statement() {
    for (path, predicate) in [
        ("c{}/name/value", "[name/value='x']"),
        ("c{}/uid/value", "[name/value='x']"),
        ("c{}/context/start_time/value", "[name/value='x']"),
        (
            "c{}/archetype_details/template_id/value",
            "[name/value='x']",
        ),
        (
            "c/content{}/name/value",
            "[openEHR-EHR-OBSERVATION.minimal.v1]",
        ),
        (
            "c/context/participations{}/function/value",
            "[function/value='x']",
        ),
        ("o/data[at0001]/events{}/data/items/value/value", "[at0002]"),
        ("e/ehr_status/other_details{}/name/value", "[at0001]"),
        ("v/attestations{}/reason/value", "[is_pending=true]"),
    ] {
        let without = places(&path.replace("{}", ""));
        let with = places(&path.replace("{}", predicate));
        for (without, with) in without.iter().zip(&with) {
            predicate_reaches(without, with);
        }
    }
}

/// A predicate in a class expression reaches the statement (QUERY master03
/// §Class expressions).
#[test]
fn a_predicate_on_a_class_reaches_the_statement() {
    for (query, predicate) in [
        (
            "SELECT e/ehr_id/value FROM EHR e{}",
            "[ehr_id/value='0192e2a4-7c1d-7d8e-9f00-000000000001']",
        ),
        (
            "SELECT e/ehr_id/value FROM EHR e{}",
            "[time_created/value>'2020']",
        ),
        (
            "SELECT e/ehr_id/value FROM EHR e{}",
            "[system_id/value='x']",
        ),
        (
            "SELECT e/ehr_id/value FROM EHR e{}",
            "[ehr_id/value!=system_id/value]",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c CONTAINS ELEMENT{}",
            "[value/magnitude>value/precision]",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS VERSION v{} CONTAINS COMPOSITION c",
            "[uid/value!=commit_audit/system_id]",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c{}",
            "[name/value='x']",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION{}",
            "[openEHR-EHR-OBSERVATION.minimal.v1]",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c NOT CONTAINS OBSERVATION{}",
            "[name/value='x']",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS VERSION v{} CONTAINS COMPOSITION c",
            "[commit_audit/change_type/value='creation']",
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS VERSION v{} CONTAINS COMPOSITION c",
            "[ALL_VERSIONS]",
        ),
    ] {
        predicate_reaches(&query.replace("{}", ""), &query.replace("{}", predicate));
    }
}

/// A predicate no reader of its place can test is refused by name, never
/// dropped (#8492).
#[test]
fn a_predicate_beside_the_nodes_is_refused_by_name() {
    let versions = "FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] \
                    CONTAINS COMPOSITION c";
    for (path, named) in [
        (
            "v[commit_audit/change_type/value='creation']/uid/value",
            "v",
        ),
        ("v[uid/value='x']/attestations/is_pending", "v"),
        (
            "v/commit_audit[system_id='x']/time_committed/value",
            "commit_audit",
        ),
        ("v/uid[value='x']/value", "uid"),
        ("vo[uid/value='x']/uid/value", "vo"),
        ("vo/owner_id[id/value='x']/id/value", "owner_id"),
        ("e[ehr_id/value='x']/ehr_id/value", "e"),
        ("e[ehr_id/value='x']/ehr_status/uid/value", "e"),
        ("e/ehr_id[value='x']/value", "ehr_id"),
        ("e/time_created[value>'2020']/value", "time_created"),
        ("e/ehr_status[uid/value='x']/uid/value", "ehr_status"),
    ] {
        for query in [
            format!("SELECT {path} {versions}"),
            format!("SELECT c/uid/value {versions} WHERE {path} = '2020'"),
            format!("SELECT c/uid/value {versions} ORDER BY {path}"),
        ] {
            assert_eq!(
                refused_predicate(&query).as_deref(),
                Some(named),
                "{query} names the refused predicate"
            );
        }
    }
    for (from, named) in [
        ("EHR e[ehr_id[value='x']/value='y']", "ehr_id"),
        ("EHR e[system_id/value=ehr_id[value='x']/value]", "ehr_id"),
        ("EHR e[ehr_status/uid/value='x']", "ehr_status/uid/value"),
        (
            "EHR e CONTAINS VERSION v[commit_audit[system_id='x']/system_id='y'] \
             CONTAINS COMPOSITION c",
            "commit_audit",
        ),
        (
            "EHR e CONTAINS VERSIONED_OBJECT vo[uid/value='x'] CONTAINS COMPOSITION c",
            "VERSIONED_OBJECT",
        ),
    ] {
        assert_eq!(
            refused_predicate(&format!("SELECT e/ehr_id/value FROM {from}")).as_deref(),
            Some(named),
            "{from}"
        );
    }
    let nested = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                  WHERE EXISTS c/context/participations[performer[name='x']/name='y']";
    assert!(
        matches!(
            statement(nested),
            Err(AqlError::Analysis(AnalysisError::TypeMismatch(_)))
        ),
        "a predicate inside a predicate"
    );
}

/// A path on the right-hand side of a predicate that the class does not have, or
/// that holds a predicate itself, is refused by name (#8499).
#[test]
fn a_path_operand_the_class_does_not_have_is_refused_by_name() {
    let versions = "SELECT c/uid/value FROM EHR e \
                    CONTAINS VERSION v[uid/value=commit_audit/nonsense] CONTAINS COMPOSITION c";
    let elements = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c CONTAINS ELEMENT el";
    for (query, named) in [
        (
            format!("{elements}[value/magnitude>value/nonsense]"),
            "`nonsense`",
        ),
        (
            format!("{elements}[value/magnitude>value[precision=1]/precision]"),
            "a predicate on a step inside another predicate",
        ),
        (
            "SELECT e/ehr_id/value FROM EHR e[ehr_id/value=nonsense/value]".to_owned(),
            "`nonsense/value`",
        ),
        (versions.to_owned(), "`commit_audit/nonsense`"),
    ] {
        let refusal = statement(&query).expect_err(&query).to_string();
        assert!(refusal.contains(named), "{query}: {refusal}");
    }
}

/// A `VERSION` below a `FOLDER` is read among the versions of the `FOLDER`'s EHR,
/// which the statement enters by a key; the reference itself is a text.
#[test]
fn a_version_below_a_folder_is_read_in_its_ehr() {
    for contained in [
        "NOT CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
        "CONTAINS ((VERSION v CONTAINS COMPOSITION c) OR ELEMENT el)",
        "CONTAINS VERSION v CONTAINS (COMPOSITION c AND COMPOSITION d)",
    ] {
        let sql = answered(&format!(
            "SELECT f/name/value FROM EHR e CONTAINS FOLDER f {contained}"
        ));
        assert!(
            sql.contains(r#""ehr_id" = "n1"."ehr_id""#),
            "{contained}: {sql}"
        );
    }
}

/// The refusal of a predicate on a `VERSIONED_OBJECT` or an `ehr_status` names
/// a condition the server answers (#8492).
#[test]
fn the_refusal_names_a_condition_that_is_answered() {
    let versions = "FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS COMPOSITION c";
    for (refused, way, from) in [
        (
            "SELECT c/uid/value FROM EHR e CONTAINS VERSIONED_OBJECT vo[uid/value='x'] \
             CONTAINS COMPOSITION c",
            "WHERE vo/uid/value = $uid",
            versions,
        ),
        (
            "SELECT e/ehr_status[uid/value='x']/uid/value FROM EHR e",
            "WHERE e/ehr_status/uid/value = $uid",
            "FROM EHR e",
        ),
    ] {
        let message = statement(refused).expect_err("a refusal").to_string();
        assert!(message.contains(way), "{message}");
        answered(&format!(
            "SELECT e/ehr_id/value {from} {}",
            way.replace("$uid", "'x'")
        ));
    }
}

/// What the refused predicate of `aql` stands on.
fn refused_predicate(aql: &str) -> Option<String> {
    match statement(aql) {
        Err(AqlError::Feature(AqlFeatureError::UnsupportedPathPredicate(named))) => Some(named),
        _ => None,
    }
}

/// An EHR path the RM does not define is refused in a path and in a class
/// predicate, its whole path named (RM ehr §EHR Class).
#[test]
fn an_unknown_path_below_an_ehr_attribute_is_refused() {
    for path in [
        "ehr_id/nonsense",
        "ehr_id/value/value",
        "system_id/nonsense",
        "time_created/value/nonsense",
    ] {
        for query in [
            format!("SELECT e/{path} FROM EHR e"),
            format!("SELECT e/ehr_id/value FROM EHR e[{path}='2020']"),
        ] {
            assert!(
                matches!(
                    statement(&query),
                    Err(AqlError::Analysis(AnalysisError::UnresolvableAttribute { attribute, .. }))
                        if attribute == path
                ),
                "{query}"
            );
        }
    }
    answered("SELECT e/ehr_id, e/time_created, e/system_id FROM EHR e");
}

/// `SELECT DISTINCT` keeps one row of equal cells, whatever their sort keys, and
/// orders the rows by the value, never by the cell's jsonb (#8491, QUERY master03
/// §DISTINCT, §ORDER BY).
#[test]
fn a_distinct_orders_by_the_value() {
    let from = "FROM EHR e CONTAINS COMPOSITION c";
    let time = "c/context/start_time/value";
    let sql = answered(&format!(
        "SELECT DISTINCT c/name/value, {time} {from} ORDER BY {time} DESC"
    ));
    assert!(
        sql.contains(r#"SELECT DISTINCT ON ("col0", "col1") * FROM (SELECT DISTINCT "#)
            && sql
                .contains(r#") AS "dr" ORDER BY "col0" ASC, "col1" ASC, "ord_k_0" DESC) AS "dc""#),
        "the rows are distinct over the cells alone: {sql}"
    );
    assert!(
        sql.contains(r#"ORDER BY "ord_k_0" DESC, "col0" ASC, "col1" ASC"#),
        "the value sorts, and rows whose keys tie have an order: {sql}"
    );
    let plain = answered(&format!("SELECT DISTINCT c/name/value {from}"));
    assert!(
        plain.contains("SELECT DISTINCT") && !plain.contains("ord_k_"),
        "without an order there is no sort key: {plain}"
    );
    // The whole EHR_STATUS is one cell however many compositions its EHR holds.
    for order in ["", " ORDER BY e/ehr_status"] {
        let whole = answered(&format!("SELECT DISTINCT e/ehr_status {from}{order}"));
        let rows = crate::served_q::query_text(&whole);
        assert!(
            !rows.contains(r#"AS "served_"#) && !rows.contains(r#"AS "access_"#),
            "no column but a cell and its key tells two rows apart: {rows}"
        );
    }
    // What stands below an object is read where DISTINCT compares one, and nowhere else (#8637).
    let below = "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o CONTAINS ELEMENT el";
    for (columns, walks) in [
        ("DISTINCT o", 1),
        ("DISTINCT c/context, o", 2),
        ("COUNT(DISTINCT o)", 1),
        ("COUNT(DISTINCT o/data)", 1),
        ("o", 0),
        ("COUNT(o)", 0),
        ("DISTINCT c", 0),
        ("COUNT(DISTINCT c)", 0),
        ("DISTINCT e/ehr_status", 0),
        ("DISTINCT el/value, c/name/value", 0),
        ("COUNT(DISTINCT el/value/magnitude)", 0),
    ] {
        let sql = answered(&format!("SELECT {columns} {below}"));
        assert_eq!(
            sql.matches("WITH RECURSIVE").count(),
            walks,
            "{columns}: {sql}"
        );
    }
    let unselected = statement(&format!(
        "SELECT DISTINCT c/name/value {from} ORDER BY {time}"
    ));
    assert!(matches!(
        unselected,
        Err(AqlError::Analysis(AnalysisError::DistinctOrderByUnselected))
    ));
}

/// A function beside a value or in an argument of another kind is refused
/// before the statement runs (#8496, QUERY master03 §Functions, the argument
/// and result types).
#[test]
fn a_function_of_another_kind_is_refused_by_name() {
    let magnitude = "o/data/events/data/items/value/magnitude";
    for (condition, named) in [
        (format!("{magnitude} = CONCAT(c/name/value, 'x')"), "CONCAT"),
        ("ABS(c/name/value) = 1".to_owned(), "a path in ABS"),
        ("ABS(CONCAT(c/name/value, '1')) = 1".to_owned(), "CONCAT"),
        ("ABS(c/context/start_time) = 1".to_owned(), "a path in ABS"),
        (
            "c/context/start_time/value > LENGTH(c/name/value)".to_owned(),
            "LENGTH",
        ),
        (
            "CONTAINS(c/name/value, 'x') = LENGTH(c/name/value)".to_owned(),
            "LENGTH",
        ),
        (
            "LENGTH(c/name/value) = CONCAT(c/name/value, 'x')".to_owned(),
            "CONCAT",
        ),
        (
            "CONCAT(c/name/value, 'x') = LENGTH(c/name/value)".to_owned(),
            "CONCAT",
        ),
        (
            "v/commit_audit/is_pending = CURRENT_DATE()".to_owned(),
            "CURRENT_DATE",
        ),
    ] {
        let query = format!("SELECT c/uid/value {FROM} WHERE {condition}");
        assert!(
            matches!(
                statement(&query),
                Err(AqlError::Sql(SqlError::MismatchedKind { what, .. })) if what == named
            ),
            "{condition} names {named}"
        );
    }
    let committer = format!("SELECT c/uid/value {FROM} WHERE v/commit_audit/committer = 'x'");
    assert!(
        matches!(
            statement(&committer),
            Err(AqlError::Sql(SqlError::Unsupported(_)))
        ),
        "a whole party has no value to compare"
    );
}

/// A text beside a number or a Boolean that writes none is refused before the
/// statement runs, and one that writes it compares (#8496, QUERY master03
/// §Built-in Types).
#[test]
fn a_text_that_writes_no_number_is_refused_unread() {
    let magnitude = "o/data/events/data/items/value/magnitude";
    let pending = "v/commit_audit/is_pending";
    let refused = |condition: &str| {
        matches!(
            statement(&format!("SELECT c/uid/value {FROM} WHERE {condition}")),
            Err(AqlError::Sql(SqlError::UncoercibleComparison { .. }))
        )
    };
    for text in [
        "two",
        "",
        "NaN",
        "infinity",
        "1e999999",
        "1e-999999",
        "0x10",
        " 5",
    ] {
        for left in ["LENGTH(c/name/value)", magnitude, "ABS(1)"] {
            assert!(refused(&format!("{left} = '{text}'")), "{left} = '{text}'");
        }
        let argument = format!("SUBSTRING(c/name/value, '{text}') = 'x'");
        assert!(refused(&argument), "{argument}");
    }
    for text in ["yes", "t", "1", ""] {
        for left in ["CONTAINS(c/name/value, 'x')", pending] {
            assert!(refused(&format!("{left} = '{text}'")), "{left} = '{text}'");
        }
    }
    for condition in [
        "LENGTH(c/name/value) = '2'".to_owned(),
        format!("{magnitude} > '-2.5e1'"),
        format!("{magnitude} = '0.0'"),
        format!("{pending} = 'TRUE'"),
    ] {
        answered(&format!("SELECT c/uid/value {FROM} WHERE {condition}"));
    }
}

/// A date-time compares with a date/time the calendar has (QUERY master03
/// §Dates and Times): a day no month has would keep no row without a word.
#[test]
fn a_date_time_is_compared_with_a_day_of_the_calendar() {
    for path in [
        "c/context/start_time",
        "c/context/start_time/value",
        "v/commit_audit/time_committed/value",
        "e/time_created/value",
    ] {
        let of =
            |condition: &str| statement(&format!("SELECT c/uid/value {FROM} WHERE {condition}"));
        for literal in [
            "2026-02-30",
            "2026-13-01",
            "2026-06-01T25:00:00",
            "2026-06-01T24:30",
            "104500",
        ] {
            for condition in [
                format!("{path} > '{literal}'"),
                format!("{path} matches {{'2026-06-01', '{literal}'}}"),
            ] {
                assert!(
                    matches!(
                        of(&condition),
                        Err(AqlError::Sql(SqlError::UncoercibleTemporal))
                    ),
                    "{condition}"
                );
            }
        }
        for literal in ["2026", "2026-06", "2028-02-29", "2026-06-01T10:30:00+02:00"] {
            let condition = format!("{path} > '{literal}'");
            assert!(of(&condition).is_ok(), "{condition}");
        }
    }
}
