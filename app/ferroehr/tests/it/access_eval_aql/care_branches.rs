// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A branch of an `OR` and a `NOT CONTAINS` answer for the EHRs in the caller's care
//! alone, with an `EHR` source and without one (#8767). The policy is openEHR access
//! control's (draft, Decision Procedure, step 7); how a branch is read is our own design.

use std::collections::BTreeSet;

use super::*;

/// The first cell of every row `aql` answers a professional whose policy requires a
/// care relationship, their care read from the projection.
async fn in_care(world: &World, aql: &str) -> BTreeSet<String> {
    let mut ask = Ask::professional(world);
    ask.policy = Some(policy(&json!({ "care_relationship_required": true })));
    let access = request_of(&ask);
    let today = access.today().expect("the day in UTC");
    let run = async {
        let classes = world
            .svc
            .ehr_access_classes()
            .await
            .expect("the classes read");
        let request =
            AqlQueryRequest {
                ehr_access: ferroehr::service::query::request::QueryAccess::Given(
                    access.condition(&classes, projected(today, "P14D"), OptOuts::Lifted),
                ),
                ..AqlQueryRequest::default()
            };
        Box::pin(world.svc.execute_aql(aql, None, &request))
            .await
            .expect("the query runs")
    };
    let outcome = Box::pin(with_request_access(Arc::clone(&access), run)).await;
    outcome.result_set.to_value().expect("the rows render")["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row[0].as_str())
        .map(|id| id.split("::").next().unwrap_or_default().to_owned())
        .collect()
}

/// What a query answers for the EHR of this index alone.
type Answer<'a> = &'a dyn Fn(usize) -> BTreeSet<String>;

/// Two EHRs, each with a directory that refers to its first composition: with both in
/// care each query answers for both, and with one in care for that one alone.
#[tokio::test]
async fn a_branch_answers_for_the_ehrs_in_care_alone() {
    let world = Box::pin(World::new()).await;
    for (ehr, _, compositions) in &world.ehrs[..2] {
        let mut tree = crate::fixtures::folder("record");
        tree["items"] = json!([object_ref(&compositions[0])]);
        world
            .svc
            .create_directory(*ehr, uv(&tree, "249", None))
            .await
            .expect("the directory");
    }
    let referred = |index: usize| BTreeSet::from([world.ehrs[index].2[0].clone()]);
    let every = |index: usize| world.ehrs[index].2.iter().cloned().collect();
    let itself = |index: usize| BTreeSet::from([world.ehrs[index].0.0.to_string()]);
    let cases: [(&str, Answer<'_>); 5] = [
        (
            "SELECT c/uid/value FROM FOLDER f CONTAINS (COMPOSITION c OR FOLDER g)",
            &referred,
        ),
        (
            "SELECT c/uid/value FROM FOLDER f CONTAINS \
             ((VERSION v[all_versions] CONTAINS COMPOSITION c) OR FOLDER g)",
            &referred,
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS (COMPOSITION c OR FOLDER f)",
            &every,
        ),
        (
            "SELECT c/uid/value FROM EHR e CONTAINS \
             ((VERSION v[all_versions] CONTAINS COMPOSITION c) OR FOLDER f)",
            &every,
        ),
        (
            "SELECT e/ehr_id/value FROM EHR e NOT CONTAINS COMPOSITION c[name/value = 'none']",
            &itself,
        ),
    ];
    project(
        &world,
        &[0, 1].map(|index| (world.subject(index), None, None)),
    )
    .await;
    for (aql, of) in &cases {
        let both: BTreeSet<String> = of(0).union(&of(1)).cloned().collect();
        assert_eq!(in_care(&world, aql).await, both, "both in care: {aql}");
    }
    project(&world, &[(world.subject(0), None, None)]).await;
    for (aql, of) in &cases {
        assert_eq!(in_care(&world, aql).await, of(0), "one in care: {aql}");
    }
}
