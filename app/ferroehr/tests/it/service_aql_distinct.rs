// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `SELECT DISTINCT ... ORDER BY` over every kind of cell the planner selects,
//! executed against a real PostgreSQL (#8491, QUERY master03 §DISTINCT).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::aql_matches_anchor::person_born;
use crate::fixtures::{attestation_by, create_party, observation_composition, setup, uv};
use crate::service_aql_attestation::commit_with;
use crate::service_aql_values_by_class::{data_value, date_time, holding, ordinal, seeded, text};

/// The whole objects of the record, each a cell of its own however alike two are.
const OBJECTS: [&str; 5] = ["c", "c/context", "o", "o/data", "el"];

/// The other cells of the record.
const OF_THE_RECORD: [&str; 20] = [
    "el/value",
    "el/value/magnitude",
    "el/value/units",
    "o/subject_is_self",
    "c/uid",
    "c/uid/value",
    "c/name",
    "c/name/value",
    "c/language",
    "c/composer",
    "c/context/start_time",
    "c/context/start_time/value",
    "e",
    "e/ehr_id/value",
    "e/system_id/value",
    "e/time_created/value",
    "e/ehr_status",
    "e/ehr_status/uid/value",
    "e/ehr_status/is_queryable",
    "e/ehr_status/subject/external_ref/id/value",
];

/// The cells of the version, its audit and its attestations.
const OF_THE_VERSION: [&str; 9] = [
    "v",
    "v/uid/value",
    "v/contribution/id/value",
    "v/commit_audit/time_committed/value",
    "v/commit_audit/change_type/value",
    "v/commit_audit/committer/name",
    "v/attestations",
    "v/attestations/reason/value",
    "v/attestations/is_pending",
];

/// The rows `aql` answers in `ehr`, or over the population.
async fn answered(svc: &FerroEhrService, ehr: Option<EhrId>, aql: &str) -> Vec<String> {
    let request = AqlQueryRequest {
        ehr_ids: ehr.into_iter().collect(),
        ..AqlQueryRequest::default()
    };
    svc.execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(Value::to_string)
        .collect()
}

/// Asserts that the distinct rows of `cell`, sorted by it, are the rows of the
/// plain query, whole and page by page, and how many they are: one a value, or
/// `objects` where the cell is a whole object.
async fn holds_each_once(
    svc: &FerroEhrService,
    ehr: Option<EhrId>,
    (cell, objects): (&str, Option<usize>),
    from: &str,
) {
    let unsorted = answered(svc, ehr, &format!("SELECT DISTINCT {cell} {from}")).await;
    for direction in ["", " DESC"] {
        let query = format!("{cell} {from} ORDER BY {cell}{direction}");
        let plain: BTreeSet<String> = answered(svc, ehr, &format!("SELECT {query}"))
            .await
            .into_iter()
            .collect();
        let distinct = answered(svc, ehr, &format!("SELECT DISTINCT {query}")).await;
        let count = objects.unwrap_or(plain.len());
        assert_eq!(distinct.len(), count, "{query}: {distinct:?}");
        assert_eq!(unsorted.len(), count, "{cell} {from}: {unsorted:?}");
        assert_eq!(
            distinct.iter().cloned().collect::<BTreeSet<_>>(),
            plain,
            "{query}"
        );
        let mut paged = Vec::new();
        for offset in 0..distinct.len() {
            let page = format!("SELECT DISTINCT {query} LIMIT 1 OFFSET {offset}");
            paged.extend(answered(svc, ehr, &page).await);
        }
        assert_eq!(paged, distinct, "the pages of {query}");
    }
}

