// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an answer says while a merge of its patient waits for an administrator (#8877): the
//! day it began to wait, and nothing of the other patient. PMIR 1.6.0 §2:3.93.4.1.3 leaves
//! the Consumer's handling to its capabilities: our own design.

use http::StatusCode;

use crate::access_log_reads_http::token_with_role;
use crate::common::{self, BASE};
use crate::pmir_approved_http::approved;
use crate::pmir_signed_in_http::{CLINICAL, Reader, Somebody, World};

/// Holds that each answer that opens the record of `one` to whoever signs in for them, and a
/// query that names it, says `expected` of it, and nothing of `other`.
async fn assert_told(w: &World, one: &Somebody, other: &Somebody, expected: Option<&str>) {
    let credential = token_with_role(Some(one.user), &one.ehr);
    for uri in [
        format!("{BASE}/ehr/{}", one.ehr),
        format!("{BASE}/ehr/{}/ehr_status", one.ehr),
        format!(
            "{BASE}/query/aql?ehr_id={}\
             &q=SELECT%20c/uid/value%20FROM%20EHR%20e%20CONTAINS%20COMPOSITION%20c",
            one.ehr
        ),
    ] {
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

/// A patient whose record is gone is told of the merge in the `404`, since documents of theirs
/// can stand under the other number.
#[tokio::test]
async fn a_patient_without_a_record_is_told_of_the_merge_that_waits() {
    let w = World::known(Reader::Nobody, Reader::Themself).await;
    let ehr = w.ben.ehr.parse().expect("the EHR's id");
    w.svc.admin_ehr_delete(ehr).await.expect("erased");
    let credential = common::basic_credential(w.ben.user);
    let uri = format!(
        "{BASE}/ehr?subject_id={}&subject_namespace={CLINICAL}",
        w.ben.pseudonym
    );
    let asked = async || {
        let request = common::req("GET", &uri)
            .auth(&credential)
            .accept("application/json")
            .build();
        let (status, headers, body) = common::send(&w.app, request).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        let notices = headers.get("ferroehr-notices");
        notices.map(|value| value.to_str().expect("text").to_owned())
    };
    assert_eq!(asked().await, None, "before");

    w.merges().await;

    assert_eq!(asked().await, Some(notice(&w).await));
}
