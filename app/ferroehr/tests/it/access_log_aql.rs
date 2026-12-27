// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! AQL over the access log (#5131) against a real `PostgreSQL` 18:
//! `ACCESS_LOG_ENTRY` as a top-level class, read by a reviewer across EHRs
//! and by the person in the subject view of their own EHR, refused to anyone
//! else and inside an `EHR` containment, paged as any query is, and served by
//! the `(ehr_id, time_recorded)` index for the person's lookup by time.
//!
//! No openEHR spec governs AQL over the access log: our own design.

use serde_json::{Value, json};
use sqlx::{Connection, Executor as _};

use ferroehr::access_log::search::LogQuery;
use ferroehr::access_log::store::AccessLogStore;
use ferroehr::access_log::view::{LogReader, LogStanding, Restrictions};
use ferroehr::aql::access_log::sql::{LogScope, statement};
use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::system_log::store::AuditStore;
use openehr_query::parser::parse_str;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;

use crate::access_log_store::example;
use crate::fixtures::create_ehr;

/// The service over a fresh database with its audit store on, two EHRs, and
/// three entries in the log of the first and two in the log of the second.
struct Logged {
    db: testkit::TestDb,
    svc: FerroEhrService,
    first: EhrId,
    second: EhrId,
}

/// The proposal's example entry, number `n`, about `ehr`, recorded at minute
/// `n` of the day.
fn entry(n: u32, ehr: EhrId) -> AccessLogEntry {
    let mut value = example();
    value["uid"]["value"] = json!(format!("0193f1a2-7c1e-7b4a-9f00-{n:012x}"));
    value["ehr_id"]["value"] = json!(ehr.to_string());
    value["time_recorded"]["value"] = json!(format!("2026-11-07T09:{n:02}:00Z"));
    serde_json::from_value(value).expect("the example entry reads")
}

async fn logged() -> Logged {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_audit_store(AuditStore::new(pool.clone()));
    let first = create_ehr(&svc).await;
    let second = create_ehr(&svc).await;
    let entries = vec![
        entry(1, first),
        entry(2, second),
        entry(3, first),
        entry(4, second),
        entry(5, first),
    ];
    AccessLogStore::new(pool.clone())
        .append(entries)
        .await
        .expect("the entries append");
    Logged {
        db,
        svc,
        first,
        second,
    }
}

/// A request for `standing`, with `fetch` and `offset`.
fn request(standing: LogStanding) -> AqlQueryRequest {
    AqlQueryRequest {
        log_standing: standing,
        ..AqlQueryRequest::default()
    }
}

/// The rows of the query `aql` for `request`.
async fn rows(svc: &FerroEhrService, aql: &str, request: &AqlQueryRequest) -> Vec<Value> {
    let outcome = svc
        .execute_aql(aql, None, request)
        .await
        .unwrap_or_else(|error| panic!("{aql}: {error}"));
    let rows = outcome.result_set.to_value().unwrap()["rows"]
        .as_array()
        .cloned()
        .expect("rows");
    assert_eq!(
        outcome.served_rows,
        u64::try_from(rows.len()).expect("a count"),
        "the served rows are counted where they are"
    );
    assert!(outcome.log_read.is_some(), "the query read the log");
    rows
}

/// A time less than a microsecond beside an entry's compares exactly, in AQL
/// and in the search of the log (#8305).
#[tokio::test]
async fn a_time_finer_than_an_entrys_compares_exactly() {
    let fx = logged().await;
    let reviewer = request(LogStanding::Reviewer);
    let before = "2026-11-07T09:02:59.9999996Z";
    for (op, held) in [
        ("<=", 2),
        ("<", 2),
        (">", 3),
        (">=", 3),
        ("=", 0),
        ("!=", 5),
    ] {
        let aql = format!(
            "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value {op} '{before}'"
        );
        assert_eq!(rows(&fx.svc, &aql, &reviewer).await.len(), held, "{op}");
    }
    let store = AccessLogStore::new(fx.db.pool());
    let within = async |from: Option<&str>, to: Option<&str>| {
        let at = |text: &str| text.parse().expect("an instant");
        store
            .search(&LogQuery {
                from: from.map(at),
                to: to.map(at),
                ..LogQuery::default()
            })
            .await
            .expect("the log is searched")
            .len()
    };
    assert_eq!(within(None, Some(before)).await, 2);
    assert_eq!(within(Some("2026-11-07T09:03:00.0000004Z"), None).await, 2);
}

