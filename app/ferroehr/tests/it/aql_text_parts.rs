// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A search by a part of a text in the party store: a rare part reads the
//! parties that hold it and not every party, whatever archetype and path the
//! text is at, and the answers are those of the `LIKE` alone. No openEHR spec
//! governs access paths: our own design.

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::db::domain::DomainPools;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};
use sqlx::{Executor as _, PgPool};

use crate::latest_head_fan_out::grow;
use crate::patient_fixtures::{FEMALE, elsewhere, patient, service};
use crate::policy_fixtures::create;
use crate::storage_plans::{EXPLAIN, aql_sql_with, explain_tx};

/// The persons with a common name.
const PERSONS: u32 = 5_000;

/// The most node rows a search for one person reads, dropped ones included.
const FEW: f64 = 200.0;

/// The index a part of a text enters through.
const INDEX: &str = "idx_node_hot_value_grams";

/// The most bytes of WAL block data one `PERSON` commit writes to [`INDEX`],
/// the merge of its pending list included.
const CEILING: i64 = 4_096;

/// The path of a text the identities hold by itself.
const NAME: &str = "p/identities/details/items/value/value";

/// The path of a text the identities hold in a cluster.
const NESTED: &str = "p/identities/details/items/items/value/value";

/// `name` in a cluster of the identity of a `PERSON` of another archetype and
/// of no template.
fn nested(name: &str) -> Value {
    let mut person = elsewhere(&[("legal identity", &[])]);
    person["identities"][0]["details"]["items"] = json!([{
        "_type": "CLUSTER", "archetype_node_id": "at0071",
        "name": { "_type": "DV_TEXT", "value": "Parts" },
        "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0072",
            "name": { "_type": "DV_TEXT", "value": "Part" },
            "value": { "_type": "DV_TEXT", "value": name } }]
    }]);
    person
}

/// Creates the `PERSON` `body` and answers its version id.
async fn person(svc: &FerroEhrService, body: &Value) -> String {
    let (_, uid) = create(svc, PartyKind::Person, body)
        .await
        .expect("the person is created");
    serde_json::to_value(uid)
        .expect("a version id")
        .as_str()
        .expect("a string")
        .to_owned()
}

/// Adds [`PERSONS`] copies of the person `of`, each with a name of its own.
async fn crowd(pool: &PgPool, of: &str) {
    let vo = of.split("::").next().expect("the object of the version");
    let id = "('00000000-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let of = format!("b.vo_id = '{vo}'");
    for table in ["version", "vo_head"] {
        grow(pool, (table, PERSONS), &of, &[("vo_id", id)]).await;
    }
    let text = "CASE WHEN b.value_type = 'DV_TEXT' THEN 'Proef ' || i ELSE b.value_text END";
    grow(
        pool,
        ("node", PERSONS),
        &of,
        &[("vo_id", id), ("value_text", text)],
    )
    .await;
}

/// The node rows the plan `node` read, those a filter or a recheck dropped
/// included, and the indexes it used.
fn read(node: &Value, indexes: &mut Vec<String>) -> f64 {
    let number = |member: &str| node.get(member).and_then(Value::as_f64).unwrap_or(0.0);
    if let Some(index) = node.get("Index Name").and_then(Value::as_str) {
        indexes.push(index.to_owned());
    }
    let own = if node.get("Relation Name").and_then(Value::as_str) == Some("node_hot") {
        (number("Actual Rows")
            + number("Rows Removed by Filter")
            + number("Rows Removed by Index Recheck"))
            * number("Actual Loops")
    } else {
        0.0
    };
    node.get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .fold(own, |sum, child| sum + read(child, indexes))
}

