// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry by a value beside an archetype (`ferroehr::aql::sql::range`, #8473)
//! whatever the planner knows of the store, and in each scope a query runs in.
//!
//! The look asks the planner for its estimate, so statistics that are missing or
//! old may give it a wrong one. The tests hold that the rows are then still those
//! of the statement entered by the archetype, and that the entry taken reads no more
//! than the archetype would. AQL QUERY master03 §Containment and §Comparison
//! operators govern the answers; no openEHR spec governs access paths: our own
//! design.

use std::collections::BTreeMap;

use ferroehr::aql::sql::{EhrScopeKind, PreparedQuery};
use ferroehr::db::domain::DomainPools;
use ferroehr::ids::EhrId;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::{DEFAULT_SYSTEM_ID, FerroEhrService};
use serde_json::Value;
use sqlx::{Executor as _, PgPool};

use crate::aql_range_anchor::{date_time, event_holding, rows, timed_composition};
use crate::aql_range_beside_archetype::{
    MAGNITUDE, NAMED, OTHER, Statements, answers, entry, explained, quantity,
};
use crate::fixtures::{create_ehr, deleting, set_not_queryable, uv};
use crate::storage_plans::{analyze_as_autovacuum, render, scans};

/// What the planner knows of the store when the query arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// No statistics were ever taken.
    Nothing,
    /// Those of the first readings, all of the named archetype.
    Old,
    /// Those of the store as it is.
    Current,
}

/// Readings of the named archetype, with the magnitudes from 0 on.
const OF_NAMED: i32 = 60;
/// Readings of the other archetype, with the magnitudes from [`FROM_OTHER`] on.
const OF_OTHER: i32 = 180;
/// The first magnitude of the other archetype.
const FROM_OTHER: i32 = 1000;

/// A composition with one entry of `archetype` that holds `magnitude`.
fn reading(archetype: &str, magnitude: i32) -> Value {
    let mut body = timed_composition("reading", &date_time("2026-03-01T10:00:00Z", false), &[]);
    body["content"] = Value::Array(vec![entry(archetype, magnitude, None)]);
    body
}

/// Commits `body` to `ehr` and returns the uid of its version.
async fn committed(svc: &FerroEhrService, ehr: EhrId, body: &Value) -> String {
    svc.create_composition(ehr, uv(body, "249", None))
        .await
        .expect("commit a reading")
        .version_uid()
}

/// Takes the statistics of the store as autovacuum and the server's own refresh do.
async fn take_statistics(pool: &PgPool) {
    analyze_as_autovacuum(pool).await;
    ferroehr::db::parent_statistics::refresh_pools(&DomainPools::from_shared(pool))
        .await
        .expect("refresh the partitioned parents' statistics");
}

/// Keeps autovacuum from the store, so the statistics are those a case takes.
async fn without_autovacuum(pool: &PgPool) {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT format('%I.%I', n.nspname, c.relname) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = 'clinical' AND c.relkind = 'r' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("list the clinical tables");
    for table in tables {
        pool.execute(sqlx::AssertSqlSafe(format!(
            "ALTER TABLE {table} SET (autovacuum_enabled = false)"
        )))
        .await
        .expect("leave one table to the case");
    }
}

/// The rows of a query that selects one uid: `uids`, as `rows` renders them.
fn as_rows<'a>(uids: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut rows: Vec<String> = uids
        .into_iter()
        .map(|uid| serde_json::json!([uid]).to_string())
        .collect();
    rows.sort();
    rows
}

/// The query for the compositions of the named archetype `filter` keeps, sorted by
/// the value, and the count of them.
fn queries(filter: &str) -> [String; 2] {
    let from = format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{NAMED}]");
    [
        format!("SELECT c/uid/value {from} WHERE {filter} ORDER BY {MAGNITUDE}"),
        format!("SELECT COUNT(o) {from} WHERE {filter}"),
    ]
}

/// The buffers a statement reads, its second run, and the scans of its plan.
pub(crate) async fn buffers(pool: &PgPool, prepared: PreparedQuery) -> (f64, String) {
    explained(pool, &prepared.sql, prepared.values.clone()).await;
    let plan = explained(pool, &prepared.sql, prepared.values).await;
    let read = ["/0/Plan/Shared Hit Blocks", "/0/Plan/Shared Read Blocks"]
        .into_iter()
        .map(|member| {
            plan.pointer(member)
                .and_then(Value::as_f64)
                .expect("the plan reports its buffers")
        })
        .sum();
    (read, render(&scans(&plan)))
}