/// A reviewer reads every EHR's entries in the full view, newest first by
/// default, narrowed by a path predicate and paged by `fetch` and `offset`.
#[tokio::test]
async fn a_reviewer_queries_across_ehrs() {
    let fx = logged().await;
    let reviewer = request(LogStanding::Reviewer);
    let all = rows(
        &fx.svc,
        "SELECT l/ehr_id/value, l/uid/value, l/accessor/credential/subject \
         FROM ACCESS_LOG_ENTRY l",
        &reviewer,
    )
    .await;
    assert_eq!(all.len(), 5, "{all:?}");
    let ehrs: Vec<&Value> = all.iter().map(|row| &row[0]).collect();
    assert!(ehrs.contains(&&json!(fx.first.to_string())), "{all:?}");
    assert!(ehrs.contains(&&json!(fx.second.to_string())), "{all:?}");
    assert_eq!(
        all[0][1],
        json!("0193f1a2-7c1e-7b4a-9f00-000000000005"),
        "newest first: {all:?}"
    );
    assert_eq!(all[0][2], json!("a1b2c3"), "the full view: {all:?}");

    let second = rows(
        &fx.svc,
        "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr \
         ORDER BY l/time_recorded/value ASC",
        &AqlQueryRequest {
            parameters: [("ehr".to_owned(), json!(fx.second.to_string()))].into(),
            ..request(LogStanding::Reviewer)
        },
    )
    .await;
    assert_eq!(
        second,
        vec![
            json!(["0193f1a2-7c1e-7b4a-9f00-000000000002"]),
            json!(["0193f1a2-7c1e-7b4a-9f00-000000000004"]),
        ]
    );

    let page = rows(
        &fx.svc,
        "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l ORDER BY l/uid/value ASC",
        &AqlQueryRequest {
            fetch: Some(2),
            offset: Some(1),
            ..request(LogStanding::Reviewer)
        },
    )
    .await;
    assert_eq!(
        page,
        vec![
            json!(["0193f1a2-7c1e-7b4a-9f00-000000000002"]),
            json!(["0193f1a2-7c1e-7b4a-9f00-000000000003"]),
        ]
    );

    let versions = rows(
        &fx.svc,
        "SELECT l/items/version_id/value FROM ACCESS_LOG_ENTRY l \
         WHERE l/items/rm_type = 'COMPOSITION' AND l/items/was_delivered = true LIMIT 1",
        &reviewer,
    )
    .await;
    assert_eq!(
        versions,
        vec![json!([
            "8849182c-82ad-4088-a07f-48ead4180515::cdr.example.org::1"
        ])]
    );
}

/// The person reads only the entries of their own EHR, in the subject view: a
/// withheld path reads as absent in a column and in a condition.
#[tokio::test]
async fn the_person_queries_their_own_redacted_entries() {
    let fx = logged().await;
    let person = request(LogStanding::person(vec![fx.first], None));
    let own = rows(
        &fx.svc,
        "SELECT l, l/ehr_id/value, l/accessor/credential/subject, l/channel \
         FROM ACCESS_LOG_ENTRY l",
        &person,
    )
    .await;
    assert_eq!(own.len(), 3, "{own:?}");
    for row in &own {
        assert_eq!(row[1], json!(fx.first.to_string()), "{row}");
        assert_eq!(row[2], Value::Null, "the credential is withheld: {row}");
        assert_eq!(row[3], Value::Null, "the channel is withheld: {row}");
        assert!(row[0].get("link").is_none(), "the subject view: {row}");
        assert!(row[0]["accessor"].get("credential").is_none(), "{row}");
        assert!(row[0].get("time_recorded").is_some(), "{row}");
    }
    let probed = rows(
        &fx.svc,
        "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l \
         WHERE l/accessor/credential/subject = 'a1b2c3' OR EXISTS l/channel",
        &person,
    )
    .await;
    assert!(
        probed.is_empty(),
        "a withheld path tests nothing: {probed:?}"
    );

    let elsewhere = fx
        .svc
        .execute_aql(
            "SELECT l FROM ACCESS_LOG_ENTRY l",
            None,
            &AqlQueryRequest {
                ehr_ids: vec![fx.second],
                ..request(LogStanding::person(vec![fx.first], None))
            },
        )
        .await
        .expect_err("another EHR's log");
    assert!(
        matches!(elsewhere, ServiceError::NotFound(_)),
        "{elsewhere}"
    );
}