/// A rare part of a name enters by the index over a store of thousands of
/// persons: at one path in four spellings, at two paths in one query, beside
/// an identifier, and in a count.
#[tokio::test]
async fn a_rare_part_of_a_name_reads_the_persons_who_hold_it() {
    let (db, svc) = service().await;
    let pools = DomainPools::from_shared(&db.pool());
    let common = person(&svc, &patient("Proef", "1980-01-01", FEMALE)).await;
    person(&svc, &patient("Xantippe Voorbeeld", "1980-01-01", FEMALE)).await;
    crowd(&pools.party, &common).await;
    for table in ["version", "vo_head", "node"] {
        pools
            .party
            .execute(sqlx::AssertSqlSafe(format!("VACUUM (ANALYZE) {table}")))
            .await
            .expect("take the statistics of the grown store");
    }
    let mut parameters = Params::default();
    let spelled = ["*antip*", "*Antip*", "*ANTIP*", "*aNtip*"];
    for (index, spelling) in spelled.iter().enumerate() {
        parameters = parameters.with(format!("name{index}"), ParamValue::Str((*spelling).into()));
    }
    let any = |path: &str| {
        (0..spelled.len())
            .map(|index| format!("{path} LIKE $name{index}"))
            .collect::<Vec<_>>()
            .join(" OR ")
    };
    let (own, inside) = (any(NAME), any(NESTED));
    for (columns, condition, order) in [
        ("p", format!("({own})"), " ORDER BY p/uid/value DESC"),
        (
            "p",
            format!("({own} OR {inside})"),
            " ORDER BY p/uid/value DESC",
        ),
        (
            "p",
            format!("{own} OR p/details/items/value/id = 'SYN-1'"),
            " ORDER BY p/uid/value DESC",
        ),
        ("COUNT(p/uid/value)", own.clone(), ""),
    ] {
        let aql = format!("SELECT {columns} FROM PERSON p WHERE {condition}{order}");
        let limit = (!order.is_empty()).then_some(51);
        let prepared = aql_sql_with(&aql, &parameters, Vec::new(), limit);
        let mut tx = explain_tx(&pools.party).await;
        let plan: Value = sqlx::query_scalar_with(
            sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
            prepared.values,
        )
        .fetch_one(&mut *tx)
        .await
        .expect("explain the search");
        tx.rollback().await.expect("roll the explain back");
        let mut indexes = Vec::new();
        let rows = read(plan.pointer("/0/Plan").expect("the plan"), &mut indexes);
        assert!(
            indexes.iter().any(|index| index == INDEX),
            "{aql} enters by {INDEX}: {indexes:?}"
        );
        assert!(
            rows <= FEW,
            "{aql} read {rows} node rows of {PERSONS} persons: {plan:#}"
        );
    }
}

