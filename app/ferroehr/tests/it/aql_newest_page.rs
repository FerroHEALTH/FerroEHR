// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A page of the newest compositions over every EHR reads what its rows need,
//! however many compositions the store holds and however old its statistics are
//! (#8471), and answers what the statement that sorts the whole store answers.
//! No openEHR spec governs access paths: our own design.

use ferroehr::aql::ir::Params;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::Value;
use sqlx::{Executor as _, PgPool};

use crate::fixtures::{composition, create_ehr, deleting, object, service, set_not_queryable, uv};
use crate::latest_head_fan_out::grow;
use crate::storage_plans::{EXPLAIN, aql_sql_with, dated_composition, explain_tx, render, scans};

/// The query of a page, without its sort direction.
const PAGE: &str = "SELECT c/uid/value, c/context/start_time/value \
     FROM EHR e CONTAINS COMPOSITION c";

/// The same page of a query that names no EHR.
const UNNAMED: &str = "SELECT c/uid/value, c/context/start_time/value FROM COMPOSITION c";

/// The compositions of the small store and of the one grown from it.
const SMALL: u32 = 500;
const LARGE: u32 = 10_000;

/// The pages a page may read more in the large store: one more level in each
/// of the five indexes that find the three rows and the step of ten roots.
const DEEPER: f64 = 50.0;

/// The most pages the page of ten may read: for each root the row, its head, its
/// version, its EHR and its context, through an index of at most four levels, and
/// the revisions of the policy beside them.
const MOST: f64 = 300.0;

/// Commits a composition of `ehr` that starts at `start`, or one with no
/// context, and returns its version uid.
async fn commit(svc: &FerroEhrService, ehr: ferroehr::ids::EhrId, start: Option<&str>) -> String {
    let body = start.map_or_else(
        || composition("undated"),
        |start| dated_composition("dated", start),
    );
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .unwrap_or_else(|e| panic!("create_composition: {e:?}"))
        .version_uid()
}

/// Copies the one composition `vo` `copies` times with ids that start with `series`,
/// in an order that is not that of their start times, as records are committed.
async fn more(pool: &PgPool, vo: &str, series: &str, copies: u32) {
    let of = format!("b.vo_id = '{vo}'");
    let id = format!("('{series}-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid");
    let start = "b.context_start + make_interval(mins => (i * 7919) % 10007)";
    for table in ["version", "vo_head"] {
        grow(pool, (table, copies), &of, &[("vo_id", &id)]).await;
    }
    let node = [("vo_id", id.as_str()), ("context_start", start)];
    grow(pool, ("node", copies), &of, &node).await;
}

/// The rows the planner expects below the `LIMIT` that ends the walk of the start
/// times in `plan`; `None` where no such walk is in it.
fn page_of(plan: &Value) -> Option<f64> {
    let below = plan["Plans"].as_array()?;
    if plan["Node Type"] == "Limit" && plan.to_string().contains("idx_node_hot_composition_start") {
        return below.first()?["Plan Rows"].as_f64();
    }
    below.iter().find_map(page_of)
}

/// The type `PREPARE` declares for the bound `value`, the one sqlx sends for it.
fn sql_type(value: &sea_query::Value) -> &'static str {
    use sea_query::Value;
    match value {
        Value::Bool(_) => "boolean",
        Value::Int(_) => "integer",
        Value::BigInt(_) | Value::BigUnsigned(_) => "bigint",
        Value::String(_) => "text",
        Value::Array(..) => "text[]",
        other => panic!("a page binds no {other:?}"),
    }
}

/// The plan of `prepared` run in `tx` as a prepared statement, so that
/// `plan_cache_mode` decides between the plan for its values and the generic one: an
/// `EXPLAIN` that binds the values itself always plans for them.
async fn explain_prepared(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    prepared: &ferroehr::aql::sql::PreparedQuery,
) -> Value {
    use sea_query::QueryBuilder as _;
    let bound = &prepared.values.0.0;
    let types: Vec<_> = bound.iter().map(sql_type).collect();
    let literals: Vec<_> = bound
        .iter()
        .map(|value| sea_query::PostgresQueryBuilder.value_to_string(value))
        .collect();
    let (types, literals) = (types.join(", "), literals.join(", "));
    tx.execute(sqlx::AssertSqlSafe(format!(
        "PREPARE newest_page ({types}) AS {}",
        prepared.sql
    )))
    .await
    .expect("prepare the page");
    let plan = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}EXECUTE newest_page ({literals})"
    )))
    .persistent(false)
    .fetch_one(&mut **tx)
    .await
    .expect("explain the page");
    tx.execute("DEALLOCATE newest_page")
        .await
        .expect("forget the page");
    plan
}

