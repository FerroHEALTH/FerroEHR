// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A page of the newest compositions leaves out an EHR whose settings refuse the
//! caller, is full all the same, and is recorded by the rows it shows (#8471). No
//! openEHR spec governs access paths: our own design.

use super::*;
use crate::storage_plans::dated_composition;

/// The newest compositions of EHR 0 are refused to an access service by an opt-out.
/// Its page holds the next ones, and the outcome the access record is written from
/// names their EHRs, each with its rows; a professional reads the refused ones.
#[tokio::test]
async fn a_newest_page_passes_a_refusing_ehr_and_records_its_rows() {
    let world = Box::pin(World::new()).await;
    for (index, day) in [(1, 1), (2, 2), (1, 3), (0, 4), (0, 5)] {
        let start = format!("2026-03-{day:02}T10:00:00Z");
        world
            .svc
            .create_composition(
                world.ehrs[index].0,
                uv(&dated_composition("dated", &start), "249", None),
            )
            .await
            .expect("the composition commits");
    }
    let opt_out = directive("opt_out", "deny", &json!({}));
    world.settings(0, &settings("open", &[opt_out], &[])).await;
    // Those with no start time come last.
    let newest = "SELECT e/ehr_id/value, c/context/start_time/value \
                  FROM EHR e CONTAINS COMPOSITION c ORDER BY c/context/start_time/value ASC";
    for (ask, expected) in [
        (Ask::of(&world, CallerKind::AccessService), vec![1, 2, 1]),
        (Ask::professional(&world), vec![1, 2, 1, 0]),
    ] {
        let page = Some((0, i64::try_from(expected.len()).expect("a page")));
        let outcome = run_query(&world, &ask, &request_of(&ask), newest, page).await;
        let read: Vec<String> = outcome.result_set.to_value().expect("a result set")["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row[0].as_str().expect("an EHR id").to_owned())
            .collect();
        let of = |index: &usize| world.ehrs[*index].0.to_string();
        assert_eq!(read, expected.iter().map(of).collect::<Vec<_>>());
        let mut recorded = std::collections::BTreeMap::<String, u64>::new();
        for ehr in &read {
            *recorded.entry(ehr.clone()).or_default() += 1;
        }
        let served: std::collections::BTreeMap<_, _> = outcome.served_ehrs.into_iter().collect();
        assert_eq!(served, recorded, "the record names the rows of the page");
    }
}
