// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access records of an AQL query hold the same bytes whether the facts
//! of the versions it served are read after it or in its own statement
//! (#6839), and its result rows keep their order.
//!
//! Regulation (EU) 2025/327 Annex II 3.2 asks the logging component for the
//! categories of data accessed (c) and the origin of the data (e). The
//! golden file holds the records and rows the server wrote with a second
//! statement after the query; each case here must reproduce them byte for
//! byte: an ordered page with `LIMIT` and `OFFSET` whose page holds a tie, a
//! page of whole objects, an unordered single-EHR query, a page from more
//! origins than the record caps, a query with no row and a query that
//! fails. No openEHR spec governs the record: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::management::AccessLevel;
use ferroehr::config::rest::ApiConfig;
use ferroehr::service::FerroEhrService;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::management::Observability;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common;
use crate::common::{etag_uid, ips_opt_xml, send};

const BASE: &str = "/ferroehr/rest/openehr/v1";
const ENCOUNTER: &str = "openEHR-EHR-COMPOSITION.encounter.v1";
const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1";
const PROGRESS: &str = "openEHR-EHR-COMPOSITION.progress_note.v1";

/// The compositions of the third EHR, each from an origin of its own: two
/// more than the record cap of 32 origins (`versioning::origins::RECORD_CAP`).
const BEYOND_THE_CAP: usize = 34;

/// The record columns that differ between two runs of the same requests:
/// the store's own sequence, ids and instants, and the request id the
/// records of one request share.
const VOLATILE: [&str; 7] = [
    "chain_seq",
    "id",
    "recorded_at",
    "stored_at",
    "request_id",
    "entry_uid",
    "token_id",
];

/// The golden file of the records and rows.
fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/access_record_served_facts.json")
}

fn config() -> AppConfig {
    AppConfig {
        server: common::server(),
        api: ApiConfig {
            openapi_ui: AccessLevel::Off,
            ..Default::default()
        },
        auth: common::auth_off(),
        ..Default::default()
    }
}

/// A templateless COMPOSITION rooted at `archetype`, named `name`, whose
/// originating system is `origin` when one is given.
fn composition(archetype: &str, name: &str, origin: Option<&str>) -> Value {
    let mut body = json!({
        "_type": "COMPOSITION",
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": name },
        "language": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
            "code_string": "en"
        },
        "territory": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" },
            "code_string": "NL"
        },
        "category": {
            "_type": "DV_CODED_TEXT",
            "value": "event",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "433"
            }
        },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "served facts tester" }
    });
    if let Some(origin) = origin {
        body["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {
                "_type": "FEEDER_AUDIT_DETAILS",
                "system_id": origin
            }
        });
    }
    body
}