/// The buffers the page of ten of `page` sorted `direction` touches under `mode`, what it
/// read, and the rows the planner expects to choose the ten from.
async fn buffers(pool: &PgPool, (page, direction): (&str, &str), mode: &str) -> (f64, String, f64) {
    let aql = format!("{page} ORDER BY c/context/start_time/value {direction}");
    let prepared = aql_sql_with(&aql, &Params::default(), Vec::new(), Some(10));
    let mut tx = explain_tx(pool).await;
    tx.execute(sqlx::AssertSqlSafe(format!(
        "SET LOCAL enable_seqscan = on; {mode}"
    )))
    .await
    .expect("the plan mode");
    let plan = explain_prepared(&mut tx, &prepared).await;
    tx.rollback().await.expect("roll the explain back");
    let root = &plan[0]["Plan"];
    assert_eq!(root["Actual Rows"].as_f64(), Some(10.0), "a full page");
    let expected = page_of(root).unwrap_or_default();
    let touched = |member: &str| root[member].as_f64().unwrap_or_default();
    (
        touched("Shared Hit Blocks") + touched("Shared Read Blocks"),
        render(&scans(&plan)),
        expected,
    )
}

/// The page of ten touches as many buffers in a store twenty times as large,
/// under the statistics of the small one and under its own, planned for its
/// values and for any, on a disk that is quick out of order and on a slow one.
#[tokio::test]
async fn a_newest_page_costs_the_same_in_a_larger_store() {
    let (db, svc) = service().await;
    let pool = db.pool();
    crate::bulk_statistics::without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    let uid = commit(&svc, ehr, Some("2026-01-01T00:00:00Z")).await;
    let vo = uid
        .split("::")
        .next()
        .expect("a version uid names its object");
    let analyze = || async {
        pool.execute("ANALYZE").await.expect("take the statistics");
    };
    // A page out of order is dear in the last two, so a walk of the whole index costs
    // more than a sort of every root, and the walk of a page still less.
    let modes = [
        "SET LOCAL plan_cache_mode = force_custom_plan",
        "SET LOCAL plan_cache_mode = force_generic_plan",
        "SET LOCAL plan_cache_mode = force_custom_plan; SET LOCAL random_page_cost = 10",
        "SET LOCAL plan_cache_mode = force_generic_plan; SET LOCAL random_page_cost = 10",
    ];
    let pages = [
        (PAGE, "DESC"),
        (PAGE, "ASC"),
        (UNNAMED, "DESC"),
        (UNNAMED, "ASC"),
    ];

    more(&pool, vo, "00000001", SMALL).await;
    analyze().await;
    let mut small = Vec::new();
    for page in pages {
        for mode in modes {
            small.push(buffers(&pool, page, mode).await);
        }
    }

    more(&pool, vo, "00000002", LARGE - SMALL).await;
    for statistics in ["of the small store", "of its own"] {
        let mut before = small.iter();
        for page in pages {
            for mode in modes {
                let (few, ..) = before.next().expect("the small store's page");
                let (touched, read, expected) = buffers(&pool, page, mode).await;
                // A page the planner takes for the whole answer is sorted, not walked.
                assert!(
                    expected >= 100.0,
                    "{page:?}, {mode}, statistics {statistics}: {expected} rows expected of \
                     {LARGE} compositions:\n{read}"
                );
                assert!(
                    touched <= MOST,
                    "{page:?}, {mode}, statistics {statistics}: {touched} buffers for ten \
                     rows:\n{read}"
                );
                assert!(
                    touched <= few + DEEPER,
                    "{page:?}, {mode}, statistics {statistics}: {touched} buffers over \
                     {LARGE} compositions, {few} over {SMALL}:\n{read}"
                );
            }
        }
        analyze().await;
    }
}