/// A cell of one column, of several, and one put together from the parts of a
/// row each keep their distinct values under an `ORDER BY`.
#[tokio::test]
async fn every_kind_of_cell_is_distinct_and_sorted() {
    let (_db, svc, ehr) = setup().await;
    for (name, magnitude, reason) in [
        ("same", 1.0, "review"),
        ("same", 1.0, "review"),
        ("other", 2.0, "authorisation"),
    ] {
        commit_with(
            &svc,
            ehr,
            observation_composition(name, magnitude),
            json!([attestation_by("reviewer", reason, true)]),
        )
        .await;
    }
    let content = "COMPOSITION c CONTAINS OBSERVATION o CONTAINS ELEMENT el";
    let plain = format!("FROM EHR e CONTAINS {content}");
    let versioned = format!("FROM EHR e CONTAINS VERSION v CONTAINS {content}");
    for scope in [Some(ehr), None] {
        let objects = OBJECTS.map(|cell| (cell, Some(3)));
        for cell in objects
            .into_iter()
            .chain(OF_THE_RECORD.map(|cell| (cell, None)))
        {
            holds_each_once(&svc, scope, cell, &plain).await;
            holds_each_once(&svc, scope, cell, &versioned).await;
        }
        for cell in OF_THE_VERSION.map(|cell| (cell, None)) {
            holds_each_once(&svc, scope, cell, &versioned).await;
        }
    }
    let names = answered(
        &svc,
        Some(ehr),
        &format!("SELECT DISTINCT c/name/value {plain} ORDER BY c/name/value"),
    )
    .await;
    assert_eq!(names, [r#"["other"]"#, r#"["same"]"#]);
}

/// Values of several classes with one text are one cell, and its row stands where
/// the first of them does in the order asked for: a `DISTINCT` drops the repeats
/// of the plain query and changes no order.
#[tokio::test]
async fn one_text_of_several_classes_is_one_row() {
    let (_db, svc) = crate::fixtures::service().await;
    let dated = |class: &str, value: &str| holding(class, data_value(class, &json!(value)));
    let ehr = seeded(
        &svc,
        vec![
            dated("DV_DATE", "2026-06-01"),
            dated("DV_TEXT", "2026-06-01"),
            holding("DV_DATE_TIME", date_time("2026-06-01")),
            dated("DV_DATE", "2026"),
            dated("DV_TIME", "2026"),
            dated("DV_TEXT", "2026"),
            holding("DV_ORDINAL", ordinal(10)),
            holding("DV_TEXT", text("10")),
            holding("DV_TEXT", text("beta")),
        ],
    )
    .await;
    let from = "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o CONTAINS ELEMENT el";
    let cell = "el/value/value";
    for scope in [Some(ehr), None] {
        holds_each_once(&svc, scope, (cell, None), from).await;
        for (direction, want) in [
            (
                "ASC",
                [
                    r#"["2026"]"#,
                    r#"["2026-06-01"]"#,
                    "[10]",
                    r#"["10"]"#,
                    r#"["beta"]"#,
                ],
            ),
            (
                "DESC",
                [
                    r#"["beta"]"#,
                    r#"["2026-06-01"]"#,
                    r#"["2026"]"#,
                    r#"["10"]"#,
                    "[10]",
                ],
            ),
        ] {
            let query = format!("{cell} {from} ORDER BY {cell} {direction}");
            let distinct = answered(&svc, scope, &format!("SELECT DISTINCT {query}")).await;
            assert_eq!(distinct, want, "{query}");
            let mut seen = BTreeSet::new();
            let mut plain = answered(&svc, scope, &format!("SELECT {query}")).await;
            plain.retain(|row| seen.insert(row.clone()));
            assert_eq!(distinct, plain, "{query}");
        }
    }
}

/// The cells of a party are distinct and sorted as those of the record are.
#[tokio::test]
async fn every_kind_of_cell_of_a_party_is_distinct_and_sorted() {
    let (_db, svc, _ehr) = setup().await;
    for (name, birth) in [
        ("same", "1950-01-01"),
        ("same", "1950-01-01"),
        ("other", "1960-01-01"),
    ] {
        create_party(&svc, uv(&person_born(name, birth), "249", None))
            .await
            .expect("the person commits");
    }
    let birth = "p/details/items[at0001]/items[at0010]/value";
    for cell in [
        ("p", Some(3)),
        ("p/details", Some(3)),
        ("p/uid", None),
        ("p/uid/value", None),
        ("p/name", None),
        ("p/name/value", None),
        (birth, None),
    ] {
        holds_each_once(&svc, None, cell, "FROM PERSON p").await;
    }
}