/// Whatever the statistics say, the executor answers the readings the condition
/// keeps, both entries answer the same, the entry it takes reads no more than the
/// archetype, and a range that holds more rows than the archetype is not entered by.
#[tokio::test]
async fn the_answer_is_the_same_whatever_the_planner_knows() {
    for known in [Known::Nothing, Known::Old, Known::Current] {
        let (db, svc) = crate::fixtures::service().await;
        let pool = db.pool();
        without_autovacuum(&pool).await;
        let ehr = create_ehr(&svc).await;
        let mut named = Vec::new();
        for magnitude in 0..OF_NAMED {
            named.push(committed(&svc, ehr, &reading(NAMED, magnitude)).await);
            if known == Known::Old && magnitude == 39 {
                take_statistics(&pool).await;
            }
        }
        for index in 0..OF_OTHER {
            committed(&svc, ehr, &reading(OTHER, FROM_OTHER + index)).await;
        }
        if known == Known::Current {
            take_statistics(&pool).await;
        }
        let taken: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stats \
             WHERE schemaname = 'clinical' AND tablename = 'node_hot'",
        )
        .fetch_one(&pool)
        .await
        .expect("count the statistics of the node table");
        assert_eq!(taken == 0, known == Known::Nothing, "{known:?}: {taken}");

        // The condition, the magnitudes of the named archetype it keeps, and whether
        // the statement enters by the value: `None` where no statistics, or those of
        // another store, decide it.
        let guessed = |entered| (known != Known::Nothing).then_some(entered);
        for (filter, kept, entered) in [
            (format!("{MAGNITUDE} = 7"), 7..8, guessed(true)),
            (format!("{MAGNITUDE} = 5000"), 0..0, guessed(true)),
            // Nearly every reading of the archetype, and every one of the others.
            (format!("{MAGNITUDE} >= 1"), 1..60, Some(false)),
            (format!("{MAGNITUDE} >= 0"), 0..60, Some(false)),
            // One of the archetype, and every one of the others.
            (format!("{MAGNITUDE} >= 59"), 59..60, Some(false)),
            // Nearly every reading of the archetype alone.
            (format!("{MAGNITUDE} < 55"), 0..55, Some(false)),
        ] {
            let expected = &named[kept];
            let [page, count] = queries(&filter);
            for aql in [&page, &count] {
                let statements = Statements::of(aql);
                assert_eq!(statements.looks(), 1, "{known:?}: {aql}");
                let chosen = statements.entered(&pool).await;
                if let Some(entered) = entered {
                    assert_eq!(chosen, entered, "{known:?}: {aql}");
                }
                let (plain, before) = buffers(&pool, statements.by_archetype()).await;
                let (taken, after) = if chosen {
                    buffers(&pool, statements.by_value()).await
                } else {
                    (plain, before.clone())
                };
                assert!(
                    taken <= plain * 1.1,
                    "{known:?}: {aql} reads {taken} buffers, {plain} by the archetype:\n\
                     {after}\nby the archetype:\n{before}"
                );
                assert_eq!(
                    answers(&pool, statements.by_value()).await,
                    answers(&pool, statements.by_archetype()).await,
                    "{known:?}: {aql}: the entry changes no row"
                );
            }
            assert_eq!(
                rows(&svc, &page, BTreeMap::new()).await,
                as_rows(expected),
                "{known:?}: {page}"
            );
            assert_eq!(
                rows(&svc, &count, BTreeMap::new()).await,
                [format!("[{}]", expected.len())],
                "{known:?}: {count}"
            );
        }
    }
}