/// Copies the EHR `ehr` with its status `copies` times, each with the id `id` writes
/// from the count `i`, as an import registers its patients before their records.
async fn more_ehrs(pool: &PgPool, ehr: ferroehr::ids::EhrId, id: &str, copies: u32) {
    let status: uuid::Uuid =
        sqlx::query_scalar("SELECT vo_id FROM version WHERE ehr_id = $1 AND kind = 'EHR_STATUS'")
            .bind(ehr.0)
            .fetch_one(pool)
            .await
            .expect("the status of the EHR");
    let of = format!("b.id = '{}'", ehr.0);
    let named = [
        ("id", id),
        ("subject_id", "NULL"),
        ("subject_namespace", "NULL"),
    ];
    grow(pool, ("ehr", copies), &of, &named).await;
    let of = format!("b.vo_id = '{status}'");
    let vo = "('0000000d-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    for table in ["version", "vo_head", "node"] {
        grow(pool, (table, copies), &of, &[("vo_id", vo), ("ehr_id", id)]).await;
    }
}

/// The EHRs an import registers before the first composition.
const REGISTERED: u32 = 6_000;

/// The compositions this process committed at the first refresh after the import.
const FIRST: u32 = 100;

/// The page of ten reads what its rows need in a store that was analyzed when it held
/// thousands of EHRs and no composition: the refresh that follows the first
/// compositions takes the statistics of the nodes, though those compositions are no
/// tenth of the rows, and leaves them alone once they know of the compositions.
#[tokio::test]
async fn a_newest_page_after_an_import_of_ehrs_reads_its_rows() {
    let (db, svc) = service().await;
    let pool = db.pool();
    crate::bulk_statistics::without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    let id = "('0000000e-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    more_ehrs(&pool, ehr, id, REGISTERED).await;
    pool.execute("ANALYZE").await.expect("take the statistics");
    let uid = commit(&svc, ehr, Some("2026-01-01T00:00:00Z")).await;
    let vo = uid
        .split("::")
        .next()
        .expect("a version uid names its object");
    more(&pool, vo, "00000001", FIRST).await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    for due in [true, false] {
        let grown = ferroehr::db::parent_statistics::refresh_grown(&pools, u64::from(FIRST))
            .await
            .expect("refresh the stores that grew");
        let nodes = grown
            .analyzed
            .iter()
            .any(|table| table == "clinical.node_hot");
        assert_eq!(nodes, due, "{grown:?}");
    }
    more(&pool, vo, "00000002", LARGE).await;
    for page in [(PAGE, "DESC"), (UNNAMED, "DESC")] {
        for mode in ["force_custom_plan", "force_generic_plan"] {
            let set = format!("SET LOCAL plan_cache_mode = {mode}");
            let (touched, read, expected) = buffers(&pool, page, &set).await;
            assert!(
                touched <= MOST,
                "{page:?}, {mode}: {touched} buffers for ten rows, {expected} expected:\n{read}"
            );
        }
    }
}

/// The EHRs that become queryable after the statistics were taken.
const OPENED: u32 = 2_000;

/// The page of ten begins at the start times where the statistics hold almost every
/// EHR for left out, whether the query names its EHR or not.
#[tokio::test]
async fn a_newest_page_does_not_begin_at_the_ehrs() {
    let (db, svc) = service().await;
    let pool = db.pool();
    crate::bulk_statistics::without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    let id = "('0000000e-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    more_ehrs(&pool, ehr, id, OPENED).await;
    let uid = commit(&svc, ehr, Some("2026-01-01T00:00:00Z")).await;
    let vo = uid
        .split("::")
        .next()
        .expect("a version uid names its object");
    let of = format!("b.vo_id = '{vo}'");
    let copy = "('00000001-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let start = "b.context_start + make_interval(mins => (i * 7919) % 10007)";
    let named = [("vo_id", copy), ("ehr_id", id), ("context_start", start)];
    for (table, columns) in [("version", 2), ("vo_head", 2), ("node", 3)] {
        grow(&pool, (table, OPENED), &of, &named[..columns]).await;
    }
    for statement in [
        format!(
            "UPDATE ehr SET is_queryable = false WHERE id <> '{}'",
            ehr.0
        ),
        "ANALYZE".to_owned(),
        "UPDATE ehr SET is_queryable = true".to_owned(),
    ] {
        pool.execute(sqlx::AssertSqlSafe(statement))
            .await
            .expect("the EHRs change");
    }
    for page in [(PAGE, "DESC"), (UNNAMED, "DESC")] {
        for mode in ["force_custom_plan", "force_generic_plan"] {
            let set = format!("SET LOCAL plan_cache_mode = {mode}");
            let (touched, read, _) = buffers(&pool, page, &set).await;
            assert!(
                touched <= MOST,
                "{page:?}, {mode}: {touched} buffers for ten rows:\n{read}"
            );
        }
    }
}

/// The executions of a page on one connection, past the five custom plans.
const RUNS: usize = 20;

