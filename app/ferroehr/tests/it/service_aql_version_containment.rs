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
    ckm_example, commit_audit, create_ehr, deleting, folder, lifecycle, object,
    observation_composition, set_not_queryable, uv, vo_of,
};

/// The rows `aql` answers over the population.
pub(crate) async fn rows(svc: &FerroEhrService, aql: &str) -> Vec<Value> {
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
pub(crate) async fn answer(svc: &FerroEhrService, aql: &str) -> BTreeSet<String> {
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

pub(crate) async fn commit(
    svc: &FerroEhrService,
    ehr: EhrId,
    name: &str,
    magnitude: f64,
) -> String {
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
    // `AqlParser.g4`, `containsExpr`: the operand after CONTAINS takes an OR beside it, so
    // a branch that contains something and stands first is in brackets.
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
                format!("(({none}) OR ({operand}))"),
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
    let past = commit(&svc, ehr, "gone", 1.0).await;
    let gone: ObjectVersionId = past.parse().expect("a version uid");
    let mut root = folder("root");
    root["folders"] = json!([
        referring("current", &filed, "local"),
        referring("past", &past, "local"),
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
            format!(
                "{e} NOT CONTAINS VERSION v[ALL_VERSIONS] CONTAINS VERSION w CONTAINS COMPOSITION c"
            ),
            "VERSION CONTAINS VERSION",
        ),
        (
            format!(
                "{e} CONTAINS VERSION v CONTAINS VERSION w[ALL_VERSIONS] CONTAINS COMPOSITION c"
            ),
            "VERSION CONTAINS VERSION",
        ),
        (
            format!("{e} CONTAINS VERSION v CONTAINS VERSIONED_OBJECT vo CONTAINS COMPOSITION c"),
            "VERSION CONTAINS VERSIONED_OBJECT",
        ),
        (
            format!(
                "{e} CONTAINS COMPOSITION c CONTAINS VERSION v[ALL_VERSIONS] CONTAINS OBSERVATION o"
            ),
            "COMPOSITION CONTAINS VERSION",
        ),
        (
            format!("{e} CONTAINS FOLDER f CONTAINS VERSION v CONTAINS OBSERVATION o"),
            "FOLDER CONTAINS VERSION CONTAINS OBSERVATION",
        ),
        (
            format!(
                "{e} CONTAINS VERSIONED_OBJECT vo NOT CONTAINS VERSION v CONTAINS COMPOSITION c"
            ),
            "a VERSIONED_OBJECT over a VERSION under NOT CONTAINS",
        ),
        (
            format!("{e} CONTAINS VERSIONED_OBJECT vo CONTAINS (VERSION v AND VERSION w)"),
            "a VERSIONED_OBJECT over a VERSION under NOT CONTAINS, AND or OR",
        ),
        (
            format!("{e} NOT CONTAINS FOLDER f[uid/value = 'x']"),
            "a uid predicate on a FOLDER",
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

/// What a version row holds of its composition, the template and the uid, is
/// read under `OR` and `NOT CONTAINS` as under `CONTAINS` and in `WHERE`.
#[tokio::test]
async fn a_predicate_on_the_template_answers_in_every_form() {
    let (_db, svc) = crate::fixtures::service().await;
    let (templated, plain) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let empty = create_ehr(&svc).await.to_string();
    let body = ckm_example(&svc, "vital-signs").await;
    let template = body["archetype_details"]["template_id"]["value"]
        .as_str()
        .expect("the template id")
        .to_owned();
    let uid = svc
        .create_composition(templated, uv(&body, "249", None))
        .await
        .expect("the composition commits")
        .version_uid();
    commit(&svc, plain, "alpha", 1.0).await;
    let (templated, plain) = (templated.to_string(), plain.to_string());
    let every = set(&[&templated, &plain, &empty]);
    let id = "archetype_details/template_id/value";
    for (predicate, condition) in [
        (
            format!("{id} = '{template}'"),
            format!("c/{id} = '{template}'"),
        ),
        // A composition without a template is unknown to the comparison.
        (format!("{id} != 'other'"), format!("c/{id} != 'other'")),
        (format!("{id} = {id}"), format!("c/{id} = c/{id}")),
        (
            format!("uid/value = '{uid}'"),
            format!("c/uid/value = '{uid}'"),
        ),
    ] {
        let beside = format!("CONTAINS COMPOSITION c WHERE {condition}");
        let want = set(&[&templated]);
        assert_eq!(ehrs(&svc, &beside).await, want, "{beside}");
        for version in [
            "",
            "VERSION v CONTAINS ",
            "VERSION v[ALL_VERSIONS] CONTAINS ",
        ] {
            let operand = format!("{version}COMPOSITION c[{predicate}]");
            for kept in [
                format!("CONTAINS {operand}"),
                format!("CONTAINS (({operand}) OR FOLDER f)"),
            ] {
                assert_eq!(ehrs(&svc, &kept).await, want, "{kept}");
            }
            let read = format!("SELECT c/uid/value FROM EHR e CONTAINS (({operand}) OR FOLDER f)");
            assert_eq!(answer(&svc, &read).await, set(&[&uid]), "{read}");
            let left = ehrs(&svc, &format!("NOT CONTAINS {operand}")).await;
            let rest: BTreeSet<String> = every.difference(&want).cloned().collect();
            assert_eq!(left, rest, "NOT CONTAINS {operand}");
        }
    }
}

/// The predicate of a `VERSION` selects versions of the `FOLDER` below it; what
/// that refers to is another object, read at its latest version (QUERY master03
/// §Version predicate).
#[tokio::test]
async fn the_predicate_of_a_version_stops_at_a_reference() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let first = commit(&svc, ehr, "alpha", 1.0).await;
    let next = observation_composition("beta", 9.0);
    svc.update_composition(ehr, object(vo_of(&first)), uv(&next, "251", Some(&first)))
        .await
        .expect("the composition is amended");
    let mut root = folder("root");
    root["folders"] = json!([referring("current", &first, "local"), folder("bare")]);
    Box::pin(svc.create_directory(ehr, uv(&root, "249", None)))
        .await
        .expect("the directory is created");
    let holding = "SELECT v/uid/value FROM EHR e CONTAINS VERSION v CONTAINS FOLDER f";
    let directory = answer(&svc, holding).await;
    let directory = directory.first().expect("the version of the directory");
    let id = ehr.to_string();
    for scope in [
        String::new(),
        format!("[uid/value = '{directory}']"),
        "[commit_audit/change_type/value = 'creation']".to_owned(),
        "[ALL_VERSIONS]".to_owned(),
    ] {
        let folders = format!("VERSION v{scope} CONTAINS FOLDER f");
        let names = |path: &str, link: &str| {
            format!("SELECT {path}/name/value FROM EHR e CONTAINS {folders} {link} COMPOSITION c")
        };
        let own = |names: &[&str]| -> BTreeSet<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let kept = answer(&svc, &names("f", "CONTAINS")).await;
        assert_eq!(kept, own(&["root", "current"]), "{folders}");
        let read = answer(&svc, &names("c", "CONTAINS")).await;
        assert_eq!(read, own(&["beta"]), "{folders}");
        let left = answer(&svc, &names("f", "NOT CONTAINS")).await;
        assert_eq!(left, own(&["bare"]), "{folders}");
        let operand = format!("{folders} CONTAINS COMPOSITION c");
        let either = format!("CONTAINS (({operand}) OR COMPOSITION d[name/value = 'none'])");
        assert_eq!(ehrs(&svc, &either).await, set(&[&id]), "{either}");
        let without = format!("NOT CONTAINS {operand}");
        assert_eq!(ehrs(&svc, &without).await, set(&[]), "{without}");
    }
}

/// An EHR with two folder objects of two versions each: its directory, "old" and
/// then "new", and a second one, "root 1" and then "root 2", that refers to the
/// directory and nests "inner 1" and then "inner 2". Returns the EHR, the first
/// version of the directory and both versions of the second one.
pub(crate) async fn two_folder_objects(svc: &FerroEhrService) -> (EhrId, String, Vec<String>) {
    let ehr = create_ehr(svc).await;
    let old = Box::pin(svc.create_directory(ehr, uv(&folder("old"), "249", None)))
        .await
        .expect("the directory is created")
        .uid;
    Box::pin(svc.update_directory(ehr, uv(&folder("new"), "251", Some(&old))))
        .await
        .expect("the directory is renamed");
    let mut versions: Vec<String> = Vec::new();
    for (name, nested, change) in [
        ("root 1", "inner 1", ("249", "creation")),
        ("root 2", "inner 2", ("251", "modification")),
    ] {
        let mut body = referring(name, &old, "local");
        body["items"][0]["type"] = json!("VERSIONED_FOLDER");
        body["folders"] = json!([folder(nested)]);
        let audit = commit_audit(change.0, change.1, "conformance tester");
        let mut version = json!({
            "lifecycle_state": lifecycle("532"), "data": body, "commit_audit": audit
        });
        if let Some(preceding) = versions.last() {
            version["preceding_version_uid"] =
                json!({ "_type": "OBJECT_VERSION_ID", "value": preceding });
        }
        let audit = commit_audit("251", "modification", "conformance tester");
        let committed = svc
            .create_ehr_contribution(ehr, json!({ "audit": audit, "versions": [version] }))
            .await
            .expect("the second hierarchy is committed");
        let uid = committed.body["versions"][0]["id"]["value"].as_str();
        versions.push(uid.expect("a version uid").to_owned());
    }
    (ehr, old, versions)
}

/// A folder nested in the folder of a `VERSION` is content of that version, and
/// one it refers to is another object, read at its latest version (QUERY master03
/// §Version predicate, RM common master05).
#[tokio::test]
async fn a_folder_referred_to_is_read_at_its_latest_version() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _, versions) = two_folder_objects(&svc).await;
    let first = format!("VERSION v[uid/value = '{}']", versions[0]);
    let all = "VERSION v[ALL_VERSIONS]".to_owned();
    let names = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    };
    for (version, held) in [
        (&first, vec!["inner 1", "new"]),
        (&"VERSION v".to_owned(), vec!["inner 2", "new"]),
        (&all, vec!["inner 1", "inner 2", "new", "new"]),
    ] {
        for below in [
            "FOLDER g",
            "(FOLDER g OR COMPOSITION d[name/value = 'none'])",
        ] {
            let aql = format!(
                "SELECT g/name/value FROM EHR e CONTAINS {version} \
                 CONTAINS FOLDER f CONTAINS {below}"
            );
            let mut read: Vec<String> = rows(&svc, &aql)
                .await
                .iter()
                .filter_map(|row| row[0].as_str().map(str::to_owned))
                .collect();
            read.sort();
            assert_eq!(read, held, "{aql}");
        }
    }
    let id = ehr.to_string();
    for (version, folders) in [
        (&first, names(&["root 1", "inner 1"])),
        (
            &all,
            names(&["old", "new", "root 1", "inner 1", "root 2", "inner 2"]),
        ),
    ] {
        let without = |name: &str| {
            format!(
                "SELECT f/name/value FROM EHR e CONTAINS {version} \
                 CONTAINS FOLDER f NOT CONTAINS FOLDER g[name/value = '{name}']"
            )
        };
        assert_eq!(answer(&svc, &without("old")).await, folders, "{version}");
        let left: BTreeSet<String> = folders
            .iter()
            .filter(|name| !name.starts_with("root"))
            .cloned()
            .collect();
        assert_eq!(answer(&svc, &without("new")).await, left, "{version}");
        let of = |name: &str| {
            format!(
                "NOT CONTAINS {version} CONTAINS FOLDER f CONTAINS FOLDER g[name/value = '{name}']"
            )
        };
        assert_eq!(ehrs(&svc, &of("old")).await, set(&[&id]), "{version}");
        assert_eq!(ehrs(&svc, &of("new")).await, set(&[]), "{version}");
    }
}

/// A `VERSION` that stands on the folder another one refers to or nests selects
/// the versions of that folder, in every form of the containment (QUERY master03
/// §Version predicate).
#[tokio::test]
async fn a_version_on_the_inner_folder_selects_its_versions() {
    let (_db, svc) = crate::fixtures::service().await;
    let (_, old, versions) = two_folder_objects(&svc).await;
    let names = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    };
    let first = format!("VERSION v[uid/value = '{old}']");
    let nesting = format!("VERSION v[uid/value = '{}']", versions[1]);
    for (version, held) in [
        ("VERSION v", names(&["inner 2", "new"])),
        ("VERSION v[ALL_VERSIONS]", names(&["inner 2", "new", "old"])),
        (first.as_str(), names(&["old"])),
        (nesting.as_str(), names(&["inner 2"])),
    ] {
        for below in [
            "FOLDER g",
            "(FOLDER g AND FOLDER h)",
            "(FOLDER g OR COMPOSITION d[name/value = 'none'])",
        ] {
            let aql = format!(
                "SELECT g/name/value FROM EHR e CONTAINS FOLDER f CONTAINS {version} \
                 CONTAINS {below}"
            );
            assert_eq!(answer(&svc, &aql).await, held, "{aql}");
        }
        for name in ["old", "new", "inner 2"] {
            let folder = format!("FOLDER g[name/value = '{name}']");
            let (kept, left) = if held.contains(name) {
                (names(&["root 2"]), names(&["new", "inner 2"]))
            } else {
                (names(&[]), names(&["new", "root 2", "inner 2"]))
            };
            let none = "COMPOSITION d[name/value = 'none']";
            for (form, want) in [
                (format!("CONTAINS {version} CONTAINS {folder}"), &kept),
                (
                    format!("CONTAINS VERSIONED_OBJECT o CONTAINS {version} CONTAINS {folder}"),
                    &kept,
                ),
                (
                    format!("CONTAINS {version} CONTAINS ({folder} OR {none})"),
                    &kept,
                ),
                (
                    format!("CONTAINS (({version} CONTAINS {folder}) OR {none})"),
                    &kept,
                ),
                (format!("NOT CONTAINS {version} CONTAINS {folder}"), &left),
            ] {
                let aql = format!("SELECT f/name/value FROM EHR e CONTAINS FOLDER f {form}");
                assert_eq!(answer(&svc, &aql).await, *want, "{aql}");
            }
        }
    }
    // The same version, asked for with no folder above it.
    let alone = format!("SELECT g/name/value FROM EHR e CONTAINS {first} CONTAINS FOLDER g");
    assert_eq!(answer(&svc, &alone).await, names(&["old"]), "{alone}");
    let below_another = format!(
        "SELECT f/name/value FROM EHR e CONTAINS VERSION w[ALL_VERSIONS] CONTAINS FOLDER f \
         CONTAINS {first} CONTAINS FOLDER g"
    );
    let both = names(&["root 1", "root 2"]);
    assert_eq!(answer(&svc, &below_another).await, both, "{below_another}");
}

