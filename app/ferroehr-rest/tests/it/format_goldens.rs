// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The bytes of every ITS-REST output format, pinned (#7582).
//!
//! Three compositions are committed into one EHR: the IPS composition, an
//! edge-case copy whose free-text value holds quotes, an apostrophe, `&`,
//! `<`, `>`, a backslash, a tab, LF, CR, CJK text and an emoji, and a copy
//! whose value holds U+0001. They are read back on the composition,
//! `EHR_STATUS`, contribution and AQL routes in every format each route
//! serves: canonical JSON, canonical XML, FLAT and STRUCTURED. Each body must
//! equal its committed fixture byte for byte once the values the server mints
//! per run (the ids, the commit times) are replaced by named slots, and each
//! fixture reads back through its format's own reader. The U+0001 composition
//! has no XML form, so its XML read is a `406` (#7583). No openEHR spec
//! governs the fixtures themselves: our own guard.

use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::Router;
use http::{StatusCode, header};
use serde_json::Value;

use crate::common;
use crate::common::{etag_uid, ips_opt_xml, send};

const BASE: &str = "/ferroehr/rest/openehr/v1";
const JSON: &str = "application/json";
const XML: &str = "application/xml";
const FLAT: &str = "application/openehr.wt.flat+json";
const STRUCTURED: &str = "application/openehr.wt.structured+json";

/// The free text the edge-case composition carries: every character class a
/// writer escapes or passes through, each of which XML 1.0 can carry.
const EDGE_TEXT: &str = "quote \" apostrophe ' amp & lt < gt > backslash \\ tab \t lf \n cr \r CJK 中文 kana カナ emoji 🩺 end";

/// The free text the control-character composition carries: U+0001, which
/// JSON escapes and XML 1.0 cannot carry (W3C XML 1.0 §2.2).
const CONTROL_TEXT: &str = "control \u{1} end";

/// The directory of the fixtures.
fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/it/snapshots/formats")
}

/// The vendored IPS composition, without the `uid` a create assigns.
fn ips() -> Value {
    let text = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/ips_canonical.json",
    ))
    .expect("the vendored IPS composition");
    let mut value: Value = serde_json::from_str(&text).expect("the IPS composition parses");
    value
        .as_object_mut()
        .expect("a composition is an object")
        .remove("uid");
    value
}

/// The IPS composition with `text` as the value of its first medication
/// item's name, a free-text `DV_TEXT`, starting at `start`, so the AQL cases
/// order the compositions the same way every run.
fn with_text(text: &str, start: &str) -> Value {
    let mut value = ips();
    *value
        .pointer_mut("/content/0/items/0/description/items/0/value/value")
        .expect("the medication item name") = Value::String(text.to_owned());
    *value
        .pointer_mut("/context/start_time/value")
        .expect("the context start time") = Value::String(start.to_owned());
    value
}

/// One response the fixtures pin: its fixture name, its route and the media
/// type it asks for.
struct Case {
    name: String,
    method: &'static str,
    uri: String,
    accept: &'static str,
    body: Option<String>,
    /// The status the response must have; a fixture pins only a `200`.
    status: StatusCode,
}

/// The committed store the cases read, and the values minted for it, each
/// with the slot that replaces it.
struct Store {
    _db: testkit::TestDb,
    app: Router,
    slots: Vec<(String, String)>,
    cases: Vec<Case>,
}

/// The `uid` of a committed version, read from its `ETag`.
fn uid_of(headers: &header::HeaderMap) -> String {
    etag_uid(headers)
}