/// A page that runs again on one connection is not planned again: it keeps the
/// generic plan once PostgreSQL has made its five custom ones (PostgreSQL docs,
/// `PREPARE`, "Notes").
#[tokio::test]
async fn a_newest_page_is_planned_once_a_connection() {
    let (db, svc) = service().await;
    let pool = db.pool();
    crate::bulk_statistics::without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    let uid = commit(&svc, ehr, Some("2026-01-01T00:00:00Z")).await;
    let vo = uid
        .split("::")
        .next()
        .expect("a version uid names its object");
    more(&pool, vo, "00000001", LARGE).await;
    pool.execute("ANALYZE").await.expect("take the statistics");
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let mut conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a clinical connection");
    let mut unsettled = Vec::new();
    for (page, limit) in [(PAGE, 10), (UNNAMED, 10), (PAGE, 50), (PAGE, 500)] {
        let aql = format!("{page} ORDER BY c/context/start_time/value DESC");
        sqlx::Connection::clear_cached_statements(&mut *conn)
            .await
            .expect("no statement is prepared yet");
        for _ in 0..RUNS {
            let prepared = aql_sql_with(&aql, &Params::default(), Vec::new(), Some(limit));
            sqlx::query_with(sqlx::AssertSqlSafe(prepared.sql), prepared.values)
                .persistent(true)
                .fetch_all(&mut *conn)
                .await
                .expect("the page");
        }
        let plans: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT custom_plans, generic_plans FROM pg_prepared_statements \
             WHERE strpos(statement, 'context_start') > 0 AND strpos(statement, $1) = 0",
        )
        .bind("pg_prepared_statements")
        .fetch_all(&mut *conn)
        .await
        .expect("the prepared statements read");
        if !matches!(plans.as_slice(), [(5, 15)]) {
            unsettled.push((aql, limit, plans));
        }
    }
    assert!(
        unsettled.is_empty(),
        "query, LIMIT, custom and generic plans of each page planned again: {unsettled:#?}"
    );
}

/// The rows of `aql`, a page of `fetch` from `offset` on.
async fn rows(svc: &FerroEhrService, aql: &str, (fetch, offset): (i64, i64)) -> Vec<Value> {
    let request = AqlQueryRequest {
        fetch: Some(fetch),
        offset: Some(offset),
        ..AqlQueryRequest::default()
    };
    let result = svc
        .execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders");
    result["rows"].as_array().expect("rows").clone()
}

/// Holds each of `windows` of the walk to that window of the statement that sorts
/// the whole store, which serves `served` rows, for the columns a page may show.
async fn same_as_sorted(svc: &FerroEhrService, served: usize, windows: &[(i64, i64)]) {
    // A condition every row meets keeps the statement off the walk.
    let sorted = format!("{PAGE} WHERE c/uid/value != 'none'");
    for select in [
        "c/uid/value, c/context/start_time/value",
        "e/ehr_id/value, c/name/value, c/context/setting/value, c/uid/value",
        "c",
    ] {
        for order in [
            "c/context/start_time/value DESC, c/uid/value ASC",
            "c/context/start_time/value ASC, c/uid/value DESC",
        ] {
            let asked = |from: &str| {
                format!("{from} ORDER BY {order}").replace(
                    "c/uid/value, c/context/start_time/value FROM",
                    &format!("{select} FROM"),
                )
            };
            let (page, whole) = (asked(PAGE), asked(&sorted));
            assert_eq!(rows(svc, &whole, (50, 0)).await.len(), served, "{whole}");
            for window in windows {
                assert_eq!(
                    rows(svc, &page, *window).await,
                    rows(svc, &whole, *window).await,
                    "{page}, {window:?}"
                );
            }
        }
    }
}