/// A `FOLDER` reaches no object of another EHR, whatever its reference names.
#[tokio::test]
async fn a_folder_reaches_no_version_of_another_ehr() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, other) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let foreign = commit(&svc, other, "alpha", 1.0).await;
    Box::pin(svc.create_directory(
        ehr,
        uv(&referring("root", &foreign, "elsewhere"), "249", None),
    ))
    .await
    .expect("the directory is created");
    let version = "VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c";
    let both = "VERSION v[ALL_VERSIONS] CONTAINS (COMPOSITION c AND COMPOSITION d)";
    let kept = set(&[&"root".to_owned()]);
    for from in ["EHR e CONTAINS FOLDER f", "FOLDER f"] {
        let of = |form: String| format!("SELECT f/name/value FROM {from} {form}");
        for operand in [version, both] {
            let without = answer(&svc, &of(format!("NOT CONTAINS {operand}"))).await;
            assert_eq!(without, kept, "{from} NOT CONTAINS {operand}");
            let either = of(format!("CONTAINS (({operand}) OR ELEMENT el)"));
            assert_eq!(answer(&svc, &either).await, set(&[]), "{either}");
        }
        let joined = of(format!("CONTAINS {both}"));
        assert_eq!(answer(&svc, &joined).await, set(&[]), "{joined}");
    }
}