/// Commits `composition` as `label` into `ehr`, and adds its slots and the
/// cases that read it and its contribution back.
async fn commit(
    app: &Router,
    ehr: &str,
    label: &str,
    composition: &Value,
    slots: &mut Vec<(String, String)>,
    cases: &mut Vec<Case>,
) {
    let (status, h, body) = send(
        app,
        common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .json(composition.to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{label} commits: {body}");
    let uid = uid_of(&h);
    let vo = uid
        .split("::")
        .next()
        .expect("a versioned object id")
        .to_owned();
    let upper = label.to_uppercase();
    slots.push((vo.clone(), format!("{{{upper}_VO}}")));
    for (format, accept) in [
        ("json", JSON),
        ("xml", XML),
        ("flat", FLAT),
        ("structured", STRUCTURED),
    ] {
        // NOTE: W3C XML 1.0 §2.2 and RFC 9110 §15.5.7, U+0001 has no XML form, so XML is not
        // an acceptable representation of the control-character composition.
        let status = if label == "control" && format == "xml" {
            StatusCode::NOT_ACCEPTABLE
        } else {
            StatusCode::OK
        };
        cases.push(Case {
            name: format!("composition-{label}.{format}"),
            method: "GET",
            uri: format!("{BASE}/ehr/{ehr}/composition/{uid}"),
            accept,
            body: None,
            status,
        });
    }
    let (status, _h, body) = send(
        app,
        common::req(
            "GET",
            format!("{BASE}/ehr/{ehr}/versioned_composition/{vo}/version/{uid}"),
        )
        .accept(JSON)
        .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{label} version reads: {body}");
    let version: Value = serde_json::from_str(&body).expect("the version parses");
    let contribution = version
        .pointer("/contribution/id/value")
        .and_then(Value::as_str)
        .expect("the version names its contribution")
        .to_owned();
    let committed = version
        .pointer("/commit_audit/time_committed/value")
        .and_then(Value::as_str)
        .expect("the version names its commit time")
        .to_owned();
    slots.push((contribution.clone(), format!("{{{upper}_CONTRIBUTION}}")));
    slots.push((committed, format!("{{{upper}_TIME_COMMITTED}}")));
    for (format, accept) in [("json", JSON), ("xml", XML)] {
        cases.push(Case {
            name: format!("contribution-{label}.{format}"),
            method: "GET",
            uri: format!("{BASE}/ehr/{ehr}/contribution/{contribution}"),
            accept,
            body: None,
            status: StatusCode::OK,
        });
    }
}

/// Commits the three compositions into one EHR and lists every case.
async fn store() -> Store {
    let (db, app) = common::app(common::api_config(false)).await;
    let (status, _h, body) = send(
        &app,
        common::req("POST", format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, XML)
            .body(ips_opt_xml())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "the OPT uploads: {body}");
    let (status, h, body) = send(&app, common::req("POST", format!("{BASE}/ehr")).build()).await;
    assert_eq!(status, StatusCode::CREATED, "the EHR is created: {body}");
    let ehr = uid_of(&h);
    let mut slots = vec![(ehr.clone(), "{EHR_ID}".to_owned())];
    let mut cases = Vec::new();
    for (label, composition) in [
        ("ips", ips()),
        ("edge", with_text(EDGE_TEXT, "2030-01-01T00:00:00Z")),
        ("control", with_text(CONTROL_TEXT, "2031-01-01T00:00:00Z")),
    ] {
        commit(&app, &ehr, label, &composition, &mut slots, &mut cases).await;
    }
    let (status, h, body) = send(
        &app,
        common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status"))
            .accept(JSON)
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the EHR_STATUS reads: {body}");
    let status_uid = uid_of(&h);
    slots.push((
        status_uid
            .split("::")
            .next()
            .expect("a versioned object id")
            .to_owned(),
        "{EHR_STATUS_VO}".to_owned(),
    ));
    for (format, accept) in [("json", JSON), ("xml", XML)] {
        cases.push(Case {
            name: format!("ehr_status.{format}"),
            method: "GET",
            uri: format!("{BASE}/ehr/{ehr}/ehr_status/{status_uid}"),
            accept,
            body: None,
            status: StatusCode::OK,
        });
    }
    for (name, aql) in [
        (
            "aql-whole",
            "SELECT c FROM EHR e CONTAINS COMPOSITION c ORDER BY c/context/start_time/value",
        ),
        (
            "aql-paths",
            "SELECT e/ehr_id/value, c/uid/value, c/name/value, c/context/start_time/value \
             FROM EHR e CONTAINS COMPOSITION c ORDER BY c/context/start_time/value",
        ),
    ] {
        cases.push(Case {
            name: format!("{name}.json"),
            method: "POST",
            uri: format!("{BASE}/query/aql"),
            accept: JSON,
            body: Some(serde_json::json!({ "q": aql }).to_string()),
            status: StatusCode::OK,
        });
    }
    Store {
        _db: db,
        app,
        slots,
        cases,
    }
}

/// `body` with every minted value replaced by its slot, longest first so no
/// value is cut inside a longer one.
fn slotted(body: &str, slots: &[(String, String)]) -> String {
    let mut ordered: Vec<&(String, String)> = slots.iter().collect();
    ordered.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
    ordered
        .into_iter()
        .fold(body.to_owned(), |text, (value, slot)| {
            text.replace(value, slot)
        })
}

/// One case's response: the status it must have, the status it had, its
/// content type and its slotted body.
struct Served {
    expected: StatusCode,
    status: StatusCode,
    content_type: String,
    body: String,
}

/// The time a result set states it was created at, which the server mints
/// per query (ITS-REST query `RESULT_SET.meta._created`).
fn result_set_created(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    value
        .pointer("/meta/_created")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Every case's response.
async fn responses(store: &Store) -> BTreeMap<String, Served> {
    let mut out = BTreeMap::new();
    for case in &store.cases {
        let mut request = common::req(case.method, case.uri.clone()).accept(case.accept);
        if let Some(body) = &case.body {
            request = request.json(body.clone());
        }
        let (status, headers, body) = send(&store.app, request.build()).await;
        let content_type = headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let mut slots = store.slots.clone();
        if case.name.starts_with("aql") {
            slots.extend(result_set_created(&body).map(|t| (t, "{RESULT_SET_CREATED}".to_owned())));
        }
        out.insert(
            case.name.clone(),
            Served {
                expected: case.status,
                status,
                content_type,
                body: slotted(&body, &slots),
            },
        );
    }
    out
}

/// `text` with every slot filled by a value of its kind, so a reader that
/// checks an id or a time reads the fixture.
fn filled(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let (before, from) = rest.split_at(open);
        out.push_str(before);
        let slot = from.find('}').map(|close| &from[1..close]).filter(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        });
        if let Some(name) = slot {
            out.push_str(
                if name.ends_with("TIME_COMMITTED") || name.ends_with("CREATED") {
                    "2026-01-01T00:00:00Z"
                } else {
                    "00000000-0000-4000-8000-000000000000"
                },
            );
            rest = &from[name.len() + 2..];
        } else {
            out.push('{');
            rest = &from[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The format part of a fixture name: `xml`, `json`, `flat` or `structured`.
fn format_of(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, format)| format)
}

/// Reads a fixture back through its format's own reader, its slots filled.
fn read_back(name: &str, text: &str) {
    let text = &filled(text);
    let format = format_of(name);
    if format == "xml" {
        let typed = if name.starts_with("composition") {
            openehr_its::xml::runtime::from_xml_rooted::<openehr_rm::prelude::Composition>(
                text,
                "composition",
            )
            .map(|_| ())
        } else if name.starts_with("ehr_status") {
            // NOTE: ITS-XML `Structure.xsd`, an `EHR_STATUS` is a `LOCATABLE`, whose document
            // element is `items` with its class in `xsi:type`.
            openehr_its::xml::runtime::from_xml_rooted::<openehr_rm::prelude::EhrStatus>(
                text, "items",
            )
            .map(|_| ())
        } else {
            return;
        };
        typed.unwrap_or_else(|e| panic!("{name} does not read back as ITS-XML: {e}"));
    } else if name.starts_with("composition") && format == "json" {
        openehr_its::json::from_canonical_json::<openehr_rm::prelude::Composition>(text)
            .unwrap_or_else(|e| panic!("{name} does not read back as canonical JSON: {e}"));
    } else if name.starts_with("ehr_status") && format == "json" {
        openehr_its::json::from_canonical_json::<openehr_rm::prelude::EhrStatus>(text)
            .unwrap_or_else(|e| panic!("{name} does not read back as canonical JSON: {e}"));
    } else {
        serde_json::from_str::<Value>(text).unwrap_or_else(|e| panic!("{name} is not JSON: {e}"));
    }
}

/// Every response has its status; every `200` is of its media type and
/// byte-identical to its fixture.
#[tokio::test]
async fn every_format_matches_its_fixture() {
    let store = store().await;
    let responses = responses(&store).await;
    let mut differing = Vec::new();
    for (name, served) in &responses {
        assert_eq!(served.status, served.expected, "{name}: {}", served.body);
        if served.expected != StatusCode::OK {
            assert!(
                served.content_type.starts_with("application/problem+json"),
                "{name}: a refusal is a problem: {}",
                served.content_type
            );
            continue;
        }
        let path = golden_dir().join(name);
        let committed = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        read_back(name, &committed);
        let expected_type = match format_of(name) {
            "xml" => XML,
            "flat" => FLAT,
            "structured" => STRUCTURED,
            _ => JSON,
        };
        assert!(
            served.content_type.starts_with(expected_type),
            "{name}: content type {}",
            served.content_type
        );
        if committed != served.body {
            let at = committed
                .bytes()
                .zip(served.body.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(committed.len().min(served.body.len()));
            differing.push(format!(
                "{name} differs from byte {at}: fixture {:?}, served {:?}",
                committed.get(at.saturating_sub(40)..(at + 40).min(committed.len())),
                served
                    .body
                    .get(at.saturating_sub(40)..(at + 40).min(served.body.len())),
            ));
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

/// Rewrites the fixtures from the served responses.
#[tokio::test]
#[ignore = "the fixture writer: run it only for a deliberate change to an output format"]
async fn write_the_format_fixtures() {
    let store = store().await;
    std::fs::create_dir_all(golden_dir()).expect("the fixture directory");
    for (name, served) in responses(&store).await {
        assert_eq!(served.status, served.expected, "{name}: {}", served.body);
        if served.expected == StatusCode::OK {
            std::fs::write(golden_dir().join(&name), served.body).expect("write the fixture");
        }
    }
}
