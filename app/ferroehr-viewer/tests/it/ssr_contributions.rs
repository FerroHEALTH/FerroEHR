// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Contributions tab's per-day chart reads the CDR's contribution
//! listing, an extension route; the openEHR route of the same path takes
//! only POST and answers 405 (#7345).

#![expect(
    clippy::disallowed_types,
    reason = "the stubbed exchanges are raw JSON by the testing rule (.claude/rules/testing.md \
              §Test-fixture construction)"
)]

use crate::ssr_app::{Viewer, id};

/// The listing the chart reads: two contributions committed now, inside the
/// chart's window.
fn activity(ehr: &str) -> serde_json::Value {
    let committed = jiff::Timestamp::now().to_string();
    let row = |uid: &str| {
        serde_json::json!({
            "uid": uid,
            "time_committed": committed,
            "committer": null,
            "inserted_by_person": false,
            "change_type_rubric": "creation",
            "change_type": "249",
        })
    };
    serde_json::json!({
        "method": "GET",
        "path": format!("/ferroehr/rest/extensions/v1/ehr/{ehr}/contribution?offset=0&fetch=200"),
        "body": "",
        "status": 200,
        "headers": {"content-type": "application/json"},
        "response": serde_json::json!({
            "rows": [row("00000000-0000-7000-8000-0000000000f1"), row("00000000-0000-7000-8000-0000000000f2")],
            "total": 2,
        })
        .to_string(),
    })
}

/// The chart counts the listing's contributions instead of reporting the
/// openEHR route's 405.
#[tokio::test]
async fn the_per_day_chart_reads_the_contribution_listing() {
    let ehr = id("ehr");
    let viewer = Viewer::start_with(vec![activity(&ehr)]).await;
    let cookie = viewer.sign_in().await;
    let page = viewer
        .page(&cookie, &format!("/ehrs/{ehr}/contributions"))
        .await;
    assert_eq!(page.status, http::StatusCode::OK, "{}", page.body);
    let main = page.main();
    assert!(
        !main.contains("The contributions per day could not be read."),
        "{main}"
    );
    assert!(
        main.contains(": 2 contributions, at most 2 on one day."),
        "{main}"
    );
}
