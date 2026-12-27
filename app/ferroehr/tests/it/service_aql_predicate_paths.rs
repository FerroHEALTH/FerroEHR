// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A predicate on an attribute of an `EHR`, and one whose right-hand side is
//! "another openEHR path" (QUERY master03 §Standard predicate), answer as the
//! same condition in `WHERE`, over a population of several EHRs (#8499).
//!
//! A condition is written once, with `{}` where `WHERE` names the variable.

use std::collections::BTreeSet;

use ferroehr::ids::EhrId;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::{DEFAULT_SYSTEM_ID, FerroEhrService};
use serde_json::{Value, json};

use crate::fixtures::{create_ehr, observation_composition, set_not_queryable, uv};

/// The first cells `aql` answers over the population.
async fn answer(svc: &FerroEhrService, aql: &str) -> BTreeSet<String> {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].as_str().expect("a string").to_owned())
        .collect()
}

/// `condition` as a predicate.
fn inside(condition: &str) -> String {
    condition.replace("{}", "")
}

/// `condition` on the variable `variable` of `WHERE`.
fn beside(condition: &str, variable: &str) -> String {
    condition.replace("{}", &format!("{variable}/"))
}

fn set<S: AsRef<str>>(names: &[S]) -> BTreeSet<String> {
    names.iter().map(|name| name.as_ref().to_owned()).collect()
}

/// Three EHRs created in December, January and March, and one more no
/// population query may answer.
async fn three_ehrs(db: &testkit::TestDb, svc: &FerroEhrService) -> [String; 3] {
    let mut ids = Vec::new();
    for created in [
        "2025-12-31T12:00:00Z",
        "2026-01-15T12:00:00Z",
        "2026-03-01T12:00:00Z",
        "2026-01-20T12:00:00Z",
    ] {
        let ehr = create_ehr(svc).await;
        sqlx::query("UPDATE ehr SET time_created = $1::timestamptz WHERE id = $2")
            .bind(created)
            .bind(ehr.0)
            .execute(&db.pool())
            .await
            .expect("set the creation time");
        ids.push(ehr);
    }
    let hidden = ids.pop().expect("the last EHR");
    set_not_queryable(svc, hidden).await;
    let named: Vec<String> = ids.iter().map(EhrId::to_string).collect();
    named.try_into().expect("three EHRs")
}

/// An EHR answers the system it was created in (RM ehr master04 §Root EHR
/// Object), in every clause, whatever system the server that is asked is (#8536).
#[tokio::test]
async fn an_ehr_answers_the_system_it_was_created_in() {
    let (db, svc) = crate::fixtures::service().await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&db.pool());
    let other = FerroEhrService::new(&pools).with_system_id("other.example.org");
    let here = create_ehr(&svc).await.to_string();
    let there = create_ehr(&other).await.to_string();
    let both = set(&[DEFAULT_SYSTEM_ID, "other.example.org"]);
    for server in [&svc, &other] {
        for select in ["SELECT", "SELECT DISTINCT"] {
            let aql = format!("{select} e/system_id/value FROM EHR e");
            assert_eq!(answer(server, &aql).await, both, "{aql}");
        }
        for (condition, want) in [
            ("{}system_id/value = 'other.example.org'", &there),
            ("{}system_id/value != 'other.example.org'", &here),
        ] {
            for from in [
                format!("EHR e[{}]", inside(condition)),
                format!("EHR e WHERE {}", beside(condition, "e")),
            ] {
                let aql = format!("SELECT e/ehr_id/value FROM {from}");
                assert_eq!(answer(server, &aql).await, set(&[want]), "{aql}");
            }
        }
        for (order, want) in [("ASC", &here), ("DESC", &there)] {
            let aql = format!(
                "SELECT e/ehr_id/value FROM EHR e ORDER BY e/system_id/value {order} LIMIT 1"
            );
            assert_eq!(answer(server, &aql).await, set(&[want]), "{aql}");
        }
    }
}

