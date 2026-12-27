// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `VERSION` under `OR` and `NOT CONTAINS` (QUERY master03 §Containment, §Version
//! predicate; `AqlParser.g4`, `containsExpr` over a `versionClassExpr`), executed
//! against a real `PostgreSQL` (shared testkit harness, #8499).
//!
//! `NOT CONTAINS` is "the absence of any containment relationship", so each
//! form keeps the EHRs that the same `VERSION` under `CONTAINS` leaves out.

use std::collections::BTreeSet;

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use openehr_base::prelude::ObjectVersionId;
use serde_json::{Value, json};

use crate::fixtures::{
    create_ehr, deleting, folder, object, observation_composition, set_not_queryable, uv, vo_of,
};

/// The rows `aql` answers over the population.
async fn rows(svc: &FerroEhrService, aql: &str) -> Vec<Value> {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders")["rows"]
        .as_array()
        .expect("rows")
        .clone()
}

/// The first cells `aql` answers over the population.
async fn answer(svc: &FerroEhrService, aql: &str) -> BTreeSet<String> {
    rows(svc, aql)
        .await
        .iter()
        .map(|row| row[0].as_str().expect("a string").to_owned())
        .collect()
}

/// The EHRs the containment `from` keeps.
async fn ehrs(svc: &FerroEhrService, from: &str) -> BTreeSet<String> {
    answer(svc, &format!("SELECT e/ehr_id/value FROM EHR e {from}")).await
}

async fn commit(svc: &FerroEhrService, ehr: EhrId, name: &str, magnitude: f64) -> String {
    let c = observation_composition(name, magnitude);
    svc.create_composition(ehr, uv(&c, "249", None))
        .await
        .unwrap_or_else(|e| panic!("create_composition: {e:?}"))
        .version_uid()
}

/// Four EHRs a population query answers, and one more it may not.
struct Store {
    /// Holds a composition "alpha" that is named "beta" since.
    amended: String,
    /// Holds a composition "alpha".
    kept: String,
    /// Held a composition "alpha", which is deleted.
    deleted: String,
    /// Never held a composition.
    empty: String,
    /// The first version of the amended composition.
    first: String,
    /// The version in the EHR no population query answers.
    hidden: String,
}

impl Store {
    async fn new(svc: &FerroEhrService) -> Self {
        let (amended, kept) = (create_ehr(svc).await, create_ehr(svc).await);
        let (deleted, empty) = (create_ehr(svc).await, create_ehr(svc).await);
        let first = commit(svc, amended, "alpha", 1.0).await;
        let next = observation_composition("beta", 9.0);
        svc.update_composition(
            amended,
            object(vo_of(&first)),
            uv(&next, "251", Some(&first)),
        )
        .await
        .expect("the composition is amended");
        commit(svc, kept, "alpha", 5.0).await;
        let gone: ObjectVersionId = commit(svc, deleted, "alpha", 5.0)
            .await
            .parse()
            .expect("a version uid");
        Box::pin(svc.delete_composition(deleted, &gone, deleting(Some(gone.clone())), &Unscoped))
            .await
            .expect("the composition deletes");
        let hidden = create_ehr(svc).await;
        let version = commit(svc, hidden, "alpha", 5.0).await;
        set_not_queryable(svc, hidden).await;
        Self {
            amended: amended.to_string(),
            kept: kept.to_string(),
            deleted: deleted.to_string(),
            empty: empty.to_string(),
            first,
            hidden: version,
        }
    }

    fn every(&self) -> BTreeSet<String> {
        [&self.amended, &self.kept, &self.deleted, &self.empty]
            .map(Clone::clone)
            .into()
    }
}

fn set(ids: &[&String]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).clone()).collect()
}

