// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `uid` predicate on what a `FOLDER` refers to, below a `VERSION`, executed
//! against a real `PostgreSQL`.
//!
//! What a `FOLDER` refers to is another object than the one the `VERSION` selects
//! versions of (RM common master05), and a query "is applied only to the latest
//! version" of an object no `VERSION` stands on (QUERY master03 §Version predicate).
//! A condition on the `uid` filters that version and selects no other, and a
//! `VERSION` on the object itself selects the one it names.

use std::collections::{BTreeMap, BTreeSet};

use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};

use crate::fixtures::{create_ehr, folder, object, observation_composition, uv, vo_of};
use crate::service_aql_version_containment::{answer, commit, referring, rows, two_folder_objects};

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Two versions of a composition the folder "current" refers to, and one of
/// another EHR the folder "elsewhere" refers to.
struct Filed {
    /// The version uid of the directory.
    directory: String,
    /// The first version, of magnitude 1.
    first: String,
    /// The latest version, of magnitude 9.
    second: String,
    /// The version in the other EHR.
    foreign: String,
}

impl Filed {
    async fn new(svc: &FerroEhrService) -> Self {
        let (ehr, other) = (create_ehr(svc).await, create_ehr(svc).await);
        let first = commit(svc, ehr, "alpha", 1.0).await;
        let next = observation_composition("beta", 9.0);
        let second = svc
            .update_composition(ehr, object(vo_of(&first)), uv(&next, "251", Some(&first)))
            .await
            .expect("the composition is amended")
            .version_uid();
        let foreign = commit(svc, other, "alpha", 1.0).await;
        let mut root = folder("root");
        root["folders"] = json!([
            referring("current", &first, "local"),
            referring("elsewhere", &foreign, "local"),
            folder("bare")
        ]);
        let directory = Box::pin(svc.create_directory(ehr, uv(&root, "249", None)))
            .await
            .expect("the directory is created")
            .uid;
        Self {
            directory,
            first,
            second,
            foreign,
        }
    }

    /// The `FROM` clauses down to a folder a `VERSION` stands over.
    fn folders(&self) -> [String; 3] {
        [
            "[ALL_VERSIONS]".to_owned(),
            "[commit_audit/change_type/value != 'deleted']".to_owned(),
            format!("[uid/value = '{}']", self.directory),
        ]
        .map(|scope| format!("FROM EHR e CONTAINS VERSION v{scope} CONTAINS FOLDER f"))
    }
}

/// What a folder contains, and the `WHERE` beside it, that asks for the version
/// `uid` as `c`.
fn naming(uid: &str) -> [String; 7] {
    [
        format!("COMPOSITION c[uid/value = '{uid}']"),
        format!("(COMPOSITION c[uid/value = '{uid}'] OR ELEMENT el)"),
        format!("(COMPOSITION c[uid/value = '{uid}'] OR COMPOSITION d[name/value = 'none'])"),
        format!("(COMPOSITION c[uid/value = '{uid}'] AND COMPOSITION d)"),
        format!("COMPOSITION c WHERE c/uid/value = '{uid}'"),
        format!("COMPOSITION c WHERE c/uid/value MATCHES {{'{uid}'}}"),
        format!("(COMPOSITION c OR ELEMENT el) WHERE c/uid/value = '{uid}'"),
    ]
}

/// The clause down to a folder's reference that a `VERSION` of its own stands on.
const OWN: &str = "FROM EHR e CONTAINS FOLDER f CONTAINS VERSION w[ALL_VERSIONS]";

/// An earlier version asked for by its `uid` answers nothing in any form, the
/// latest answers itself, and a `VERSION` on the composition reaches both.
#[tokio::test]
async fn an_earlier_version_below_a_folder_answers_nothing() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    for (uid, want) in [
        (&filed.first, names(&[])),
        (&filed.second, names(&[&filed.second])),
    ] {
        for from in filed.folders() {
            for form in naming(uid) {
                let aql = format!("SELECT c/uid/value {from} CONTAINS {form}");
                assert_eq!(answer(&svc, &aql).await, want, "{aql}");
            }
        }
        for form in [
            format!("COMPOSITION c[uid/value = '{uid}']"),
            format!("COMPOSITION c WHERE c/uid/value = '{uid}'"),
        ] {
            let aql = format!("SELECT c/uid/value {OWN} CONTAINS {form}");
            assert_eq!(answer(&svc, &aql).await, names(&[uid]), "{aql}");
        }
    }
}

