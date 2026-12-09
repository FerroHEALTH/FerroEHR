// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dashboard's namespace tile over the recorded demo dataset, whose
//! `patient_record` stored query takes `$ehr_id` (#7346).

use crate::ssr_app::Viewer;

/// The tile keeps its total, leaves the parameterised query out and says so,
/// where it used to run the query bare, take the CDR's 400 and show no total.
#[tokio::test]
async fn a_parameterised_stored_query_is_left_out_of_its_namespace_total() {
    let viewer = Viewer::start().await;
    let cookie = viewer.sign_in().await;
    let page = viewer.page(&cookie, "/").await;
    assert_eq!(page.status, http::StatusCode::OK, "{}", page.body);
    let main = page.main();
    assert!(main.contains("eu.ferroehr.sandbox"), "{main}");
    assert!(
        main.contains("1 not counted: it takes parameters"),
        "{main}"
    );
    assert!(!main.contains("No total"), "{main}");
}
