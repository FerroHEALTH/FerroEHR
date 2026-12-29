// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a page of an access log costs a representative, for whom the page is cut
//! after the entries were judged (#8555): the same statements and rows however
//! long the log is, and few statements more where many entries are left out. No
//! openEHR spec governs the statements of a request: our own design.

use http::StatusCode;
use serde_json::Value;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

use super::care_query::Sent;
use crate::access_log_reads_http::{BASIC_PARENT, entries, get, log_of, root};
use crate::basic_person_records_http::{Kept, kept, object};
use crate::common::{self, BASE};

/// The entries of the page asked for.
const PAGE: usize = 2;

/// The entries the log grows by between two measurements, more than one window
/// reads.
const GROWTH: usize = 150;

/// The rows counted for the first window of so small a page: 100 records, each
/// counted as returned and as affected, as `sqlx` reports the rows of a `SELECT`.
const WINDOW: u64 = 2 * 100;

/// The rows the other statements of the request may return: the caller, what they
/// may read, and the objects the entries name.
const BESIDE: u64 = 40;

/// The statements a window costs: the log's own, and one for each kind of thing the
/// entries name.
const OF_A_WINDOW: u64 = 6;

/// The administrator reads the composition `uid` [`GROWTH`] times.
async fn grow(kept: &Kept, uid: &str) {
    let uri = format!("{BASE}/ehr/{}/composition/{}", kept.fx.ehr, object(uid));
    for _ in 0..GROWTH {
        let (status, body) = get(&kept.fx.app, &uri, &root()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    super::drained(&kept.fx.pool).await;
}

/// The statements and the rows of the parent's request for the newest [`PAGE`]
/// entries that are not their own, after one sent outside the count, and the page.
async fn measured(kept: &Kept, sent: &Sent) -> (u64, u64, Value) {
    let others = "NOT l/accessor/kind/value = 'representative'";
    let uri = format!("{}&fetch={PAGE}", log_of(&kept.fx.ehr, Some(others)));
    let parent = common::basic_credential(BASIC_PARENT);
    get(&kept.fx.app, &uri, &parent).await;
    super::drained(&kept.fx.pool).await;
    let before = sent.now();
    let (status, page) = get(&kept.fx.app, &uri, &parent)
        .instrument(tracing::info_span!(super::REQUEST_SPAN))
        .await;
    let counted = sent.now().since(&before);
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(entries(&page).len(), PAGE, "the page is full: {page}");
    super::drained(&kept.fx.pool).await;
    (counted.total(), counted.rows, page)
}

/// A page costs what it shows and not the length of the log, and one behind many
/// entries that are left out one window more.
#[tokio::test]
async fn a_page_of_a_representatives_log_costs_no_reading_of_the_whole_log() {
    let sent = Sent::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(sent.clone()));
    let kept = Box::pin(kept()).await;
    grow(&kept, &kept.open).await;
    let (calls, rows, _) = measured(&kept, &sent).await;
    grow(&kept, &kept.open).await;
    let (longer_calls, longer_rows, _) = measured(&kept, &sent).await;
    assert!(rows >= WINDOW, "the rows of the log are counted: {rows}");
    assert!(rows <= WINDOW + BESIDE, "a page read {rows} rows");
    assert_eq!(longer_calls, calls, "the statements grew with the log");
    assert_eq!(longer_rows, rows, "the rows read grew with the log");

    grow(&kept, &kept.own).await;
    let (behind, _, page) = measured(&kept, &sent).await;
    assert!(
        behind <= calls + OF_A_WINDOW,
        "a page behind {GROWTH} entries left out sent {behind} statements, {calls} without them"
    );
    let page = page.to_string();
    assert!(page.contains(object(&kept.open)), "{page}");
    assert!(!page.contains(object(&kept.own)), "{page}");
}