/// Each scope, over a class, over a chain and over none, keeps under `OR` what
/// it keeps under `CONTAINS`, and under `NOT CONTAINS` the rest.
#[tokio::test]
async fn a_version_under_or_and_not_contains_answers_as_under_contains() {
    let (_db, svc) = crate::fixtures::service().await;
    let store = Store::new(&svc).await;
    let (amended, kept, deleted) = (&store.amended, &store.kept, &store.deleted);
    let first = format!("[uid/value = '{}']", store.first);
    let hidden = format!("[uid/value = '{}']", store.hidden);
    let alpha = " CONTAINS COMPOSITION c[name/value = 'alpha']";
    let observed = " CONTAINS COMPOSITION c CONTAINS OBSERVATION o";
    let low = " CONTAINS OBSERVATION o CONTAINS ELEMENT el[value/magnitude < 3]";
    let removed = "[commit_audit/change_type/value = 'deleted']";
    let nobody = "[commit_audit/committer/external_ref/id/value != 'nobody']";
    let cases: Vec<(String, BTreeSet<String>)> = vec![
        // The latest version: the deleting one holds no composition.
        (alpha.to_owned(), set(&[kept])),
        (format!("[LATEST_VERSION]{alpha}"), set(&[kept])),
        (observed.to_owned(), set(&[amended, kept])),
        (low.to_owned(), set(&[])),
        // Every version, the one before a deletion included.
        (
            format!("[ALL_VERSIONS]{alpha}"),
            set(&[amended, kept, deleted]),
        ),
        (format!("[ALL_VERSIONS]{low}"), set(&[amended])),
        // A predicate reads every version it holds for.
        (
            format!("[commit_audit/change_type/value = 'creation']{alpha}"),
            set(&[amended, kept, deleted]),
        ),
        (
            format!("[commit_audit/change_type/value != 'creation']{observed}"),
            set(&[amended]),
        ),
        (
            format!("[commit_audit/time_committed/value > '2999-01-01']{observed}"),
            set(&[]),
        ),
        (
            format!("[commit_audit/time_committed/value < '2999-01-01']{observed}"),
            set(&[amended, kept, deleted]),
        ),
        (first.clone(), set(&[amended])),
        (format!("{first}{alpha}"), set(&[amended])),
        (format!("{first} CONTAINS EHR_STATUS s"), set(&[])),
        // A version that deletes its object is a version and holds no class.
        (removed.to_owned(), set(&[deleted])),
        (format!("{removed} CONTAINS COMPOSITION c"), set(&[])),
        // A committer without a reference is unknown to the comparison.
        (format!("{nobody}{observed}"), set(&[])),
        // An EHR no population query answers does not show.
        (hidden.clone(), set(&[])),
        // Every EHR holds an EHR_STATUS, and so a version.
        (String::new(), store.every()),
        (
            "[ALL_VERSIONS] NOT CONTAINS EHR_ACCESS a".to_owned(),
            store.every(),
        ),
        (
            "[ALL_VERSIONS] NOT CONTAINS (EHR_STATUS s OR EHR_ACCESS a)".to_owned(),
            set(&[amended, kept, deleted]),
        ),
        (
            format!("{removed} NOT CONTAINS COMPOSITION c"),
            set(&[deleted]),
        ),
        (format!("{first} NOT CONTAINS COMPOSITION c"), set(&[])),
    ];
    let none = "VERSION w[uid/value = 'none'] CONTAINS COMPOSITION d";
    for (version, want) in cases {
        for operand in [
            format!("VERSION v{version}"),
            format!("VERSIONED_OBJECT vo CONTAINS VERSION v{version}"),
        ] {
            let kept = ehrs(&svc, &format!("CONTAINS {operand}")).await;
            assert_eq!(kept, want, "CONTAINS {operand}");
            for either in [
                format!("(({operand}) OR {none})"),
                format!("({none} OR ({operand}))"),
                format!("((({operand}) AND EHR_STATUS t) OR {none})"),
            ] {
                let kept = ehrs(&svc, &format!("CONTAINS {either}")).await;
                assert_eq!(kept, want, "CONTAINS {either}");
                let left = ehrs(&svc, &format!("NOT CONTAINS {either}")).await;
                let rest: BTreeSet<String> = store.every().difference(&want).cloned().collect();
                assert_eq!(left, rest, "NOT CONTAINS {either}");
            }
            let left = ehrs(&svc, &format!("NOT CONTAINS {operand}")).await;
            let rest: BTreeSet<String> = store.every().difference(&want).cloned().collect();
            assert_eq!(left, rest, "NOT CONTAINS {operand}");
        }
    }
}