/// A folder `name` that refers to the composition of the version `uid`.
pub(crate) fn referring(name: &str, uid: &str, namespace: &str) -> Value {
    let mut folder = folder(name);
    folder["items"] = json!([{
        "_type": "OBJECT_REF",
        "namespace": namespace,
        "type": "VERSIONED_COMPOSITION",
        "id": { "_type": "HIER_OBJECT_ID", "value": vo_of(uid) }
    }]);
    folder
}

/// The classes `AND` joins below one `VERSION` are read from one version of one
/// object, as below the class that holds them (#8540).
#[tokio::test]
async fn an_and_below_a_version_binds_one_version() {
    let (_db, svc) = crate::fixtures::service().await;
    let store = Store::new(&svc).await;
    let (two, one) = (create_ehr(&svc).await, create_ehr(&svc).await);
    commit(&svc, two, "low", 1.0).await;
    commit(&svc, two, "high", 9.0).await;
    let mut c = observation_composition("both", 1.0);
    let items = &mut c["content"][0]["data"]["events"][0]["data"]["items"];
    let mut high = items[0].clone();
    high["value"]["magnitude"] = json!(9.0);
    items.as_array_mut().expect("the items").push(high);
    let uid = svc
        .create_composition(one, uv(&c, "249", None))
        .await
        .expect("the composition commits")
        .version_uid();
    let (two, one) = (two.to_string(), one.to_string());
    let mut every = store.every();
    every.extend([two, one.clone()]);

    let both = "(ELEMENT a[value/magnitude < 3] AND ELEMENT b[value/magnitude > 7])";
    for scope in [
        "",
        "[ALL_VERSIONS]",
        "[commit_audit/change_type/value != 'deleted']",
        "[commit_audit/change_type/value = 'creation']",
    ] {
        for operand in [
            format!("VERSION v{scope} CONTAINS {both}"),
            format!("VERSION v{scope} CONTAINS COMPOSITION c CONTAINS {both}"),
            format!("VERSION v{scope} CONTAINS ({both} OR EVALUATION x)"),
            format!("VERSIONED_OBJECT vo CONTAINS VERSION v{scope} CONTAINS {both}"),
        ] {
            let kept = ehrs(&svc, &format!("CONTAINS {operand}")).await;
            assert_eq!(kept, set(&[&one]), "CONTAINS {operand}");
            let left = ehrs(&svc, &format!("NOT CONTAINS {operand}")).await;
            let rest: BTreeSet<String> = every.difference(&kept).cloned().collect();
            assert_eq!(left, rest, "NOT CONTAINS {operand}");
            let read = format!(
                "SELECT v/uid/value, a/value/magnitude, b/value/magnitude \
                 FROM EHR e CONTAINS {operand}"
            );
            let found = rows(&svc, &read).await;
            assert_eq!(found.len(), 1, "{read}: {found:?}");
            assert_eq!(found[0][0], json!(uid), "{read}");
            assert_eq!(found[0][1].as_f64(), Some(1.0), "{read}");
            assert_eq!(found[0][2].as_f64(), Some(9.0), "{read}");
        }
    }

    // Each row pairs a composition with the version that holds it.
    let pairs = "SELECT v/uid/value, c/uid/value, vo/uid/value FROM EHR e CONTAINS \
                 VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] \
                 CONTAINS (COMPOSITION c AND OBSERVATION o)";
    let found = rows(&svc, pairs).await;
    assert_eq!(found.len(), 7, "one row for each version: {found:?}");
    for row in &found {
        assert_eq!(row[0], row[1], "{row:?}");
        let version = row[0].as_str().expect("a version uid");
        assert_eq!(row[2], json!(vo_of(version)), "{row:?}");
    }
}