/// The person sees that an access was refused, to whom and when, and neither
/// the reason nor the text that names what decided it, in the entry, in a cell
/// and in a condition; the reviewer reads both (EHDS Art. 9(2)).
#[tokio::test]
async fn the_reason_of_a_refusal_is_the_reviewers_alone() {
    let fx = logged().await;
    let mut value = serde_json::to_value(entry(7, fx.first)).expect("the entry writes");
    let coded = |code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                "code_string": code } })
    };
    value["outcome"] = json!({ "_type": "ACCESS_OUTCOME", "result": coded("refused"),
        "reason": coded("refused-excluded"),
        "description": { "_type": "DV_TEXT",
            "value": "step 0 (exclusion): exclusion 1 of EHR_ACCESS" } });
    append(&fx, vec![value]).await;

    let seventh = "l/uid/value = '0193f1a2-7c1e-7b4a-9f00-000000000007'";
    let reason = "l/outcome/reason/defining_code/code_string";
    let whole = format!("SELECT l, l/outcome, {reason} FROM ACCESS_LOG_ENTRY l WHERE {seventh}");
    let tested = [
        format!("{reason} = 'refused-excluded'"),
        "EXISTS l/outcome/description/value".to_owned(),
        "EXISTS l/outcome/reason".to_owned(),
    ];
    for (standing, reads) in [
        (LogStanding::person(vec![fx.first], None), false),
        (LogStanding::Reviewer, true),
    ] {
        let asked = request(standing);
        let served = rows(&fx.svc, &whole, &asked).await;
        assert_eq!(served.len(), 1, "{served:?}");
        let text = served[0].to_string();
        assert!(text.contains("\"refused\""), "refused is told: {text}");
        assert!(served[0][0].get("time_recorded").is_some(), "{text}");
        assert!(served[0][0]["accessor"].get("party").is_some(), "{text}");
        assert_eq!(text.contains("exclu"), reads, "{text}");
        for condition in &tested {
            let aql = format!(
                "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE {seventh} AND {condition}"
            );
            let found = rows(&fx.svc, &aql, &asked).await;
            assert_eq!(found.len(), usize::from(reads), "{aql}");
        }
    }
}

/// A withheld path through a list opens no list for the person, so the number
/// of rows does not tell how many elements carry it, and no condition can
/// (#8439).
#[tokio::test]
async fn a_withheld_path_through_a_list_opens_no_row() {
    let fx = logged().await;
    let mut value = serde_json::to_value(entry(6, fx.first)).expect("the entry writes");
    let origin = |system: &str| {
        json!({ "_type": "ACCESS_ORIGIN", "system_id": system,
                "endpoint": { "_type": "DV_URI", "value": "https://node.example.org" } })
    };
    value["items"][0]["origins"] = json!([origin("one"), origin("two")]);
    append(&fx, vec![value]).await;

    let sixth = "l/uid/value = '0193f1a2-7c1e-7b4a-9f00-000000000006'";
    let endpoint = "l/items/origins/endpoint/value";
    let listed = format!("SELECT {endpoint} FROM ACCESS_LOG_ENTRY l WHERE {sixth}");
    let tested = format!(
        "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l \
         WHERE {sixth} AND {endpoint} = 'https://node.example.org'"
    );
    let exists = format!("SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE EXISTS {endpoint}");
    let person = request(LogStanding::person(vec![fx.first], None));
    let reviewer = request(LogStanding::Reviewer);
    assert_eq!(rows(&fx.svc, &listed, &person).await, [json!([null])]);
    assert_eq!(rows(&fx.svc, &listed, &reviewer).await.len(), 2);
    for aql in [&tested, &exists] {
        assert_eq!(rows(&fx.svc, aql, &person).await.len(), 0, "{aql}");
        assert_eq!(rows(&fx.svc, aql, &reviewer).await.len(), 1, "{aql}");
    }
}