/// Create an EHR; returns its id.
async fn create_ehr(app: &Router) -> String {
    let (status, headers, _) = send(
        app,
        Request::post(format!("{BASE}/ehr"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create");
    etag_uid(&headers)
}

/// Commit `body` into `ehr`; returns its versioned-object id.
async fn commit(app: &Router, ehr: &str, body: &Value) -> String {
    let (status, headers, text) = send(
        app,
        Request::post(format!("{BASE}/ehr/{ehr}/composition"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "commit: {text}");
    etag_uid(&headers).split("::").next().unwrap().to_owned()
}

/// Run `aql`; returns the status and the `RESULT_SET` rows.
async fn query(app: &Router, aql: &str) -> (StatusCode, Value) {
    let (status, _, text) = send(
        app,
        Request::post(format!("{BASE}/query/aql"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "q": aql }).to_string()))
            .unwrap(),
    )
    .await;
    let rows = if status == StatusCode::OK {
        serde_json::from_str::<Value>(&text).expect("a RESULT_SET")["rows"].clone()
    } else {
        Value::Null
    };
    (status, rows)
}

/// Every stored record, as the access trail shows it, with its request id.
async fn trail(pool: &PgPool) -> Vec<(String, Value)> {
    sqlx::query_as::<_, (Option<String>, Value)>(
        "SELECT t.request_id, to_jsonb(t) FROM audit.access_trail t \
         ORDER BY t.chain, t.chain_seq",
    )
    .fetch_all(pool)
    .await
    .expect("read the trail")
    .into_iter()
    .map(|(request, record)| (request.unwrap_or_default(), record))
    .collect()
}

/// The request ids the trail holds.
async fn requests(pool: &PgPool) -> BTreeSet<String> {
    trail(pool).await.into_iter().map(|(id, _)| id).collect()
}

/// The records of the request `run` sends, once a request sent after it has
/// landed too, with the volatile columns removed and sorted.
async fn records_of(
    pool: &PgPool,
    app: &Router,
    sentinel: &str,
    run: impl Future<Output = (StatusCode, Value)>,
) -> (StatusCode, Value, Vec<Value>) {
    let before = requests(pool).await;
    let (status, rows) = run.await;
    let (sentinel_status, _, _) = send(
        app,
        Request::get(format!("{BASE}/ehr/{sentinel}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(sentinel_status, StatusCode::OK, "the sentinel read");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (request, record) in trail(pool).await {
            if !before.contains(&request) {
                groups.entry(request).or_default().push(record);
            }
        }
        if groups.len() >= 2 {
            let queried = groups
                .into_values()
                .filter(|records| {
                    records.iter().any(|r| {
                        r["operation"]
                            .as_str()
                            .is_some_and(|op| op.starts_with("query_"))
                    })
                })
                .collect::<Vec<_>>();
            assert_eq!(queried.len(), 1, "one query request between the marks");
            let mut records = queried
                .into_iter()
                .flatten()
                .map(|mut record| {
                    let fields = record.as_object_mut().expect("a record row");
                    for column in VOLATILE {
                        fields.remove(column);
                    }
                    record
                })
                .collect::<Vec<_>>();
            records.sort_by_key(Value::to_string);
            return (status, rows, records);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the query's records and the sentinel's did not land"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `text` with each id of `names` replaced by its name, and every other
/// UUID and instant masked.
fn masked(text: &str, names: &[(String, String)]) -> String {
    let mut text = text.to_owned();
    for (id, name) in names {
        text = text.replace(id.as_str(), name);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        if let Some(len) = uuid_at(&chars[at..]) {
            out.push_str("<uuid>");
            at += len;
        } else if let Some(len) = instant_at(&chars[at..]) {
            out.push_str("<instant>");
            at += len;
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

/// The length of the UUID `chars` opens with, if it opens with one.
fn uuid_at(chars: &[char]) -> Option<usize> {
    const DASHES: [usize; 4] = [8, 13, 18, 23];
    let window = chars.get(..36)?;
    window
        .iter()
        .enumerate()
        .all(|(i, c)| {
            if DASHES.contains(&i) {
                *c == '-'
            } else {
                c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
            }
        })
        .then_some(36)
}

/// The length of the RFC 3339 instant `chars` opens with, if it opens with
/// one.
fn instant_at(chars: &[char]) -> Option<usize> {
    const SHAPE: &str = "dddd-dd-ddTdd:dd:dd";
    let window = chars.get(..SHAPE.len())?;
    let fits = window
        .iter()
        .zip(SHAPE.chars())
        .all(|(c, want)| match want {
            'd' => c.is_ascii_digit(),
            other => *c == other,
        });
    if !fits {
        return None;
    }
    let mut len = SHAPE.len();
    if chars.get(len) == Some(&'.') {
        len += 1;
        while chars.get(len).is_some_and(char::is_ascii_digit) {
            len += 1;
        }
    }
    match chars.get(len) {
        Some('Z') => Some(len + 1),
        Some('+' | '-') => Some(len + 6),
        _ => Some(len),
    }
}

/// What a case's rows are compared by.
#[derive(Clone, Copy)]
enum RowOrder {
    /// Their order, with each run of rows that tie on the column sorted,
    /// since QUERY master03 §ORDER BY leaves the order of equal keys open.
    Ties(usize),
    /// Their set: QUERY master03 §ORDER BY defines no order without the
    /// clause.
    Unordered,
    /// Their order: no two rows tie.
    Exact,
    /// The case serves no row.
    None,
}

/// `rows` as `order` compares them.
fn compared(mut rows: Vec<Value>, order: RowOrder) -> Vec<Value> {
    let key = match order {
        RowOrder::Ties(key) => key,
        RowOrder::Unordered => {
            rows.sort_by_key(Value::to_string);
            return rows;
        }
        RowOrder::Exact | RowOrder::None => return rows,
    };
    let mut out: Vec<Value> = Vec::with_capacity(rows.len());
    let mut run: Vec<Value> = Vec::new();
    for row in rows {
        if run.last().is_some_and(|last| last[key] != row[key]) {
            run.sort_by_key(Value::to_string);
            out.append(&mut run);
        }
        run.push(row);
    }
    run.sort_by_key(Value::to_string);
    out.append(&mut run);
    out
}

/// An audited app over a fresh database with the IPS template, three EHRs
/// and the compositions every case reads; returns the first and third EHR
/// and the name of each id the records and rows carry.
async fn seeded() -> (
    testkit::TestDb,
    PgPool,
    Router,
    [String; 2],
    Vec<(String, String)>,
) {
    let (db, pool) = common::migrated_pool().await;
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
            .with_audit(sender),
    );
    let app = common::build_full(config(), svc, None, Observability::default()).await;
    let (status, _, body) = send(
        &app,
        Request::post(format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(Body::from(ips_opt_xml()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");

    let a = create_ehr(&app).await;
    let b = create_ehr(&app).await;
    let mut names = vec![
        (a.clone(), "EHR-A".to_owned()),
        (b.clone(), "EHR-B".to_owned()),
    ];
    for (ehr, label, archetype, name, origin) in [
        (&a, "alpha@A", ENCOUNTER, "alpha", Some("lab.example")),
        (&b, "beta@B", REPORT, "beta", Some("pacs.example")),
        (&a, "beta@A", ENCOUNTER, "beta", None),
        (&b, "delta@B", REPORT, "delta", Some("lab.example")),
        (&a, "epsilon@A", REPORT, "epsilon", Some("ward.example")),
        (&b, "gamma@B", ENCOUNTER, "gamma", None),
    ] {
        let vo = commit(&app, ehr, &composition(archetype, name, origin)).await;
        names.push((vo, label.to_owned()));
    }
    let mut ips = common::ips_canonical_composition();
    ips.as_object_mut().unwrap().remove("uid");
    let vo = commit(&app, &a, &ips).await;
    names.push((vo, "ips@A".to_owned()));
    let c = create_ehr(&app).await;
    names.push((c.clone(), "EHR-C".to_owned()));
    for n in 0..BEYOND_THE_CAP {
        let origin = format!("site-{n:02}.example");
        let body = composition(PROGRESS, &format!("zeta-{n:02}"), Some(&origin));
        let vo = commit(&app, &c, &body).await;
        names.push((vo, format!("zeta-{n:02}@C")));
    }

    (db, pool, app, [a, c], names)
}

/// What one case observed, as the golden file holds it: the status, the
/// rows masked and compared as `order` says, and the records masked.
fn observation(
    status: StatusCode,
    rows: Value,
    records: &[Value],
    order: RowOrder,
    names: &[(String, String)],
) -> Value {
    let rows = match rows {
        Value::Array(rows) => {
            let masked_rows = rows
                .iter()
                .map(|row| {
                    serde_json::from_str(&masked(&row.to_string(), names))
                        .expect("a masked row is JSON")
                })
                .collect();
            Value::Array(
                compared(masked_rows, order)
                    .into_iter()
                    .map(|row| Value::String(row.to_string()))
                    .collect(),
            )
        }
        other => other,
    };
    let records: Vec<Value> = records
        .iter()
        .map(|record| Value::String(masked(&record.to_string(), names)))
        .collect();
    json!({ "status": status.as_u16(), "rows": rows, "records": records })
}

/// The records and rows of every case hold the bytes the golden file holds.
#[tokio::test]
async fn the_access_records_hold_their_bytes_and_the_rows_their_order() {
    let (_db, pool, app, [a, c], names) = seeded().await;

    let cases = [
        (
            "ordered page with a tie",
            RowOrder::Ties(1),
            "SELECT c/uid/value, c/name/value FROM EHR e CONTAINS COMPOSITION c \
             ORDER BY c/name/value ASC LIMIT 3 OFFSET 1"
                .to_owned(),
        ),
        (
            "whole objects",
            RowOrder::Exact,
            format!(
                "SELECT c FROM EHR e CONTAINS COMPOSITION c[{REPORT}] \
                 ORDER BY c/name/value DESC LIMIT 2"
            ),
        ),
        (
            "unordered single EHR",
            RowOrder::Unordered,
            format!("SELECT c/uid/value FROM EHR e[ehr_id/value='{a}'] CONTAINS COMPOSITION c"),
        ),
        (
            "more origins than the record cap",
            RowOrder::Unordered,
            format!("SELECT c/uid/value FROM EHR e[ehr_id/value='{c}'] CONTAINS COMPOSITION c"),
        ),
        (
            "no row",
            RowOrder::None,
            "SELECT c/uid/value FROM EHR e CONTAINS \
             COMPOSITION c[openEHR-EHR-COMPOSITION.discharge.v1]"
                .to_owned(),
        ),
        (
            "failed",
            RowOrder::None,
            "SELECT SUM(el/value) FROM EHR e CONTAINS COMPOSITION c CONTAINS ELEMENT el".to_owned(),
        ),
    ];
    let mut observed = serde_json::Map::new();
    for (case, order, aql) in &cases {
        let (status, rows, records) = records_of(&pool, &app, &a, query(&app, aql)).await;
        assert!(!records.is_empty(), "{case}: the query is recorded");
        observed.insert(
            (*case).to_owned(),
            observation(status, rows, &records, *order, &names),
        );
    }
    let observed = serde_json::to_string_pretty(&Value::Object(observed)).unwrap();
    let golden = std::fs::read_to_string(golden_path()).expect("the golden file");
    assert_eq!(
        observed,
        golden.trim_end(),
        "the records or rows differ from the golden file"
    );
}