/// Every page answers the rows and the order of the statement that sorts the
/// whole store: equal instants under two offsets, a composition with no start
/// time, one whose start was changed, a deleted one, a restricted one and an EHR
/// that population queries leave out.
#[tokio::test]
async fn a_newest_page_answers_what_the_sorted_store_answers() {
    let (db, svc) = service().await;
    let (ehr, other, hidden) = (
        create_ehr(&svc).await,
        create_ehr(&svc).await,
        create_ehr(&svc).await,
    );
    let mut uids = Vec::new();
    for (of, start) in [
        (ehr, Some("2026-03-01T10:00:00Z")),
        (other, Some("2026-03-01T12:00:00+02:00")),
        (ehr, Some("2026-03-01T10:00:00.250Z")),
        (ehr, None),
        (other, None),
        (ehr, Some("2026-03-02T00:00:00Z")),
        (ehr, Some("2026-03-03T00:00:00Z")),
        (other, Some("2026-03-04T00:00:00Z")),
        (other, Some("2026-02-01T00:00:00Z")),
        (hidden, Some("2026-03-05T00:00:00Z")),
    ] {
        uids.push(commit(&svc, of, start).await);
    }
    let vo = |at: usize| uids[at].split("::").next().expect("an object id");
    svc.update_composition(
        ehr,
        object(vo(5)),
        uv(
            &dated_composition("moved", "2026-02-15T00:00:00Z"),
            "251",
            Some(&uids[5]),
        ),
    )
    .await
    .expect("the start is changed");
    svc.delete_composition(
        ehr,
        &uids[6].parse().expect("a version uid"),
        deleting(None),
        &ferroehr::service::ehr::scope::Unscoped,
    )
    .await
    .expect("the delete");
    sqlx::query("UPDATE clinical.vo_head SET restricted_at = now() WHERE vo_id = $1::uuid")
        .bind(vo(7))
        .execute(&db.pool())
        .await
        .expect("the restriction");
    set_not_queryable(&svc, hidden).await;

    same_as_sorted(&svc, 7, &[(50, 0), (3, 0), (3, 2), (1, 6)]).await;
}

/// A page answers as the sorted store where the latest version has the content of an
/// earlier one, where it is a branch, and where the version was imported.
#[tokio::test]
async fn a_newest_page_answers_the_latest_of_shared_and_branched_versions() {
    use crate::service_branching::{FOREIGN, foreign_extract, import_foreign, modify_contribution};
    let (_source_db, source) = service().await;
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    let first = dated_composition("first", "2026-03-01T10:00:00Z");
    let second = dated_composition("second", "2026-03-05T10:00:00Z");
    // The third version has the content of the first; the second of the other object
    // has that of the version before it.
    for bodies in [vec![&first, &second, &first], vec![&second, &second]] {
        let mut last: Option<String> = None;
        for body in bodies {
            let written = match &last {
                None => svc.create_composition(ehr, uv(body, "249", None)).await,
                Some(uid) => {
                    let vo = object(uid.split("::").next().expect("an object id"));
                    svc.update_composition(ehr, vo, uv(body, "251", Some(uid)))
                        .await
                }
            };
            last = Some(written.expect("the version commits").version_uid());
        }
    }
    let (extract, vo) = foreign_extract(&source).await;
    let (target, vo_id) = import_foreign(&svc, extract, &vo).await;
    svc.create_ehr_contribution(
        target,
        modify_contribution(
            &dated_composition("branch", "2026-03-03T10:00:00Z"),
            &format!("{vo_id}::{FOREIGN}::2"),
        ),
    )
    .await
    .expect("the branch commits");
    commit(&svc, target, Some("2026-03-02T10:00:00Z")).await;
    same_as_sorted(&svc, 4, &[(10, 0), (2, 1)]).await;
    let page = format!("{PAGE} ORDER BY c/context/start_time/value DESC");
    let branch = rows(&svc, &page, (1, 1)).await;
    let uid = branch[0][0].as_str().expect("a version uid");
    assert!(uid.ends_with("::2.1.1"), "the branch is served: {uid}");
}

/// A start time stated to the month or with no zone sorts at the instant its column
/// holds, equal instants page by the second key one by one, and a page past the end
/// is empty.
#[tokio::test]
async fn a_newest_page_answers_partial_and_equal_times_to_the_end() {
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    for start in [
        "2026-03",
        "2026-03-01T10:00:00",
        "2026-03-02T10:00:00Z",
        "2026-03-02T12:00:00+02:00",
        "2026-03-02T10:00:00.000Z",
        "2026",
    ] {
        commit(&svc, ehr, Some(start)).await;
    }
    let windows = [
        (10, 0),
        (1, 0),
        (1, 1),
        (1, 2),
        (1, 3),
        (5, 5),
        (10, 6),
        (10, 500),
    ];
    same_as_sorted(&svc, 6, &windows).await;
    let page = format!("{PAGE} ORDER BY c/context/start_time/value DESC");
    assert_eq!(rows(&svc, &page, (10, 6)).await, Vec::<Value>::new());
}