/// A `LIKE` answers what it answered without the index (QUERY master03 §LIKE):
/// the case and the accents of the letters count, a wildcard parts the runs,
/// an escaped one is a character, and a part too short for the index finds its
/// persons too. A page, a list in no order and a count agree.
#[tokio::test]
async fn a_part_of_a_name_answers_what_the_pattern_matches() {
    let (_db, svc) = service().await;
    let names = [
        "Zoë Proef",
        "Zoe Proef",
        "Zoe\u{308} Proef",
        "ZOË PROEF",
        "Ada 50%-deel",
        "Bo A_b*c?",
        r"Eva a\b",
        "李小龙",
        "Kamer 4711-8",
        "Jan",
    ];
    let mut uids = Vec::new();
    for (index, name) in names.iter().enumerate() {
        // The last name is held in a cluster, which only the nested path reads.
        let body = if index + 1 == names.len() {
            nested(name)
        } else {
            patient(name, "1980-01-01", FEMALE)
        };
        uids.push(person(&svc, &body).await);
    }
    for (pattern, held) in [
        ("*Proef*", vec![0, 1, 2]),
        ("*PROEF*", vec![3]),
        ("*proef*", vec![]),
        ("*Zoë*", vec![0]),
        ("*Zoe*", vec![1, 2]),
        ("*Zoe\u{308}*", vec![2]),
        ("Zoe*", vec![1, 2]),
        ("Zoe", vec![]),
        ("*roef", vec![0, 1, 2]),
        ("*Zo? Pro*", vec![0, 1]),
        ("Z*oef", vec![0, 1, 2]),
        ("*50%*", vec![4]),
        ("*A_b*", vec![5]),
        (r"*b\*c\?*", vec![5]),
        (r"*a\\b*", vec![6]),
        ("*小龙*", vec![7]),
        ("*李小龙*", vec![7]),
        ("*4711*", vec![8]),
        ("*r 4711-8", vec![8]),
        ("*Jan*", vec![9]),
        ("*da*", vec![4]),
        ("*1980-01*", vec![]),
    ] {
        let expected = |held: &[usize]| {
            let mut rows: Vec<&String> = held.iter().filter_map(|index| uids.get(*index)).collect();
            rows.sort_unstable();
            rows.reverse();
            Value::Array(rows.into_iter().map(|uid| json!([uid])).collect())
        };
        let request = AqlQueryRequest {
            parameters: [("part".to_owned(), json!(pattern))].into(),
            ..AqlQueryRequest::default()
        };
        let clause = format!("FROM PERSON p WHERE {NAME} LIKE $part OR {NESTED} LIKE $part");
        let answer = async |aql: String| {
            svc.execute_aql(&aql, None, &request)
                .await
                .expect("the search is answered")
                .result_set
                .to_value()
                .expect("a result set")["rows"]
                .take()
        };
        let page = format!("SELECT p/uid/value {clause} ORDER BY p/uid/value DESC LIMIT 51");
        assert_eq!(answer(page).await, expected(&held), "{pattern}");
        let mut loose = answer(format!("SELECT p/uid/value {clause} LIMIT 51")).await;
        if let Some(rows) = loose.as_array_mut() {
            rows.sort_by_key(|row| std::cmp::Reverse(row[0].as_str().map(ToOwned::to_owned)));
        }
        assert_eq!(loose, expected(&held), "{pattern} in no order");
        let count = answer(format!("SELECT COUNT(p/uid/value) {clause}")).await;
        assert_eq!(count, json!([[held.len()]]), "{pattern} counted");
    }
}

/// What a `PERSON` commit writes to the index, its share of the merge of the
/// pending list included. The case prints the bytes of every relation.
#[tokio::test]
async fn a_person_commit_writes_few_bytes_to_the_index() {
    const COMMITS: i64 = 50;
    let (db, svc) = service().await;
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    pool.execute("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .await
        .expect("pg_walinspect is installed");
    let position = "SELECT pg_current_wal_insert_lsn()::text";
    let from: String = sqlx::query_scalar(position)
        .fetch_one(&pool)
        .await
        .expect("the LSN is read");
    for index in 0..COMMITS {
        let name = format!("Ada Voorbeeld {index}");
        person(&svc, &patient(&name, "1980-01-01", FEMALE)).await;
    }
    sqlx::query("SELECT gin_clean_pending_list($1::regclass)")
        .bind(INDEX)
        .execute(&pools.party)
        .await
        .expect("the pending list is merged");
    let to: String = sqlx::query_scalar(position)
        .fetch_one(&pool)
        .await
        .expect("the LSN is read");
    let written = crate::access_log_wal::wal_by_relation(&pool, &from, &to).await;
    for (relation, data, _) in &written {
        eprintln!("{relation}: {} bytes a commit", data.div_euclid(COMMITS));
    }
    let index: i64 = written
        .iter()
        .filter(|(relation, _, _)| relation.ends_with(INDEX))
        .map(|(_, data, _)| data)
        .sum();
    assert!(index > 0, "the index is written: {written:?}");
    assert!(
        index <= CEILING * COMMITS,
        "a commit writes {} bytes to the index, over {CEILING}",
        index.div_euclid(COMMITS)
    );
}