/// Statistics of a time when every reading was of the named archetype expect it
/// everywhere. A range that holds half of its rows is then few to the planner, and
/// the look still finds that the archetype has too few rows for it.
#[tokio::test]
async fn old_statistics_make_no_rare_archetype_frequent() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    for magnitude in 0..OF_NAMED {
        committed(&svc, ehr, &reading(NAMED, magnitude)).await;
    }
    take_statistics(&pool).await;
    for index in 0..OF_NAMED * 6 {
        committed(&svc, ehr, &reading(OTHER, FROM_OTHER + index)).await;
    }
    for (kept, entered) in [(30, false), (16, false), (15, true), (1, true)] {
        for aql in queries(&format!("{MAGNITUDE} < {kept}")) {
            let statements = Statements::of(&aql);
            let looked = statements.looked(&pool).await;
            assert_eq!(
                looked.len(),
                2,
                "{aql}: the planner expects few rows of the range, so both are read"
            );
            assert_eq!(statements.entered(&pool).await, entered, "{aql}");
        }
    }
}

/// A store of three readings is read by the archetype, and answers right.
#[tokio::test]
async fn a_small_store_is_read_by_the_archetype() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let [page, count] = queries(&format!("{MAGNITUDE} = 1"));
    assert_eq!(
        rows(&svc, &page, BTreeMap::new()).await,
        Vec::<String>::new(),
        "an empty store"
    );
    let ehr = create_ehr(&svc).await;
    let mut named = Vec::new();
    for magnitude in 0..3 {
        named.push(committed(&svc, ehr, &reading(NAMED, magnitude)).await);
    }
    take_statistics(&pool).await;
    assert!(
        !Statements::of(&page).entered(&pool).await,
        "three rows leave nothing to win"
    );
    assert_eq!(
        rows(&svc, &page, BTreeMap::new()).await,
        as_rows([&named[1]])
    );
    assert_eq!(rows(&svc, &count, BTreeMap::new()).await, ["[1]"]);
}

/// The uids `aql` answers over `ehr_ids`, scoped as `kind`, sorted.
async fn scoped(
    svc: &FerroEhrService,
    aql: &str,
    ehr_ids: &[EhrId],
    kind: EhrScopeKind,
) -> Vec<String> {
    let request = AqlQueryRequest {
        ehr_ids: ehr_ids.to_vec(),
        ehr_scope_kind: kind,
        ..AqlQueryRequest::default()
    };
    let result = svc
        .execute_aql(aql, None, &request)
        .await
        .expect("the scoped query runs")
        .result_set
        .to_value()
        .expect("the result set renders");
    let mut rows: Vec<String> = result["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .map(Value::to_string)
        .collect();
    rows.sort();
    rows
}

/// An entered statement reads the latest version of an object that is not deleted,
/// in an EHR that population queries include, and a scope of EHRs reads its own
/// readings alone.
#[tokio::test]
async fn an_entered_statement_keeps_the_version_and_the_scope() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let [first, second, withheld] = [
        create_ehr(&svc).await,
        create_ehr(&svc).await,
        create_ehr(&svc).await,
    ];
    for magnitude in 0..60 {
        committed(&svc, first, &reading(NAMED, magnitude)).await;
    }
    let of_first = committed(&svc, first, &reading(NAMED, 500)).await;
    let of_second = committed(&svc, second, &reading(NAMED, 500)).await;
    let of_withheld = committed(&svc, withheld, &reading(NAMED, 500)).await;
    set_not_queryable(&svc, withheld).await;
    // An earlier version alone holds the value, the latest alone, a deleted one.
    let mut changed = Vec::new();
    for (before, after) in [(500, 7), (7, 500)] {
        let created = svc
            .create_composition(first, uv(&reading(NAMED, before), "249", None))
            .await
            .expect("commit the first version");
        let tip = created.version_uid();
        let updated = svc
            .update_composition(
                first,
                created.vo_id,
                uv(&reading(NAMED, after), "251", Some(&tip)),
            )
            .await
            .expect("commit the second version");
        changed.push(updated.version_uid());
    }
    let deleted = committed(&svc, first, &reading(NAMED, 500)).await;
    svc.delete_composition(
        first,
        &deleted.parse().expect("a version uid"),
        deleting(None),
        &ferroehr::service::ehr::scope::Unscoped,
    )
    .await
    .expect("delete a reading");
    take_statistics(&pool).await;

    let [page, _] = queries(&format!("{MAGNITUDE} = 500"));
    let statements = Statements::of(&page);
    assert!(
        statements.entered(&pool).await,
        "few readings hold the value"
    );
    assert_eq!(
        answers(&pool, statements.by_value()).await,
        answers(&pool, statements.by_archetype()).await,
        "the entry changes no row"
    );
    assert!(changed[1].ends_with(&format!("::{DEFAULT_SYSTEM_ID}::2")));
    let named = EhrScopeKind::Named;
    for (what, ehr_ids, kind, expected) in [
        (
            "the population",
            vec![],
            named,
            vec![&of_first, &changed[1], &of_second],
        ),
        ("one EHR", vec![first], named, vec![&of_first, &changed[1]]),
        ("another EHR", vec![second], named, vec![&of_second]),
        (
            "an EHR named that population queries leave out",
            vec![withheld],
            named,
            vec![&of_withheld],
        ),
        (
            "a subset of the population",
            vec![second, withheld],
            EhrScopeKind::PopulationSubset,
            vec![&of_second],
        ),
    ] {
        assert_eq!(
            scoped(&svc, &page, &ehr_ids, kind).await,
            as_rows(expected),
            "{what}"
        );
    }
    let pinned = page.replace(
        " WHERE ",
        &format!(" WHERE e/ehr_id/value = '{}' AND ", second.0),
    );
    assert_eq!(
        scoped(&svc, &pinned, &[], named).await,
        as_rows([&of_second]),
        "an EHR the query names itself"
    );
}