/// A large page and one far into the store answer as the sorted store does.
#[tokio::test]
async fn a_large_or_late_newest_page_answers_what_the_sorted_store_answers() {
    let (db, svc) = service().await;
    let pool = db.pool();
    let ehr = create_ehr(&svc).await;
    let uid = commit(&svc, ehr, Some("2026-01-01T00:00:00Z")).await;
    let vo = uid
        .split("::")
        .next()
        .expect("a version uid names its object");
    more(&pool, vo, "00000001", LARGE).await;
    pool.execute("ANALYZE").await.expect("take the statistics");
    let select = PAGE.replace("c/uid/value, c/context/start_time/value", "c/uid/value");
    let order = "ORDER BY c/context/start_time/value DESC";
    for window in [(1_000, 0), (1_000, 5_000), (10, 5_000)] {
        let page = rows(&svc, &format!("{select} {order}"), window).await;
        let sorted = format!("{select} WHERE c/uid/value != 'none' {order}");
        assert_eq!(page.len(), usize::try_from(window.0).expect("a size"));
        assert!(
            page == rows(&svc, &sorted, window).await,
            "{window:?} differs"
        );
    }
}

/// The compositions of EHRs that population queries leave out, each newer than any
/// that is served.
const HIDDEN: u32 = 1_000;

/// The most pages one root the walk passes may read: its row and its index entry, and
/// its head, its version and its EHR, each through an index of at most four levels.
const PASSED: f64 = 17.0;

/// A page is full where most EHRs are not queryable, and reads each composition it
/// passes once.
#[tokio::test]
async fn a_newest_page_is_full_where_most_ehrs_are_left_out() {
    let (db, svc) = service().await;
    let pool = db.pool();
    crate::bulk_statistics::without_autovacuum(&pool).await;
    let ehr = create_ehr(&svc).await;
    let mut served = Vec::new();
    for day in 1..=12 {
        let start = format!("2026-01-{day:02}T00:00:00Z");
        served.push(commit(&svc, ehr, Some(&start)).await);
    }
    let left_out = create_ehr(&svc).await;
    let uid = commit(&svc, left_out, Some("2026-06-01T00:00:00Z")).await;
    set_not_queryable(&svc, left_out).await;
    let vo = uid
        .split("::")
        .next()
        .expect("a version uid names its object");
    more(&pool, vo, "00000001", HIDDEN).await;
    pool.execute("ANALYZE").await.expect("take the statistics");

    let page = format!("{PAGE} ORDER BY c/context/start_time/value DESC");
    let read: Vec<String> = rows(&svc, &page, (10, 0))
        .await
        .iter()
        .map(|row| row[0].as_str().expect("a version uid").to_owned())
        .collect();
    let newest: Vec<String> = served.into_iter().rev().take(10).collect();
    assert_eq!(read, newest, "the ten newest of the queryable EHR");
    let mode = "SET LOCAL plan_cache_mode = force_generic_plan";
    let (touched, plan, _) = buffers(&pool, (PAGE, "DESC"), mode).await;
    assert!(
        touched <= MOST + PASSED * f64::from(HIDDEN),
        "{touched} buffers past {HIDDEN} compositions:\n{plan}"
    );
}

/// The walk is the entry of the plain page alone: a condition, a contained
/// source, an archetype or another sort key keeps the statement it had.
#[test]
fn only_a_plain_page_walks_the_start_times() {
    let walks = |aql: &str, limit| {
        aql_sql_with(aql, &Params::default(), Vec::new(), limit)
            .sql
            .contains(" JOIN LATERAL (SELECT * FROM \"vo_head\"")
    };
    let newest = "ORDER BY c/context/start_time/value DESC";
    assert!(walks(&format!("{PAGE} {newest}"), Some(10)));
    assert!(walks(&format!("{PAGE} {newest}, c/uid/value"), Some(10)));
    assert!(walks(&format!("{UNNAMED} {newest}"), Some(10)));
    assert!(!walks(&format!("{PAGE} {newest}"), None), "the whole store");
    for other in [
        format!("{PAGE} WHERE c/name/value = 'x' {newest}"),
        format!("{PAGE} ORDER BY c/uid/value, c/context/start_time/value DESC"),
        format!("{PAGE} CONTAINS OBSERVATION o {newest}"),
        format!("{PAGE}[openEHR-EHR-COMPOSITION.encounter.v1] {newest}"),
        format!(
            "SELECT DISTINCT c/context/start_time/value FROM EHR e CONTAINS COMPOSITION c {newest}"
        ),
    ] {
        assert!(!walks(&other, Some(10)), "{other}");
    }
}
