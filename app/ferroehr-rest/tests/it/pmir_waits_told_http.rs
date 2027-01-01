// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an answer says while a merge of its patient waits for an administrator (#8877): the
//! day it began to wait, and nothing of the other patient. PMIR 1.6.0 §2:3.93.4.1.3 leaves
//! the Consumer's handling to its capabilities: our own design.

use http::StatusCode;

use crate::access_log_reads_http::token_with_role;
use crate::common::{self, BASE};
use crate::pmir_approved_http::approved;
use crate::pmir_signed_in_http::{Reader, Somebody, World};

/// Holds that each answer that opens the record of `one` to whoever signs in for them says
/// `expected` of it, and nothing of `other`.
async fn assert_told(w: &World, one: &Somebody, other: &Somebody, expected: Option<&str>) {
    let credential = token_with_role(Some(one.user), &one.ehr);
    for path in ["", "/ehr_status"] {
        let uri = format!("{BASE}/ehr/{}{path}", one.ehr);
        let request = common::req("GET", &uri)
            .auth(&credential)
            .accept("application/json")
            .build();
        let (status, headers, body) = common::send(&w.app, request).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let notices = headers
            .get("ferroehr-notices")
            .map(|value| value.to_str().expect("text"));
        assert_eq!(notices, expected, "{uri}");
        let answer = format!("{headers:?} {body}");
        for hidden in [
            other.ehr.as_str(),
            &other.pseudonym,
            &other.pix,
            other.number,
            &other.person.to_string(),
        ] {
            assert!(!answer.contains(hidden), "{hidden} is named: {answer}");
        }
    }
}

/// The notice of the one merge that waits.
async fn notice(w: &World) -> String {
    let since: jiff_sqlx::Timestamp = sqlx::query_scalar("SELECT since FROM party.pmir_waiting")
        .fetch_one(&w.pool())
        .await
        .expect("one merge waits");
    since
        .to_jiff()
        .strftime("record-in-doubt=%Y-%m-%d")
        .to_string()
}

#[tokio::test]
async fn a_patient_and_a_representative_are_told_the_day_and_nothing_of_the_other() {
    let w = World::known(Reader::Themself, Reader::Representative).await;
    assert_told(&w, &w.eva, &w.ben, None).await;
    assert_told(&w, &w.ben, &w.eva, None).await;

    w.merges().await;

    let told = notice(&w).await;
    assert_told(&w, &w.eva, &w.ben, Some(&told)).await;
    assert_told(&w, &w.ben, &w.eva, Some(&told)).await;

    w.states_apart("undone").await;
    assert_told(&w, &w.eva, &w.ben, None).await;
    assert_told(&w, &w.ben, &w.eva, None).await;
}

#[tokio::test]
async fn an_approved_merge_leaves_no_notice_in_the_survivors_record() {
    let w = World::known(Reader::Themself, Reader::Nobody).await;
    w.merges().await;
    let told = notice(&w).await;
    assert_told(&w, &w.eva, &w.ben, Some(&told)).await;

    approved(&w).await;

    assert_told(&w, &w.eva, &w.ben, None).await;
}