/// A predicate on `system_id`, on `time_created` with a partial date, and on
/// two attributes of the EHR keeps the EHRs the condition in `WHERE` keeps.
#[tokio::test]
async fn an_ehr_predicate_answers_as_where() {
    let (db, svc) = crate::fixtures::service().await;
    let [december, january, march] = three_ehrs(&db, &svc).await;
    let every = [&december, &january, &march];
    let system = answer(&svc, "SELECT e/system_id/value FROM EHR e").await;
    let system = system.first().expect("the system id");
    let cases: Vec<(String, Vec<&String>)> = vec![
        (
            "{}time_created/value >= '2026-01'".to_owned(),
            vec![&january, &march],
        ),
        ("{}time_created/value < '2026'".to_owned(), vec![&december]),
        (
            "{}time_created >= '2026-01' AND {}time_created < '2026-02'".to_owned(),
            vec![&january],
        ),
        (
            "{}time_created/value = '2026-01-15T12:00:00Z'".to_owned(),
            vec![&january],
        ),
        (
            "{}time_created/value != '2026-01'".to_owned(),
            every.to_vec(),
        ),
        (format!("{{}}system_id/value = '{system}'"), every.to_vec()),
        (format!("{{}}system_id/value != '{system}'"), vec![]),
        ("{}system_id/value = 'elsewhere'".to_owned(), vec![]),
        ("{}system_id != 'elsewhere'".to_owned(), every.to_vec()),
        (
            format!("{{}}system_id/value = 'elsewhere' OR {{}}ehr_id/value = '{march}'"),
            vec![&march],
        ),
        ("{}ehr_id/value = {}system_id/value".to_owned(), vec![]),
        (
            "{}ehr_id/value != {}system_id/value".to_owned(),
            every.to_vec(),
        ),
        (
            "{}time_created/value = {}time_created".to_owned(),
            every.to_vec(),
        ),
        ("{}time_created/value > {}time_created".to_owned(), vec![]),
        ("{}time_created/value = {}ehr_id/value".to_owned(), vec![]),
    ];
    for (condition, want) in cases {
        let predicate = inside(&condition);
        let found = answer(
            &svc,
            &format!("SELECT e/ehr_id/value FROM EHR e[{predicate}]"),
        )
        .await;
        assert_eq!(found, set(&want), "EHR e[{predicate}]");
        let condition = beside(&condition, "e");
        let kept = answer(
            &svc,
            &format!("SELECT e/ehr_id/value FROM EHR e WHERE {condition}"),
        )
        .await;
        assert_eq!(kept, found, "WHERE {condition}");
        let refused = answer(
            &svc,
            &format!("SELECT e/ehr_id/value FROM EHR e WHERE NOT ({condition})"),
        )
        .await;
        let others: BTreeSet<String> = set(&every).difference(&found).cloned().collect();
        assert_eq!(refused, others, "WHERE NOT ({condition})");
    }
}

/// A partial date in an `EHR` predicate narrows what the EHR contains, bound
/// as a parameter too.
#[tokio::test]
async fn an_ehr_predicate_narrows_what_the_ehr_contains() {
    let (db, svc) = crate::fixtures::service().await;
    let [december, january, march] = three_ehrs(&db, &svc).await;
    for ehr in [&december, &january, &march] {
        let id: EhrId = EhrId(ehr.parse().expect("an EHR id"));
        svc.create_composition(id, uv(&observation_composition(ehr, 1.0), "249", None))
            .await
            .expect("commit a composition");
    }
    let request = AqlQueryRequest {
        parameters: serde_json::from_value(json!({ "from": "2026-01", "to": "2026-02" }))
            .expect("query parameters"),
        ..AqlQueryRequest::default()
    };
    let rows = svc
        .execute_aql(
            "SELECT c/name/value FROM EHR e[time_created/value >= $from \
             AND time_created/value < $to] CONTAINS COMPOSITION c",
            None,
            &request,
        )
        .await
        .expect("the query answers")
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .clone();
    assert_eq!(rows, json!([[january]]));
}

/// A quantity with or without a precision.
fn quantity(magnitude: f64, precision: Option<i64>) -> Value {
    let mut value = json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mm[Hg]" });
    if let Some(precision) = precision {
        value["precision"] = precision.into();
    }
    value
}

/// A link of the meaning `meaning` and the type `of_type`.
fn link(meaning: &str, of_type: &str) -> Value {
    json!({
        "_type": "LINK",
        "meaning": { "_type": "DV_TEXT", "value": meaning },
        "type": { "_type": "DV_TEXT", "value": of_type },
        "target": { "_type": "DV_EHR_URI", "value": "ehr://x/1" }
    })
}