/// Where the path of the condition binds more than one event of an entry, both
/// entries judge the same one and answer each entry as often.
#[tokio::test]
async fn an_entry_with_several_events_is_judged_alike() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let ehr = create_ehr(&svc).await;
    let at = "2026-03-01T10:00:00Z";
    for magnitudes in [[7, 500], [500, 7], [500, 500], [500, 600], [7, 8]] {
        let events =
            magnitudes.map(|magnitude| event_holding(at, false, false, &quantity(magnitude)));
        let body = timed_composition("several", &date_time(at, false), &events);
        committed(&svc, ehr, &body).await;
    }
    for filter in [
        format!("{MAGNITUDE} > 100"),
        format!("{MAGNITUDE} = 500"),
        format!("{MAGNITUDE} < 100"),
        format!("{MAGNITUDE} > 7 AND {MAGNITUDE} < 550"),
    ] {
        let [page, count] = queries(&filter);
        for aql in [
            page,
            count,
            format!(
                "SELECT c/uid/value, {MAGNITUDE} FROM EHR e \
             CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{NAMED}] \
             WHERE {filter} ORDER BY {MAGNITUDE}"
            ),
        ] {
            let statements = Statements::of(&aql);
            assert_eq!(
                answers(&pool, statements.by_value()).await,
                answers(&pool, statements.by_archetype()).await,
                "{aql}"
            );
        }
    }
}

/// The buffers of what the executor runs for `statements` over `pool`, the looks and
/// the statement, and those of the statement entered by the archetype.
async fn beside_the_archetype(pool: &PgPool, statements: &Statements) -> (f64, f64) {
    let read = |plan: &Value| -> f64 {
        ["/0/Plan/Shared Hit Blocks", "/0/Plan/Shared Read Blocks"]
            .into_iter()
            .filter_map(|member| plan.pointer(member).and_then(Value::as_f64))
            .sum()
    };
    let mut looks = 0.0;
    for (sql, values) in statements.looked(pool).await {
        looks += read(&explained(pool, &sql, values).await);
    }
    let (by_archetype, _) = buffers(pool, statements.by_archetype()).await;
    let statement = if statements.entered(pool).await {
        buffers(pool, statements.by_value()).await.0
    } else {
        by_archetype
    };
    (looks + statement, by_archetype)
}