/// A parameter answers as the literal does, in the predicate and in `WHERE`.
#[tokio::test]
async fn a_uid_parameter_below_a_folder_answers_as_the_literal() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let own = OWN.to_owned();
    let mut cases = vec![(&own, &filed.first, json!([[filed.first]]))];
    let folders = filed.folders();
    for from in &folders {
        cases.push((from, &filed.first, json!([])));
        cases.push((from, &filed.second, json!([[filed.second]])));
    }
    for (from, uid, want) in cases {
        for form in [
            "COMPOSITION c[uid/value = $uid]",
            "COMPOSITION c WHERE c/uid/value = $uid",
        ] {
            let aql = format!("SELECT DISTINCT c/uid/value {from} CONTAINS {form}");
            let request = AqlQueryRequest {
                parameters: BTreeMap::from([("uid".to_owned(), json!(uid))]),
                ..AqlQueryRequest::default()
            };
            let found = svc
                .execute_aql(&aql, None, &request)
                .await
                .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
                .result_set
                .to_value()
                .expect("the result set renders");
            assert_eq!(found["rows"], want, "{aql}");
        }
    }
}

/// A condition filters the latest version: with one side of an `OR` that holds
/// for it, the answer is that version and no earlier one.
#[tokio::test]
async fn a_condition_on_the_uid_filters_the_latest_version() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let (first, second) = (&filed.first, &filed.second);
    for (condition, holds) in [
        (format!("uid/value != '{second}'"), false),
        (format!("uid/value != '{first}'"), true),
        (
            format!("uid/value = '{first}' OR uid/value = '{second}'"),
            true,
        ),
        (
            format!("uid/value = '{first}' OR name/value = 'beta'"),
            true,
        ),
        (
            format!("uid/value = '{first}' OR name/value = 'alpha'"),
            false,
        ),
    ] {
        let want = if holds { names(&[second]) } else { names(&[]) };
        let filter = condition
            .replace("uid/value", "c/uid/value")
            .replace("name/value", "c/name/value");
        for from in filed.folders() {
            for form in [
                format!("COMPOSITION c[{condition}]"),
                format!("COMPOSITION c WHERE {filter}"),
            ] {
                let aql =
                    format!("SELECT c/uid/value {from}[name/value = 'current'] CONTAINS {form}");
                assert_eq!(answer(&svc, &aql).await, want, "{aql}");
            }
        }
    }
}

/// Without a `VERSION`, or below one that reads the latest, an earlier version
/// answers nothing, with a folder above it and without.
#[tokio::test]
async fn an_earlier_version_is_not_read_without_a_version() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    for (uid, want) in [
        (&filed.first, names(&[])),
        (&filed.second, names(&[&filed.second])),
    ] {
        for above in [
            "",
            "FOLDER f CONTAINS ",
            "VERSION v CONTAINS FOLDER f CONTAINS ",
        ] {
            let aql = format!(
                "SELECT c/uid/value FROM EHR e CONTAINS {above}COMPOSITION c[uid/value = '{uid}']"
            );
            assert_eq!(answer(&svc, &aql).await, want, "{aql}");
        }
    }
}

