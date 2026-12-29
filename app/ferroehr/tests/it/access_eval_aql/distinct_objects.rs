// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `DISTINCT` of whole objects folds the rows the caller may read, and no other: an
//! object that is refused is not shown, not counted and not in the access record,
//! whether it equals one that is read or not (#8637).

use super::*;
use crate::fixtures::observation_composition;

/// Commits the reading `magnitude` to EHR `index` and answers its object id.
async fn reading(world: &World, index: usize, magnitude: f64) -> String {
    let body = observation_composition("reading", magnitude);
    world
        .svc
        .create_composition(world.ehrs[index].0, uv(&body, "249", None))
        .await
        .expect("the reading commits")
        .vo_id
        .0
        .to_string()
}

#[tokio::test]
async fn a_refused_object_is_in_no_folded_row() {
    let from = "FROM EHR e CONTAINS COMPOSITION c \
                CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.minimal.v1]";
    let world = Box::pin(World::new()).await;
    reading(&world, 0, 120.0).await;
    let equal = reading(&world, 1, 120.0).await;
    let other = reading(&world, 1, 140.0).await;
    reading(&world, 2, 120.0).await;
    reading(&world, 2, 160.0).await;
    let ask = Ask::of(&world, CallerKind::AccessService);
    let select = format!("SELECT DISTINCT o {from}");
    let count = format!("SELECT COUNT(DISTINCT o), COUNT(DISTINCT o/data/events) {from}");
    assert_eq!(rows(&world, &ask, &select, None).await.len(), 3);
    assert_eq!(rows(&world, &ask, &count, None).await, [json!([3, 3])]);

    // Two objects of the second record are restricted, and the third is opted out.
    let restriction = directive(
        "restriction",
        "deny",
        &json!({ "data": [{ "objects": [object_ref(&equal), object_ref(&other)] }] }),
    );
    world
        .settings(1, &settings("open", &[restriction], &[]))
        .await;
    world
        .settings(
            2,
            &settings("open", &[directive("opt_out", "deny", &json!({}))], &[]),
        )
        .await;
    assert_eq!(rows(&world, &ask, &select, None).await.len(), 1);
    assert_eq!(rows(&world, &ask, &count, None).await, [json!([1, 1])]);
    let outcome = run_query(&world, &ask, &request_of(&ask), &select, None).await;
    assert_eq!(
        outcome.served_ehr_content.keys().collect::<Vec<_>>(),
        [&world.ehrs[0].0.to_string()]
    );
}