/// A predicate on a step asks of one element, in a cell, under `EXISTS` and
/// under `NOT EXISTS`, "none of them is x" (QUERY `master03-syntax.adoc`
/// §Predicates, §EXISTS, #8439).
#[tokio::test]
async fn a_predicate_on_a_step_asks_of_one_element() {
    let fx = logged().await;
    let mut value = serde_json::to_value(entry(6, fx.first)).expect("the entry writes");
    let mut second = value["items"][0].clone();
    second["rm_type"] = json!("EHR_STATUS");
    second["was_delivered"] = json!(false);
    second["origins"] = json!([
        { "_type": "ACCESS_ORIGIN", "system_id": "one" },
        { "_type": "ACCESS_ORIGIN", "system_id": "two" }
    ]);
    value["items"]
        .as_array_mut()
        .expect("the items")
        .push(second);
    append(&fx, vec![value]).await;

    let reviewer = request(LogStanding::Reviewer);
    let ids = async |condition: &str| {
        let aql = format!(
            "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE {condition} \
             ORDER BY l/time_recorded/value"
        );
        rows(&fx.svc, &aql, &reviewer).await.len()
    };
    for (path, held) in [
        ("l/items[rm_type = 'EHR_STATUS']", 1),
        ("l/items[rm_type != 'EHR_STATUS']", 6),
        (
            "l/items[rm_type = 'EHR_STATUS' AND was_delivered = true]",
            0,
        ),
        ("l/items[rm_type = 'EHR_STATUS' OR was_delivered = true]", 6),
        ("l/items[was_delivered = false]/version_id/value", 1),
        ("l/items[origins/system_id = 'two']", 1),
        (
            "l/items[rm_type = 'EHR_STATUS']/origins[system_id = 'two']",
            1,
        ),
        (
            "l/items[rm_type = 'COMPOSITION']/origins[system_id = 'two']",
            0,
        ),
        (
            "l/items/origins[system_id = 'one' OR system_id = 'three']",
            1,
        ),
        ("l/authorisations[name = 'ACCESS_POLICY']", 6),
        ("l/accessor[credential/subject = 'a1b2c3']/party", 6),
        ("l/accessor[credential/subject = 'other']/party", 0),
        ("l/action[defining_code/code_string = 'R']", 6),
        ("l/action[defining_code/code_string > 'R']", 0),
        ("l/action[value = 'read']/defining_code/code_string", 6),
        ("l/action[value = 'write']/defining_code/code_string", 0),
    ] {
        assert_eq!(ids(&format!("EXISTS {path}")).await, held, "{path}");
        assert_eq!(
            ids(&format!("NOT EXISTS {path}")).await,
            6 - held,
            "none: {path}"
        );
    }
    assert_eq!(
        ids("l/items/rm_type = 'EHR_STATUS' AND EXISTS l/items/origins[system_id = 'cdr.example.org']")
            .await,
        1,
        "an EXISTS asks of the whole list, whatever element another test reads"
    );

    let sixth = "WHERE l/uid/value = '0193f1a2-7c1e-7b4a-9f00-000000000006'";
    for (select, expected) in [
        (
            "l/items[rm_type = 'EHR_STATUS']/origins/system_id",
            json!([["one"], ["two"]]),
        ),
        (
            "l/items[rm_type = 'EHR_STATUS']/rm_type, l/items[was_delivered = true]/rm_type",
            json!([["EHR_STATUS", "COMPOSITION"]]),
        ),
        ("l/items[rm_type = 'PERSON']/rm_type", json!([[null]])),
        (
            "l/accessor[credential/subject = 'a1b2c3']/credential/subject",
            json!([["a1b2c3"]]),
        ),
        (
            "l/accessor[credential/subject = 'other']/credential/subject",
            json!([[null]]),
        ),
    ] {
        let aql = format!("SELECT {select} FROM ACCESS_LOG_ENTRY l {sixth}");
        assert_eq!(
            Value::from(rows(&fx.svc, &aql, &reviewer).await),
            expected,
            "{select}"
        );
    }

    // A parameter in a predicate is bound to each run's value.
    for (given, held) in [("EHR_STATUS", 1), ("COMPOSITION", 6), ("PERSON", 0)] {
        let asked = AqlQueryRequest {
            parameters: serde_json::from_value(json!({ "given": given })).expect("parameters"),
            ..request(LogStanding::Reviewer)
        };
        let aql = "SELECT l/uid/value FROM ACCESS_LOG_ENTRY l \
                   WHERE EXISTS l/items[rm_type = $given]";
        assert_eq!(rows(&fx.svc, aql, &asked).await.len(), held, "{given}");
    }

    // What the person is not shown holds no predicate, so neither polarity tells of its value.
    let person = request(LogStanding::person(vec![fx.first], None));
    for subject in ["a1b2c3", "other"] {
        let shown = format!("l/accessor[credential/subject = '{subject}']/party");
        for (condition, held) in [
            (format!("EXISTS {shown}"), 0),
            (format!("NOT EXISTS {shown}"), 4),
        ] {
            let aql = format!("SELECT l/uid/value FROM ACCESS_LOG_ENTRY l WHERE {condition}");
            assert_eq!(
                rows(&fx.svc, &aql, &person).await.len(),
                held,
                "{condition}"
            );
        }
        let aql = format!("SELECT {shown}/external_ref/namespace FROM ACCESS_LOG_ENTRY l {sixth}");
        assert_eq!(rows(&fx.svc, &aql, &person).await, [json!([null])], "{aql}");
    }
}