/// The attributes of a `VERSION` and of the `VERSIONED_OBJECT` above it are read
/// over an `OR` as over the class that holds the `OR`.
#[tokio::test]
async fn a_version_over_an_or_is_read() {
    let (_db, svc) = crate::fixtures::service().await;
    let store = Store::new(&svc).await;
    let either = "(ELEMENT a[value/magnitude < 3] OR ELEMENT b[value/magnitude > 7])";
    for scope in ["", "[ALL_VERSIONS]"] {
        let from = format!("FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v{scope}");
        for path in ["v/uid/value", "vo/uid/value"] {
            let over = format!("SELECT {path} {from} CONTAINS {either}");
            let held = format!("SELECT {path} {from} CONTAINS COMPOSITION c CONTAINS {either}");
            let found = answer(&svc, &over).await;
            assert_eq!(found, answer(&svc, &held).await, "{over}");
            assert!(!found.is_empty(), "{over}");
        }
    }
    let all =
        format!("SELECT v/uid/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS {either}");
    let found = answer(&svc, &all).await;
    assert_eq!(found.len(), 2, "both versions of one object: {found:?}");
    assert!(found.contains(&store.first), "{found:?}");
}

/// A `uid` below an `OR` names one version, also where a later version has the
/// same content, and so shares its stored nodes. Below a `FOLDER` the composition
/// needs a `VERSION` of its own for that.
#[tokio::test]
async fn a_uid_below_an_or_reads_the_version_it_names() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let body = observation_composition("same", 1.0);
    let first = commit(&svc, ehr, "same", 1.0).await;
    let mut root = folder("root");
    root["folders"] = json!([referring("current", &first, "local")]);
    Box::pin(svc.create_directory(ehr, uv(&root, "249", None)))
        .await
        .expect("the directory is created");
    let second = svc
        .update_composition(ehr, object(vo_of(&first)), uv(&body, "251", Some(&first)))
        .await
        .expect("the composition is updated with the same content")
        .version_uid();
    let shared: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT content_key) FROM clinical.version_hot WHERE vo_id = $1::uuid",
    )
    .bind(vo_of(&first))
    .fetch_one(&db.pool())
    .await
    .expect("read the versions");
    assert_eq!(shared, 1, "both versions share the content");

    for uid in [&first, &second] {
        let named = format!("COMPOSITION c[uid/value = '{uid}']");
        for scope in [
            "[ALL_VERSIONS]",
            "[commit_audit/change_type/value != 'deleted']",
        ] {
            for form in [
                format!("VERSION v{scope} CONTAINS {named}"),
                format!("VERSION v{scope} CONTAINS ({named} OR EVALUATION x)"),
                format!("((VERSION v{scope} CONTAINS {named}) OR EVALUATION x)"),
            ] {
                for path in ["c/uid/value", "v/uid/value"] {
                    let aql = format!("SELECT {path} FROM EHR e CONTAINS {form}");
                    let found = rows(&svc, &aql).await;
                    assert_eq!(found, [json!([uid])], "{aql}");
                }
            }
        }
        // NOTE: QUERY master03 §Version predicate, without a VERSION on it the composition a
        // FOLDER refers to is read at its latest version only.
        let folder = "SELECT DISTINCT c/uid/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
                      CONTAINS FOLDER f[name/value = 'current']";
        let below = format!("{folder} CONTAINS ({named} OR ELEMENT el)");
        let latest: Vec<Value> = (uid == &second).then(|| json!([uid])).into_iter().collect();
        assert_eq!(rows(&svc, &below).await, latest, "{below}");
        let own =
            format!("{folder} CONTAINS ((VERSION w[ALL_VERSIONS] CONTAINS {named}) OR ELEMENT el)");
        assert_eq!(rows(&svc, &own).await, [json!([uid])], "{own}");
    }
}