/// `NOT CONTAINS` keeps the folders that `CONTAINS` leaves out: every one for an
/// earlier version, unless a `VERSION` on the composition reaches it.
#[tokio::test]
async fn not_contains_a_uid_is_the_absence_of_that_version() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let every = names(&["root", "current", "elsewhere", "bare"]);
    let holding = names(&["root", "current"]);
    let own = "VERSION w[ALL_VERSIONS] CONTAINS ";
    for (uid, version, held) in [
        (&filed.first, "", names(&[])),
        (&filed.first, own, holding.clone()),
        (&filed.second, "", holding.clone()),
        (&filed.second, own, holding),
        (&filed.foreign, "", names(&[])),
        (&filed.foreign, own, names(&[])),
    ] {
        for from in filed.folders() {
            let of = |link: &str| {
                format!(
                    "SELECT f/name/value {from} {link} {version}COMPOSITION c[uid/value = '{uid}']"
                )
            };
            let kept = of("CONTAINS");
            assert_eq!(answer(&svc, &kept).await, held, "{kept}");
            let rest: BTreeSet<String> = every.difference(&held).cloned().collect();
            let left = of("NOT CONTAINS");
            assert_eq!(answer(&svc, &left).await, rest, "{left}");
        }
    }
}

/// A version of another EHR, or of a restricted object, answers nothing, with a
/// `VERSION` on the composition too.
#[tokio::test]
async fn a_version_out_of_reach_below_a_folder_answers_nothing() {
    let (db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let nothing = async |uid: &str| {
        for from in filed.folders() {
            for form in naming(uid) {
                let aql = format!("SELECT c/uid/value {from} CONTAINS {form}");
                assert_eq!(rows(&svc, &aql).await, Vec::<Value>::new(), "{aql}");
            }
        }
        let own = format!("SELECT c/uid/value {OWN} CONTAINS COMPOSITION c[uid/value = '{uid}']");
        assert_eq!(rows(&svc, &own).await, Vec::<Value>::new(), "{own}");
    };
    nothing(&filed.foreign).await;
    sqlx::query("UPDATE vo_head SET restricted_at = now() WHERE vo_id = $1::uuid")
        .bind(vo_of(&filed.first))
        .execute(&db.pool())
        .await
        .expect("mark the object");
    nothing(&filed.first).await;
    nothing(&filed.second).await;
}

/// The `uid` of a folder nested by value is that of the version its parent is of,
/// and one its parent refers to answers for its latest version alone.
#[tokio::test]
async fn a_uid_of_a_folder_in_a_folder_filters_the_version_read() {
    let (_db, svc) = crate::fixtures::service().await;
    let (_, old, versions) = two_folder_objects(&svc).await;
    let current = "SELECT v/uid/value FROM EHR e CONTAINS VERSION v \
                   CONTAINS FOLDER g[name/value = 'new']";
    let current = answer(&svc, current).await;
    let new = current.first().expect("the latest version");
    let first = format!("[uid/value = '{}']", versions[0]);
    let none = "COMPOSITION d[name/value = 'none']";
    for (scope, uid, parents, read) in [
        ("[ALL_VERSIONS]", &old, vec![], "old"),
        ("[ALL_VERSIONS]", new, vec!["root 1", "root 2"], "new"),
        (first.as_str(), new, vec!["root 1"], "new"),
        ("[ALL_VERSIONS]", &versions[0], vec!["root 1"], "inner 1"),
        ("[ALL_VERSIONS]", &versions[1], vec!["root 2"], "inner 2"),
    ] {
        let from = format!("FROM EHR e CONTAINS VERSION v{scope} CONTAINS FOLDER f");
        let want: Vec<Value> = parents.iter().map(|f| json!([f, read])).collect();
        for form in [
            format!("FOLDER g[uid/value = '{uid}']"),
            format!("(FOLDER g[uid/value = '{uid}'] AND FOLDER h)"),
            format!("FOLDER g WHERE g/uid/value = '{uid}'"),
            format!("(FOLDER g OR {none}) WHERE g/uid/value = '{uid}'"),
        ] {
            let aql = format!(
                "SELECT DISTINCT f/name/value, g/name/value {from} CONTAINS {form} \
                 ORDER BY f/name/value"
            );
            assert_eq!(rows(&svc, &aql).await, want, "{aql}");
        }
    }
    // The earlier version, selected by a VERSION on the inner folder.
    let own = format!("SELECT g/name/value {OWN} CONTAINS FOLDER g[uid/value = '{old}']");
    assert_eq!(answer(&svc, &own).await, names(&["old"]), "{own}");
}