/// An entry that names a composition held from the person answers none of its
/// items' rows, those of its other items included, and a page is cut from the
/// rows the person is shown (EHDS Art. 3(3), #8439).
#[tokio::test]
async fn an_entry_about_a_held_composition_answers_no_row_of_its_items() {
    let fx = logged().await;
    let held = uuid::Uuid::now_v7();
    let mut value = serde_json::to_value(entry(6, fx.first)).expect("the entry writes");
    let mut item = value["items"][0].clone();
    item["version_id"]["value"] = json!(format!("{held}::cdr.example.org::1"));
    value["items"].as_array_mut().expect("the items").push(item);
    append(&fx, vec![value]).await;

    let version = "l/items/version_id/value";
    let listed = format!("SELECT {version} FROM ACCESS_LOG_ENTRY l");
    let named = format!("{listed} WHERE {version} = '{held}::cdr.example.org::1'");
    let person = request(LogStanding::person(vec![fx.first], None));
    assert_eq!(rows(&fx.svc, &listed, &person).await.len(), 5, "no hold");
    assert_eq!(rows(&fx.svc, &named, &person).await.len(), 1, "no hold");

    sqlx::query(
        "INSERT INTO clinical.access_delay (ehr_id, vo_id, basis, withheld_until) \
         VALUES ($1, $2, 'professional', now() + interval '1 hour')",
    )
    .bind(fx.first.0)
    .bind(held)
    .execute(&fx.db.pool())
    .await
    .expect("hold the composition");
    let shown = rows(&fx.svc, &listed, &person).await;
    assert_eq!(shown.len(), 3, "the other three entries: {shown:?}");
    assert!(!Value::from(shown).to_string().contains(&held.to_string()));
    assert_eq!(rows(&fx.svc, &named, &person).await.len(), 0, "a condition");
    assert_eq!(
        rows(&fx.svc, &format!("{listed} LIMIT 2"), &person)
            .await
            .len(),
        2,
        "a full page"
    );
    let reviewer = request(LogStanding::Reviewer);
    assert_eq!(rows(&fx.svc, &named, &reviewer).await.len(), 1);
}

/// Appends the entries `values` to the log of `fx`.
async fn append(fx: &Logged, values: Vec<Value>) {
    let entries = values
        .into_iter()
        .map(|value| serde_json::from_value(value).expect("the entry reads"))
        .collect();
    AccessLogStore::new(fx.db.pool())
        .append(entries)
        .await
        .expect("the entries append");
}

/// A caller who is neither the person nor a reviewer is refused, and a query
/// that puts the log inside an EHR containment is refused for everyone.
#[tokio::test]
async fn a_refused_caller_and_a_containment_are_refused() {
    let fx = logged().await;
    let refused = fx
        .svc
        .execute_aql(
            "SELECT l FROM ACCESS_LOG_ENTRY l",
            None,
            &request(LogStanding::Refused),
        )
        .await
        .expect_err("refused");
    assert!(matches!(refused, ServiceError::Forbidden(_)), "{refused}");

    for aql in [
        "SELECT l FROM EHR e CONTAINS ACCESS_LOG_ENTRY l",
        "SELECT l FROM ACCESS_LOG_ENTRY l CONTAINS EHR e",
    ] {
        let error = fx
            .svc
            .execute_aql(aql, None, &request(LogStanding::Reviewer))
            .await
            .expect_err(aql);
        assert!(
            matches!(error, ServiceError::BadRequest(_)),
            "{aql}: {error}"
        );
        assert!(
            error
                .to_string()
                .contains("never appears inside an EHR containment"),
            "{aql}: {error}"
        );
    }
}