/// A path of the `VERSION` in the `SELECT` changes no row the query keeps: the
/// classes of an `OR` below it are read from one version with it and without.
#[tokio::test]
async fn reading_a_version_over_an_or_keeps_the_same_ehrs() {
    let (_db, svc) = crate::fixtures::service().await;
    let two = create_ehr(&svc).await;
    commit(&svc, two, "low", 1.0).await;
    commit(&svc, two, "high", 9.0).await;
    let one = create_ehr(&svc).await;
    let mut c = observation_composition("both", 1.0);
    let items = &mut c["content"][0]["data"]["events"][0]["data"]["items"];
    let mut high = items[0].clone();
    high["value"]["magnitude"] = json!(9.0);
    items.as_array_mut().expect("the items").push(high);
    svc.create_composition(one, uv(&c, "249", None))
        .await
        .expect("the composition commits");
    let (one, two) = (one.to_string(), two.to_string());
    let low = "a/value/magnitude < 3";
    let high = "b/value/magnitude > 7";
    for (condition, want) in [
        (format!("{low} AND {high}"), set(&[&one])),
        (format!("{low} OR {high}"), set(&[&one, &two])),
    ] {
        for scope in ["", "[ALL_VERSIONS]"] {
            for read in ["", ", v/uid/value", ", a/value/magnitude"] {
                let aql = format!(
                    "SELECT e/ehr_id/value{read} FROM EHR e CONTAINS VERSION v{scope} \
                     CONTAINS (ELEMENT a OR ELEMENT b) WHERE {condition}"
                );
                assert_eq!(answer(&svc, &aql).await, want, "{aql}");
            }
        }
    }
}