/// Beside a rare archetype a look at an at-code that the whole store shares reads as
/// few rows of it as the archetype allows, whatever else the step names: it counts the
/// rows it visits, and a name no row has would keep none of them.
#[tokio::test]
async fn a_name_beside_the_at_code_lets_no_look_read_the_store() {
    const RARE: i32 = 40;
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    for magnitude in 0..RARE {
        committed(&svc, ehr, &reading(NAMED, magnitude)).await;
    }
    for index in 0..RARE * 20 {
        committed(&svc, ehr, &reading(OTHER, FROM_OTHER + index)).await;
    }
    take_statistics(&pool).await;
    let time = "o/data[at0001]/events[at0002]/time/value";
    for (filter, kept) in [
        (format!("{MAGNITUDE} > 0"), RARE - 1),
        (
            format!("{} > 0", MAGNITUDE.replace("at0004", "at0004, 'nobody'")),
            0,
        ),
        (
            format!("{} > 0", MAGNITUDE.replace("at0004", "at0004, 'note'")),
            RARE - 1,
        ),
        (
            format!(
                "{} > '2026-01-01'",
                time.replace("at0002", "at0002, 'nobody'")
            ),
            0,
        ),
    ] {
        for aql in queries(&filter) {
            let statements = Statements::of(&aql);
            assert_eq!(statements.looks(), 1, "{aql}");
            assert!(!statements.entered(&pool).await, "{aql}");
            let (read, by_archetype) = beside_the_archetype(&pool, &statements).await;
            assert!(
                read <= by_archetype * 1.05,
                "{aql} reads {read} buffers with its look, {by_archetype} by the archetype"
            );
        }
        let [_, count] = queries(&filter);
        assert_eq!(
            rows(&svc, &count, BTreeMap::new()).await,
            [format!("[{kept}]")],
            "{count}"
        );
    }
}

/// [`reading`] of the named archetype in `units`.
fn reading_in(magnitude: i32, units: &str) -> Value {
    let mut body = reading(NAMED, magnitude);
    *body
        .pointer_mut("/content/0/data/events/0/data/items/0/value/units")
        .expect("the reading states its units") = Value::from(units);
    body
}

/// A magnitude in stated units, as "creatinine above 300 umol/L" is asked, enters by the
/// value: the units are tested on the row that holds the magnitude, and a reading in
/// other units, of another node or of another event is judged as without the entry.
#[tokio::test]
async fn a_magnitude_in_its_units_enters_by_the_value() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    for magnitude in 0..200 {
        committed(&svc, ehr, &reading_in(magnitude, "umol/L")).await;
    }
    let mut high = Vec::new();
    for magnitude in [301, 302, 303] {
        high.push(committed(&svc, ehr, &reading_in(magnitude, "umol/L")).await);
    }
    let other = committed(&svc, ehr, &reading_in(400, "mg/dL")).await;
    // One event holds the magnitude and the other the units: no single value is both.
    let at = "2026-03-01T10:00:00Z";
    let mut events =
        [500, 7].map(|magnitude| event_holding(at, false, false, &quantity(magnitude)));
    *events[1]
        .pointer_mut("/data/items/0/value/units")
        .expect("the event states its units") = Value::from("umol/L");
    committed(
        &svc,
        ehr,
        &timed_composition("two events", &date_time(at, false), &events),
    )
    .await;
    take_statistics(&pool).await;

    let units = MAGNITUDE.replace("/magnitude", "/units");
    for (filter, expected) in [
        (
            format!("{MAGNITUDE} > 300 AND {units} = 'umol/L'"),
            high.clone(),
        ),
        (
            format!("{units} = 'umol/L' AND {MAGNITUDE} > 300 AND {MAGNITUDE} < 303"),
            high[..2].to_vec(),
        ),
        (
            format!("{MAGNITUDE} > 300 AND {units} matches {{'umol/L', 'mg/dL'}}"),
            high.iter().chain([&other]).cloned().collect(),
        ),
        (format!("{MAGNITUDE} > 300 AND {units} = 'kPa'"), Vec::new()),
        (
            format!("{MAGNITUDE} > 300 AND {units} = 'umol/L' AND {units} = 'mg/dL'"),
            Vec::new(),
        ),
    ] {
        let [page, count] = queries(&filter);
        for aql in [&page, &count] {
            let statements = Statements::of(aql);
            assert!(statements.entered(&pool).await, "{aql}");
            assert_eq!(
                answers(&pool, statements.by_value()).await,
                answers(&pool, statements.by_archetype()).await,
                "{aql}: the entry changes no row"
            );
            let (read, before) = beside_the_archetype(&pool, &statements).await;
            // Units no reading has are an entry of their own that reads next to nothing.
            let most = if expected.is_empty() {
                before + 40.0
            } else {
                before / 2.0
            };
            assert!(
                read < most,
                "{aql} reads {read} buffers with its look, {before} without the entry"
            );
        }
        assert_eq!(
            rows(&svc, &page, BTreeMap::new()).await,
            as_rows(&expected),
            "{page}"
        );
    }
}