/// The person's lookup of their entries by time reads the entries'
/// `(ehr_id, time_recorded)` index, in the order the index keeps (#6319,
/// #7552).
#[tokio::test]
async fn the_persons_lookup_by_time_reads_the_ehr_index() {
    let fx = logged().await;
    let scans = lookup_scans(&fx, None).await;
    assert!(
        reads(&scans, "ix_access_log_entry_ehr"),
        "the lookup reads ix_access_log_entry_ehr: {scans:?}"
    );
    assert!(
        scans.iter().all(|(node, _)| node != "Seq Scan"),
        "no sequential scan: {scans:?}"
    );
}

/// A list the lookup opens into rows leaves the entries read by the same index
/// (#8439).
#[tokio::test]
async fn a_lookup_that_opens_a_list_reads_the_ehr_index() {
    let fx = logged().await;
    let aql = "SELECT l/items/version_id/value FROM ACCESS_LOG_ENTRY l \
               WHERE l/time_recorded/value >= $from AND l/items/rm_type = 'COMPOSITION'";
    let scans = persons_scans(&fx.db.pool(), aql, &[fx.first], None).await;
    assert!(
        reads(&scans, "ix_access_log_entry_ehr"),
        "the lookup reads ix_access_log_entry_ehr: {scans:?}"
    );
}

/// The lookup of a person whose `PERSON` is known still reads the entries by
/// their EHR: those that name the `PERSON` are a lookup of their own.
#[tokio::test]
async fn the_lookup_by_ehr_and_person_reads_the_entries_as_before() {
    let fx = logged().await;
    let scans = lookup_scans(&fx, Some(uuid::Uuid::now_v7())).await;
    assert!(
        reads(&scans, "ix_access_log_entry_ehr"),
        "the lookup reads ix_access_log_entry_ehr: {scans:?}"
    );
    assert!(
        scans.iter().all(|(node, _)| node != "Seq Scan"),
        "no sequential scan: {scans:?}"
    );
}

/// Whether one of `scans` reads the index `name`.
pub(crate) fn reads(scans: &[(String, Option<String>)], name: &str) -> bool {
    scans
        .iter()
        .any(|(node, index)| node.contains("Index") && index.as_deref() == Some(name))
}

/// The scans the lookup by time runs for the person of the first EHR of
/// `fx`, whose `PERSON` is `person`.
async fn lookup_scans(fx: &Logged, person: Option<uuid::Uuid>) -> Vec<(String, Option<String>)> {
    let aql = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value >= $from \
               AND l/time_recorded/value < '2026-11-08T00:00:00Z'";
    persons_scans(&fx.db.pool(), aql, &[fx.first], person).await
}

/// The scans the query `aql`, with `$from` the 7th of November 2026, runs for
/// the person of `ehrs`, whose `PERSON` is `person`.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
pub(crate) async fn persons_scans(
    pool: &sqlx::PgPool,
    aql: &str,
    ehrs: &[EhrId],
    person: Option<uuid::Uuid>,
) -> Vec<(String, Option<String>)> {
    let query = parse_str(aql).expect("parses");
    let plan = ferroehr::aql::access_log::plan(&query)
        .expect("plans")
        .expect("a log query");
    let params = Params::default().with("from", ParamValue::Str("2026-11-07T00:00:00Z".to_owned()));
    let restrictions = Restrictions::default();
    let scope = LogScope {
        reader: LogReader::Person,
        restrictions: &restrictions,
        ehrs,
        person,
        limit: Some(100),
        offset: None,
    };
    let (sql, values) = statement(&plan, &params, &scope).expect("builds");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    tx.execute("SET LOCAL enable_seqscan = off")
        .await
        .expect("discourage sequential scans");
    let explained: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("EXPLAIN (FORMAT JSON) {sql}")),
        values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain");
    tx.rollback().await.expect("rollback");

    let mut scans = Vec::new();
    collect_scans(&explained[0]["Plan"], &mut scans);
    scans
}

/// Every scan node of `plan` with the index it reads.
fn collect_scans(plan: &Value, into: &mut Vec<(String, Option<String>)>) {
    if let Some(node) = plan["Node Type"].as_str()
        && node.contains("Scan")
    {
        into.push((
            node.to_owned(),
            plan["Index Name"].as_str().map(str::to_owned),
        ));
    }
    for child in plan["Plans"].as_array().into_iter().flatten() {
        collect_scans(child, into);
    }
}