/// What one `VERSION` contains is content of one version: the names of two
/// versions of an object are not met by either.
#[tokio::test]
async fn a_version_holds_all_it_contains_in_one_version() {
    let (_db, svc) = crate::fixtures::service().await;
    let store = Store::new(&svc).await;
    let low = "ELEMENT a[value/magnitude < 3]";
    let high = "ELEMENT b[value/magnitude > 7]";
    let not = |within: &str| format!("NOT CONTAINS VERSION v[ALL_VERSIONS] CONTAINS ({within})");
    let both = ehrs(&svc, &not(&format!("{low} AND {high}"))).await;
    assert_eq!(both, store.every(), "no version holds both");
    let either = ehrs(&svc, &not(&format!("{low} OR {high}"))).await;
    let rest = set(&[&store.kept, &store.deleted, &store.empty]);
    assert_eq!(either, rest, "each of two versions holds one");
    let scoped = format!(
        "CONTAINS VERSION v[uid/value = '{}'] CONTAINS ({low} OR {high})",
        store.first
    );
    assert_eq!(ehrs(&svc, &scoped).await, set(&[&store.amended]));
}

/// The variables of an `OR` branch are read off the version it binds, and are
/// `null` in a row the branch did not match.
#[tokio::test]
async fn the_variables_of_a_version_branch_are_read() {
    let (_db, svc) = crate::fixtures::service().await;
    let store = Store::new(&svc).await;
    let paths = "e/ehr_id/value, v/uid/value, v/commit_audit/change_type/value, \
                 v/lifecycle_state/defining_code/terminology_id/value, \
                 c/uid/value, c/name/value, o/name/value, d/name/value";
    let from = "FROM EHR e CONTAINS ((VERSION v[ALL_VERSIONS] \
                CONTAINS COMPOSITION c[name/value = 'alpha'] CONTAINS OBSERVATION o) \
                OR COMPOSITION d[name/value = 'beta'])";
    let found = rows(&svc, &format!("SELECT {paths} {from}")).await;
    assert_eq!(found.len(), 3, "{found:?}");
    let of = |ehr: &String| {
        found
            .iter()
            .find(|row| row[0] == json!(ehr))
            .unwrap_or_else(|| panic!("a row of {ehr}: {found:?}"))
    };
    let amended = of(&store.amended);
    assert_eq!(amended[1], json!(store.first));
    assert_eq!(amended[2], "creation");
    assert_eq!(amended[3], "openehr");
    assert_eq!(amended[4], json!(store.first));
    assert_eq!(amended[5], "alpha");
    assert!(amended[6].is_string(), "{amended:?}");
    assert_eq!(amended[7], "beta");
    assert_eq!(of(&store.kept)[7], Value::Null, "no composition beta");

    // One branch holds, the other binds nothing and removes no row.
    let one = "FROM EHR e CONTAINS ((VERSION v[uid/value = 'none'] \
               CONTAINS COMPOSITION c CONTAINS OBSERVATION o) \
               OR COMPOSITION d[name/value = 'beta'])";
    let found = rows(&svc, &format!("SELECT {paths} {one}")).await;
    let null = Value::Null;
    assert_eq!(
        found,
        [json!([
            store.amended,
            null,
            null,
            null,
            null,
            null,
            null,
            "beta"
        ])]
    );

    // A VERSION with no class below it answers the deleting version.
    let bare = "FROM EHR e CONTAINS (VERSION v[commit_audit/change_type/value = 'deleted'] \
                OR COMPOSITION d[name/value = 'beta'])";
    for (condition, want) in [
        (
            "v/commit_audit/change_type/value = 'deleted'",
            &store.deleted,
        ),
        ("v/lifecycle_state/value = 'deleted'", &store.deleted),
        ("d/name/value = 'beta'", &store.amended),
    ] {
        let aql = format!("SELECT e/ehr_id/value {bare} WHERE {condition}");
        assert_eq!(answer(&svc, &aql).await, set(&[want]), "{aql}");
    }
}

