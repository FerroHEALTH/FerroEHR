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

/// The whole objects of the record. A composition carries its `uid`, so each is a
/// value of its own; an object below it is the value of all it holds, wherever it
/// stands.
const OBJECTS: [(&str, Option<usize>); 5] = [
    ("c", Some(3)),
    ("c/context", None),
    ("o", Some(2)),
    ("o/data", Some(2)),
    ("el", Some(2)),
];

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
/// plain query, whole and page by page, and how many they are: one a value, and
/// `objects` where it says so.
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
        for cell in OBJECTS
            .into_iter()
            .chain(OF_THE_RECORD.map(|cell| (cell, None)))
        {
            holds_each_once(&svc, scope, cell, &plain).await;
            holds_each_once(&svc, scope, cell, &versioned).await;
        }
        for (cell, objects) in OBJECTS {
            for from in [&plain, &versioned] {
                let counted = answered(
                    &svc,
                    scope,
                    &format!("SELECT COUNT(DISTINCT {cell}) {from}"),
                )
                .await;
                let distinct =
                    answered(&svc, scope, &format!("SELECT DISTINCT {cell} {from}")).await;
                assert_eq!(counted, [format!("[{}]", distinct.len())], "{cell} {from}");
                assert!(
                    objects.is_none_or(|count| count == distinct.len()),
                    "{cell}"
                );
            }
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
        ("p/details", Some(2)),
        ("p/uid", None),
        ("p/uid/value", None),
        ("p/name", None),
        ("p/name/value", None),
        (birth, None),
    ] {
        holds_each_once(&svc, None, cell, "FROM PERSON p").await;
    }
}

/// Two objects are one value when all they hold is equal, and only then: what
/// differs far below the object's own row tells them apart, and the
/// place it stands does not.
#[tokio::test]
async fn a_whole_object_is_compared_by_all_it_holds() {
    let (_db, svc, ehr) = setup().await;
    let other = crate::fixtures::create_ehr(&svc).await;
    for (ehr, name, magnitude) in [
        (ehr, "first", 120.0),
        (ehr, "second", 140.0),
        (other, "third", 120.0),
    ] {
        crate::service_aql_version_containment::commit(&svc, ehr, name, magnitude).await;
    }
    let from = "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o CONTAINS ELEMENT el";
    for (scope, want) in [(Some(ehr), 2), (Some(other), 1), (None, 2)] {
        for cell in ["o", "o/data", "o/data/events", "el"] {
            let counted = format!("SELECT COUNT(DISTINCT {cell}) {from}");
            assert_eq!(
                answered(&svc, scope, &counted).await,
                [format!("[{want}]")],
                "{counted} in {scope:?}"
            );
            let kept = answered(&svc, scope, &format!("SELECT DISTINCT {cell} {from}")).await;
            assert_eq!(kept.len(), want, "{cell} in {scope:?}: {kept:?}");
        }
    }
    // Beside another cell the pair is compared, and the page is one of the distinct rows.
    let pairs = format!("SELECT DISTINCT o, el/value/magnitude {from}");
    assert_eq!(answered(&svc, None, &pairs).await.len(), 2);
    for (offset, magnitude) in [(0, "140"), (1, "120")] {
        let page = format!("{pairs} ORDER BY el/value/magnitude DESC LIMIT 1 OFFSET {offset}");
        let rows = answered(&svc, None, &page).await;
        let [row] = rows.as_slice() else {
            panic!("{page}: {rows:?}");
        };
        let cells: Value = serde_json::from_str(row).expect("a row");
        assert!(cells[1].to_string().starts_with(magnitude), "{page}: {row}");
        assert_eq!(cells[0]["_type"], "OBSERVATION", "{page}: {row}");
    }
    let named = format!("SELECT DISTINCT o, c/name/value {from}");
    assert_eq!(answered(&svc, None, &named).await.len(), 3);
}

/// A `FOLDER` below another is compared by all it holds, and the root of a
/// directory by its version.
#[tokio::test]
async fn a_nested_folder_is_compared_by_all_it_holds() {
    let (_db, svc, ehr) = setup().await;
    let holding = |name: &str, below: &str| {
        let mut holder = crate::fixtures::folder(name);
        holder["folders"] = json!([crate::fixtures::folder(below)]);
        holder
    };
    let mut root = crate::fixtures::folder("root");
    root["folders"] = json!([
        holding("ward", "x"),
        holding("ward", "y"),
        holding("clinic", "x")
    ]);
    Box::pin(svc.create_directory(ehr, uv(&root, "249", None)))
        .await
        .expect("the directory is created");
    let from = "FROM EHR e CONTAINS FOLDER f";
    // The root, the three it holds, and one each of "x" and "y".
    for scope in [Some(ehr), None] {
        assert_eq!(
            answered(&svc, scope, &format!("SELECT f {from}"))
                .await
                .len(),
            7
        );
        assert_eq!(
            answered(&svc, scope, &format!("SELECT DISTINCT f {from}"))
                .await
                .len(),
            6
        );
        assert_eq!(
            answered(&svc, scope, &format!("SELECT COUNT(DISTINCT f) {from}")).await,
            ["[6]"]
        );
    }
}