/// The composition `name` with `value` in its one `ELEMENT`, named `text`.
fn holding(name: &str, value: Value, links: &[Value], end: Option<&str>) -> Value {
    let mut c = observation_composition(name, 0.0);
    c["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] = value;
    if !links.is_empty() {
        c["links"] = links.into();
    }
    if let Some(end) = end {
        c["context"]["end_time"] = json!({ "_type": "DV_DATE_TIME", "value": end });
    }
    c
}

/// Two EHRs of two compositions each, and an EHR no population query may
/// answer.
async fn compositions(svc: &FerroEhrService) {
    // The one start time of the fixture is 2019-01-28T21:22:19.501Z.
    let start = "2019-01-28T21:22:19,501+00:00";
    let over = |name: &str| {
        holding(
            name,
            quantity(5.0, Some(1)),
            &[link("a", "a"), link("b", "a")],
            Some("2019-01-28T23:22:20+00:00"),
        )
    };
    let under = holding(
        "under",
        quantity(1.0, Some(3)),
        &[link("a", "b"), link("b", "a")],
        Some(start),
    );
    let text = holding(
        "text",
        json!({ "_type": "DV_TEXT", "value": "text" }),
        &[],
        None,
    );
    let bare = holding("bare", quantity(5.0, None), &[], None);
    for committed in [vec![over("over"), text], vec![under, bare]] {
        let ehr = create_ehr(svc).await;
        for c in committed {
            commit(svc, ehr, &c).await;
        }
    }
    let hidden = create_ehr(svc).await;
    commit(svc, hidden, &over("hidden")).await;
    set_not_queryable(svc, hidden).await;
}

async fn commit(svc: &FerroEhrService, ehr: EhrId, c: &Value) {
    svc.create_composition(ehr, uv(c, "249", None))
        .await
        .unwrap_or_else(|e| panic!("create_composition: {e:?}"));
}

const EVERY: [&str; 4] = ["over", "text", "under", "bare"];

/// Two paths of one `ELEMENT` compare as in `WHERE`, by the class of the value
/// each reads, and a path that reads nothing meets no comparison.
#[tokio::test]
async fn two_paths_of_an_element_answer_as_where() {
    let (_db, svc) = crate::fixtures::service().await;
    compositions(&svc).await;
    let from = "FROM EHR e CONTAINS COMPOSITION c";
    let cases: [(&str, &[&str]); 9] = [
        ("{}value/magnitude > {}value/precision", &["over"]),
        ("{}value/precision < {}value/magnitude", &["over"]),
        ("{}value/magnitude <= {}value/precision", &["under"]),
        ("{}value/magnitude != {}value/precision", &["over", "under"]),
        ("{}name/value = {}value/value", &["text"]),
        ("{}name/value != {}value/value", &[]),
        // A text and a number are of two classes.
        ("{}name/value != {}value/magnitude", &[]),
        (
            "{}value/magnitude > {}value/precision OR {}name/value = {}value/value",
            &["over", "text"],
        ),
        (
            "{}value/magnitude > {}value/precision AND {}value/magnitude > 9",
            &[],
        ),
    ];
    for (condition, want) in cases {
        let predicate = inside(condition);
        let found = answer(
            &svc,
            &format!("SELECT c/name/value {from} CONTAINS ELEMENT el[{predicate}]"),
        )
        .await;
        assert_eq!(found, set(want), "el[{predicate}]");
        let condition = beside(condition, "el");
        let kept = answer(
            &svc,
            &format!("SELECT c/name/value {from} CONTAINS ELEMENT el WHERE {condition}"),
        )
        .await;
        assert_eq!(kept, found, "WHERE {condition}");
        // Unknown is no match, so what holds no such element holds the rest.
        let without = answer(
            &svc,
            &format!("SELECT c/name/value {from} NOT CONTAINS ELEMENT el[{predicate}]"),
        )
        .await;
        let others: BTreeSet<String> = set(&EVERY).difference(&found).cloned().collect();
        assert_eq!(without, others, "NOT CONTAINS ELEMENT el[{predicate}]");
    }
}

/// The predicate with the opposite operator keeps what `NOT` keeps in `WHERE`:
/// neither a row whose comparison is unknown.
#[tokio::test]
async fn the_opposite_predicate_answers_as_not() {
    let (_db, svc) = crate::fixtures::service().await;
    compositions(&svc).await;
    let from = "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS ELEMENT el";
    for (op, opposite) in [(">", "<="), ("<", ">="), ("=", "!=")] {
        for (left, right) in [
            ("value/magnitude", "value/precision"),
            ("name/value", "value/value"),
        ] {
            let predicate = format!("{from}[{left} {opposite} {right}]");
            let negated = format!("{from} WHERE NOT el/{left} {op} el/{right}");
            assert_eq!(
                answer(&svc, &predicate).await,
                answer(&svc, &negated).await,
                "{predicate}"
            );
        }
    }
}

/// Paths of a `COMPOSITION` through a list, onto another node and to its
/// version's id compare as in `WHERE`: two paths through one list or node read
/// one element of it.
#[tokio::test]
async fn paths_through_lists_and_nodes_answer_as_where() {
    let (_db, svc) = crate::fixtures::service().await;
    compositions(&svc).await;
    let cases: [(&str, &[&str]); 11] = [
        // `under` has the meaning of one link in the type of another.
        ("{}links/meaning/value = {}links/type/value", &["over"]),
        (
            "{}links/meaning/value != {}links/type/value",
            &["over", "under"],
        ),
        (
            "{}context/end_time/value > {}context/start_time/value",
            &["over"],
        ),
        ("{}context/end_time > {}context/start_time", &["over"]),
        (
            "{}context/end_time/value = {}context/start_time/value",
            &["under"],
        ),
        ("{}context/start_time/value >= '2019'", &EVERY),
        ("{}context/start_time/value < '2019'", &[]),
        (
            "{}content/data/events/time/value > {}content/data/origin/value",
            &EVERY,
        ),
        (
            "{}context/participations/function/value \
             = {}context/participations/performer/name",
            &[],
        ),
        ("{}uid/value != {}name/value", &EVERY),
        ("{}uid/value = {}name/value", &[]),
    ];
    for (condition, want) in cases {
        let predicate = inside(condition);
        let found = answer(
            &svc,
            &format!("SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c[{predicate}]"),
        )
        .await;
        assert_eq!(found, set(want), "c[{predicate}]");
        let condition = beside(condition, "c");
        let kept = answer(
            &svc,
            &format!("SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c WHERE {condition}"),
        )
        .await;
        assert_eq!(kept, found, "WHERE {condition}");
    }
}

/// The composition `name` whose one `OBSERVATION` has an event at each of `times`,
/// the first named "first" and the others "later", with a link beside each.
fn events_at(name: &str, times: &[&str]) -> Value {
    let mut c = observation_composition(name, 1.0);
    let event = c["content"][0]["data"]["events"][0].clone();
    let mut events = Vec::new();
    let mut links = Vec::new();
    for time in times {
        let named = if events.is_empty() { "first" } else { "later" };
        let mut event = event.clone();
        event["time"]["value"] = json!(time);
        event["name"]["value"] = json!(named);
        events.push(event);
        links.push(link(named, time));
    }
    c["content"][0]["data"]["events"] = events.into();
    c["content"][0]["links"] = links.into();
    c
}

/// Two conditions of one predicate hold for one node or one element of a list,
/// as two of a `WHERE` clause do: an event before a period and one after it are
/// no event within it.
#[tokio::test]
async fn two_bounds_of_a_predicate_hold_for_one_value() {
    let (_db, svc) = crate::fixtures::service().await;
    let (december, january, march) = (
        "2025-12-31T12:00:00Z",
        "2026-01-15T12:00:00Z",
        "2026-03-01T12:00:00Z",
    );
    for committed in [
        vec![events_at("around", &[december, march])],
        vec![events_at("within", &[january])],
        vec![events_at("across", &[december, january])],
    ] {
        let ehr = create_ehr(&svc).await;
        for c in committed {
            commit(&svc, ehr, &c).await;
        }
    }
    let time = "{}data/events/time/value";
    let january_only = format!("{time} >= '2026-01-01' AND {time} < '2026-02-01'");
    let cases: [(String, &[&str]); 9] = [
        (january_only.clone(), &["within", "across"]),
        (
            format!("{time} < '2026-01-01' AND {time} >= '2026-01-01'"),
            &[],
        ),
        (
            format!("{january_only} AND {{}}data/events/name/value = 'later'"),
            &["across"],
        ),
        (
            format!("{january_only} AND {{}}name/value != 'none'"),
            &["within", "across"],
        ),
        // Each member of an OR is asked on its own.
        (
            format!("{january_only} OR {time} >= '2026-02-01'"),
            &["around", "within", "across"],
        ),
        (
            format!(
                "{time} >= '2026-01-01' AND {{}}data/events/name/value = 'first' \
                 OR {time} >= '2026-02-01' AND {{}}data/events/name/value = 'later'"
            ),
            &["around", "within"],
        ),
        // Two items of a list inside the node.
        (
            format!("{{}}links/meaning/value = 'later' AND {{}}links/type/value = '{january}'"),
            &["across"],
        ),
        (
            format!("{{}}links/meaning/value = 'first' AND {{}}links/type/value = '{march}'"),
            &[],
        ),
        (
            "{}links/meaning/value != 'first' AND {}links/meaning/value != 'later'".to_owned(),
            &[],
        ),
    ];
    for (condition, want) in cases {
        let predicate = inside(&condition);
        let from = "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c";
        let found = answer(&svc, &format!("{from} CONTAINS OBSERVATION o[{predicate}]")).await;
        assert_eq!(found, set(want), "o[{predicate}]");
        let beside = beside(&condition, "o");
        let kept = answer(
            &svc,
            &format!("{from} CONTAINS OBSERVATION o WHERE {beside}"),
        )
        .await;
        assert_eq!(kept, found, "WHERE {beside}");
        let without = answer(
            &svc,
            &format!("{from} NOT CONTAINS OBSERVATION o[{predicate}]"),
        )
        .await;
        let every = set(&["around", "within", "across"]);
        let others: BTreeSet<String> = every.difference(&found).cloned().collect();
        assert_eq!(without, others, "NOT CONTAINS OBSERVATION o[{predicate}]");
    }
}

/// A path operand on a step of a path: a node, and an item of a list inside a
/// node.
#[tokio::test]
async fn a_path_operand_on_a_step_selects_the_step() {
    let (_db, svc) = crate::fixtures::service().await;
    compositions(&svc).await;
    let items = "c/content/data/events/data/items";
    let cases: [(String, &[&str]); 4] = [
        (
            format!("{items}[value/magnitude > value/precision]/value/magnitude > 0"),
            &["over"],
        ),
        (
            format!("EXISTS {items}[value/magnitude < value/precision]"),
            &["under"],
        ),
        (
            "EXISTS c/links[meaning/value = type/value]".to_owned(),
            &["over"],
        ),
        (
            "NOT EXISTS c/links[meaning/value = type/value]".to_owned(),
            &["text", "under", "bare"],
        ),
    ];
    for (condition, want) in cases {
        let aql =
            format!("SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c WHERE {condition}");
        assert_eq!(answer(&svc, &aql).await, set(want), "{aql}");
    }
}

/// Two attributes of a `VERSION` compare in its predicate as in `WHERE` over
/// every version (QUERY `AqlParser.g4`, `versionPredicate`).
#[tokio::test]
async fn two_paths_of_a_version_answer_as_where() {
    let (_db, svc) = crate::fixtures::service().await;
    compositions(&svc).await;
    let code = "commit_audit/change_type/defining_code/code_string";
    let cases: [(String, &[&str]); 4] = [
        (
            format!("{{}}commit_audit/change_type/value != {{}}{code}"),
            &EVERY,
        ),
        (
            format!("{{}}commit_audit/change_type/value = {{}}{code}"),
            &[],
        ),
        (
            "{}commit_audit/time_committed/value = {}commit_audit/time_committed".to_owned(),
            &EVERY,
        ),
        ("{}uid/value = {}commit_audit/system_id".to_owned(), &[]),
    ];
    for (condition, want) in cases {
        let predicate = inside(&condition);
        let found = answer(
            &svc,
            &format!(
                "SELECT c/name/value FROM EHR e CONTAINS VERSION v[{predicate}] \
                 CONTAINS COMPOSITION c"
            ),
        )
        .await;
        assert_eq!(found, set(want), "v[{predicate}]");
        let condition = beside(&condition, "v");
        let kept = answer(
            &svc,
            &format!(
                "SELECT c/name/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
                 CONTAINS COMPOSITION c WHERE {condition}"
            ),
        )
        .await;
        assert_eq!(kept, found, "WHERE {condition}");
    }
}