/// A condition on a variable of an `OR` branch keeps the rows it keeps where the
/// class stands alone.
#[tokio::test]
async fn a_condition_on_a_branch_answers_as_on_the_class_alone() {
    let (_db, svc) = crate::fixtures::service().await;
    let store = Store::new(&svc).await;
    for (condition, want) in [
        ("el/value/magnitude > 7", set(&[&store.amended])),
        ("el/value/magnitude = 5", set(&[&store.kept])),
        (
            "el/value/magnitude >= 5",
            set(&[&store.amended, &store.kept]),
        ),
    ] {
        for from in [
            "ELEMENT el",
            "VERSION v CONTAINS ELEMENT el",
            "(ELEMENT el OR FOLDER f)",
            "((VERSION v CONTAINS ELEMENT el) OR FOLDER f)",
            "(FOLDER f OR VERSION v CONTAINS COMPOSITION c CONTAINS ELEMENT el)",
        ] {
            let kept = ehrs(&svc, &format!("CONTAINS {from} WHERE {condition}")).await;
            assert_eq!(kept, want, "CONTAINS {from} WHERE {condition}");
        }
    }
}

/// A `FOLDER` reaches the versions of the objects it refers to (RM common
/// master05), in the scope the `VERSION` states.
#[tokio::test]
async fn a_folder_reaches_the_versions_of_what_it_refers_to() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let filed = commit(&svc, ehr, "alpha", 1.0).await;
    let gone: ObjectVersionId = commit(&svc, ehr, "gone", 1.0)
        .await
        .parse()
        .expect("a version uid");
    let holding = |name: &str, uid: &str| {
        let mut folder = folder(name);
        folder["items"] = json!([{
            "_type": "OBJECT_REF",
            "namespace": "local",
            "type": "VERSIONED_COMPOSITION",
            "id": { "_type": "HIER_OBJECT_ID", "value": vo_of(uid) }
        }]);
        folder
    };
    let mut root = folder("root");
    root["folders"] = json!([
        holding("current", &filed),
        holding("past", &gone.to_string()),
        folder("bare")
    ]);
    Box::pin(svc.create_directory(ehr, uv(&root, "249", None)))
        .await
        .expect("the directory is created");
    Box::pin(svc.delete_composition(ehr, &gone, deleting(Some(gone.clone())), &Unscoped))
        .await
        .expect("the composition deletes");
    let every: BTreeSet<String> = ["root", "current", "past", "bare"]
        .map(str::to_owned)
        .into();
    for (version, want) in [
        ("VERSION v CONTAINS COMPOSITION c", vec!["root", "current"]),
        (
            "VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
            vec!["root", "current", "past"],
        ),
        (
            "VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c[name/value = 'gone']",
            vec!["root", "past"],
        ),
        ("VERSION v CONTAINS FOLDER g", vec!["root"]),
    ] {
        let want: BTreeSet<String> = want.into_iter().map(str::to_owned).collect();
        let of = |from: String| format!("SELECT f/name/value FROM EHR e CONTAINS FOLDER f {from}");
        let kept = answer(&svc, &of(format!("CONTAINS {version}"))).await;
        assert_eq!(kept, want, "CONTAINS {version}");
        let either = format!("CONTAINS (({version}) OR COMPOSITION d[name/value = 'none'])");
        assert_eq!(answer(&svc, &of(either)).await, want, "{version} OR");
        let left = answer(&svc, &of(format!("NOT CONTAINS {version}"))).await;
        let rest: BTreeSet<String> = every.difference(&want).cloned().collect();
        assert_eq!(left, rest, "NOT CONTAINS {version}");
    }
}

