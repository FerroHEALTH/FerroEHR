// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A version the query names by its `uid`, below a `FOLDER` that a `VERSION`
//! stands over, executed against a real `PostgreSQL`.
//!
//! What a `FOLDER` refers to is another object than the one the `VERSION` selects
//! versions of (QUERY master03 §Version predicate, RM common master05), read at its
//! latest version unless the query names one. Each form is asked beside the same
//! one without the folder, or with the `VERSION` on the object itself.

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

/// What a folder contains, and the `WHERE` beside it, that names the version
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

/// Each form that names a version answers that version, the latest or not, as the
/// same query without the folder does.
#[tokio::test]
async fn a_version_named_below_a_folder_is_read() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    for uid in [&filed.first, &filed.second] {
        let want = names(&[uid]);
        let plain = format!(
            "SELECT c/uid/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
             CONTAINS COMPOSITION c[uid/value = '{uid}']"
        );
        assert_eq!(answer(&svc, &plain).await, want, "{plain}");
        for from in filed.folders() {
            for form in naming(uid) {
                let aql = format!("SELECT c/uid/value {from} CONTAINS {form}");
                assert_eq!(answer(&svc, &aql).await, want, "{aql}");
            }
        }
    }
}

/// A parameter names a version as a literal does, in the predicate and in `WHERE`.
#[tokio::test]
async fn a_parameter_names_a_version_below_a_folder() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    for from in filed.folders() {
        for form in [
            "COMPOSITION c[uid/value = $uid]",
            "COMPOSITION c WHERE c/uid/value = $uid",
        ] {
            let aql = format!("SELECT DISTINCT c/uid/value {from} CONTAINS {form}");
            let request = AqlQueryRequest {
                parameters: BTreeMap::from([("uid".to_owned(), json!(filed.first))]),
                ..AqlQueryRequest::default()
            };
            let found = svc
                .execute_aql(&aql, None, &request)
                .await
                .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
                .result_set
                .to_value()
                .expect("the result set renders");
            assert_eq!(found["rows"], json!([[filed.first]]), "{aql}");
        }
    }
}

/// Only the class the query names a version of is read at it: one beside it is
/// read at its latest, and so is one where a side of an `OR` names none.
#[tokio::test]
async fn a_class_whose_version_is_not_named_is_read_at_its_latest() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let (first, second) = (&filed.first, &filed.second);
    for from in filed.folders() {
        let from = format!("{from}[name/value = 'current']");
        let beside = format!(
            "SELECT DISTINCT c/uid/value, d/uid/value {from} \
             CONTAINS (COMPOSITION c[uid/value = '{first}'] AND COMPOSITION d)"
        );
        let found = rows(&svc, &beside).await;
        assert_eq!(found, [json!([first, second])], "{beside}");
        for (form, want) in [
            ("COMPOSITION c".to_owned(), names(&[second])),
            (
                format!("COMPOSITION c[uid/value != '{second}']"),
                names(&[]),
            ),
            (
                format!("COMPOSITION c[uid/value = '{first}' OR uid/value = '{second}']"),
                names(&[first, second]),
            ),
            (
                format!("COMPOSITION c WHERE c/uid/value = '{first}' OR c/uid/value = '{second}'"),
                names(&[first, second]),
            ),
        ] {
            let aql = format!("SELECT c/uid/value {from} CONTAINS {form}");
            assert_eq!(answer(&svc, &aql).await, want, "{aql}");
        }
    }
}

/// Without a `VERSION`, or below one that reads the latest, an earlier version is
/// named in vain, with a folder above it and without (QUERY master03 §Version
/// predicate).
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

/// The content of a named version is that version's, as without the folder.
#[tokio::test]
async fn the_content_of_a_named_version_is_read_from_it() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    for (uid, magnitude) in [(&filed.first, 1.0), (&filed.second, 9.0)] {
        for (named, filter) in [
            (format!("COMPOSITION c[uid/value = '{uid}']"), String::new()),
            (
                "COMPOSITION c".to_owned(),
                format!(" WHERE c/uid/value = '{uid}'"),
            ),
        ] {
            let of = |from: &str| {
                format!(
                    "SELECT DISTINCT c/uid/value, el/value/magnitude {from} CONTAINS {named} \
                     CONTAINS OBSERVATION o CONTAINS ELEMENT el[value/magnitude > 0]{filter}"
                )
            };
            let plain = rows(&svc, &of("FROM EHR e CONTAINS VERSION v[ALL_VERSIONS]")).await;
            assert_eq!(plain.len(), 1, "{plain:?}");
            assert_eq!(plain[0][1].as_f64(), Some(magnitude), "{plain:?}");
            for from in filed.folders() {
                let aql = of(&from);
                assert_eq!(rows(&svc, &aql).await, plain, "{aql}");
            }
        }
    }
}

/// `NOT CONTAINS` leaves out the folders that `CONTAINS` keeps, for each version
/// of what a folder refers to, and keeps them all for one of another EHR.
#[tokio::test]
async fn not_contains_a_named_version_is_the_absence_of_it() {
    let (_db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let every = names(&["root", "current", "elsewhere", "bare"]);
    for (uid, held) in [
        (&filed.first, names(&["root", "current"])),
        (&filed.second, names(&["root", "current"])),
        (&filed.foreign, names(&[])),
    ] {
        for from in filed.folders() {
            let of = |link: &str| {
                format!("SELECT f/name/value {from} {link} COMPOSITION c[uid/value = '{uid}']")
            };
            assert_eq!(answer(&svc, &of("CONTAINS")).await, held, "{from}");
            let rest: BTreeSet<String> = every.difference(&held).cloned().collect();
            assert_eq!(answer(&svc, &of("NOT CONTAINS")).await, rest, "{from}");
        }
    }
}

/// A named version of another EHR, or of a restricted object, answers nothing.
#[tokio::test]
async fn a_named_version_out_of_reach_answers_nothing() {
    let (db, svc) = crate::fixtures::service().await;
    let filed = Filed::new(&svc).await;
    let nothing = async |uid: &str| {
        for from in filed.folders() {
            for form in naming(uid) {
                let aql = format!("SELECT c/uid/value {from} CONTAINS {form}");
                assert_eq!(rows(&svc, &aql).await, Vec::<Value>::new(), "{aql}");
            }
        }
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

/// A folder in a folder is read at the version the query names: any of the object
/// its parent refers to, and the one its parent is of when it is nested by value.
#[tokio::test]
async fn a_version_named_of_a_folder_in_a_folder_is_read() {
    let (_db, svc) = crate::fixtures::service().await;
    let (_, old, versions) = two_folder_objects(&svc).await;
    let first = format!("[uid/value = '{}']", versions[0]);
    let none = "COMPOSITION d[name/value = 'none']";
    for (scope, uid, parents, read) in [
        ("[ALL_VERSIONS]", &old, vec!["root 1", "root 2"], "old"),
        (first.as_str(), &old, vec!["root 1"], "old"),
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
    // The same version, selected by a VERSION on the inner folder.
    let own = format!(
        "SELECT g/name/value FROM EHR e CONTAINS FOLDER f \
         CONTAINS VERSION w[uid/value = '{old}'] CONTAINS FOLDER g"
    );
    assert_eq!(answer(&svc, &own).await, names(&["old"]), "{own}");
}