/// A restricted object is in no version form, and `NOT CONTAINS` answers for it
/// what it answers for an id no object has; an archived one likewise, until it
/// is restored.
#[tokio::test]
async fn an_object_out_of_reach_answers_as_one_that_is_not_there() {
    let (db, svc) = crate::fixtures::service().await;
    let (ehr, other) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let uid = commit(&svc, ehr, "alpha", 1.0).await;
    commit(&svc, other, "beta", 1.0).await;
    let (ehr_id, other) = (ehr.to_string(), other.to_string());
    let forms = [
        format!("VERSION v[uid/value = '{uid}']"),
        format!("VERSION v[uid/value = '{uid}'] CONTAINS COMPOSITION c"),
        "VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c[name/value = 'alpha']".to_owned(),
    ];
    let there = |shown: bool| {
        let (svc, forms, ehr_id, other) = (&svc, &forms, &ehr_id, &other);
        async move {
            for form in forms {
                let kept = ehrs(svc, &format!("CONTAINS (({form}) OR FOLDER f)")).await;
                let left = ehrs(svc, &format!("NOT CONTAINS {form}")).await;
                if shown {
                    assert_eq!((kept, left), (set(&[ehr_id]), set(&[other])), "{form}");
                } else {
                    assert_eq!((kept, left), (set(&[]), set(&[ehr_id, other])), "{form}");
                }
            }
        }
    };
    there(true).await;
    for (mark, shown) in [("now()", false), ("NULL", true)] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE vo_head SET restricted_at = {mark} WHERE vo_id = $1::uuid"
        )))
        .bind(vo_of(&uid))
        .execute(&db.pool())
        .await
        .expect("mark the object");
        there(shown).await;
    }
    svc.archive_ehrs(&[ehr]).await.expect("archive");
    there(false).await;
    svc.restore_archived_ehrs(&[ehr]).await.expect("restore");
    there(true).await;
}

/// What the RM gives no containment is refused by name, and a variable under
/// `NOT CONTAINS` binds no version to read.
#[tokio::test]
async fn a_version_no_object_holds_is_refused() {
    let (_db, svc) = crate::fixtures::service().await;
    let e = "SELECT e/ehr_id/value FROM EHR e";
    for (aql, named) in [
        (
            format!("{e} CONTAINS COMPOSITION c NOT CONTAINS VERSION v"),
            "COMPOSITION CONTAINS VERSION",
        ),
        (
            format!(
                "{e} CONTAINS COMPOSITION c CONTAINS (OBSERVATION o OR \
                 VERSION v[ALL_VERSIONS] CONTAINS OBSERVATION p)"
            ),
            "COMPOSITION CONTAINS VERSION",
        ),
        (
            format!("{e} CONTAINS FOLDER f NOT CONTAINS VERSION v"),
            "FOLDER CONTAINS VERSION",
        ),
        (
            format!("{e} CONTAINS FOLDER f NOT CONTAINS VERSION v CONTAINS OBSERVATION o"),
            "FOLDER CONTAINS VERSION CONTAINS OBSERVATION",
        ),
        (
            format!("{e} NOT CONTAINS VERSION v CONTAINS (COMPOSITION c AND VERSION w)"),
            "VERSION CONTAINS VERSION",
        ),
        (
            format!("{e} NOT CONTAINS VERSION v[uid/value = 'x'] CONTAINS VERSION w[ALL_VERSIONS]"),
            "VERSION CONTAINS VERSION",
        ),
        (
            "SELECT v/uid/value FROM EHR e NOT CONTAINS VERSION v".to_owned(),
            "v",
        ),
    ] {
        let refused = svc
            .execute_aql(&aql, None, &AqlQueryRequest::default())
            .await
            .expect_err(&aql);
        assert!(
            matches!(refused, ferroehr::error::ServiceError::BadRequest(_)),
            "{aql}: {refused:?}"
        );
        let text = refused.to_string();
        assert!(text.contains(named), "{aql}: {text}");
    }
}
