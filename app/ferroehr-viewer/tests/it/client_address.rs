// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The address of the person each call to the CDR is made for.
//!
//! The CDR's audit record names it (RFC 3881 §5.3.2).

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer};

/// The proxy in front of the viewer, which `[server] trusted_proxies` names.
const PROXY: [u8; 4] = [10, 0, 0, 5];

/// Every `X-Forwarded-For` of the calls the CDR received after the first
/// `earlier`: of those with a credential, and of those without one.
async fn forwarded(viewer: &Viewer, earlier: usize) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
    let named = |request: &wiremock::Request| -> Vec<String> {
        request
            .headers
            .get_all("x-forwarded-for")
            .iter()
            .map(|value| value.to_str().expect("a text header").to_owned())
            .collect()
    };
    let requests = viewer.cdr.received_requests().await.expect("the requests");
    let (signed, unsigned): (Vec<_>, Vec<_>) = requests
        .iter()
        .skip(earlier)
        .partition(|request| request.headers.contains_key("authorization"));
    (
        signed.into_iter().map(named).collect(),
        unsigned.into_iter().map(named).collect(),
    )
}

/// The addresses the calls of one page name, which `peer` asks for with the
/// `sent` header; every call names one.
async fn addresses(peer: [u8; 4], sent: &str) -> Vec<String> {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.serve_record().await.expect("the record's reads");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let earlier = viewer.cdr.received_requests().await;
    let earlier = earlier.expect("the requests").len();
    viewer
        .app
        .get("/patients")
        .with_ip(peer)
        .header("x-forwarded-for", sent)
        .cookie(SESSION_COOKIE, &session)
        .await;
    let (signed, unsigned) = forwarded(&viewer, earlier).await;
    assert!(!signed.is_empty(), "the page reads the CDR");
    assert!(
        unsigned.iter().all(Vec::is_empty),
        "a call for nobody names no address: {unsigned:?}"
    );
    let mut named: Vec<String> = signed.into_iter().map(|call| call.join("|")).collect();
    named.sort();
    named.dedup();
    named
}

#[tokio::test]
async fn a_call_names_the_person_a_trusted_proxy_reports() {
    assert_eq!(addresses(PROXY, "203.0.113.7").await, ["203.0.113.7"]);
}

#[tokio::test]
async fn a_call_names_one_address_whatever_the_visitor_sent() {
    assert_eq!(
        addresses(PROXY, "198.51.100.1, 203.0.113.7").await,
        ["203.0.113.7"],
        "the hop the proxy saw, and never the visitor's own word"
    );
}

// NOTE: RFC 7239 §8.1: a forwarded header is believed from a trusted proxy alone.
#[tokio::test]
async fn a_visitor_with_no_trusted_proxy_is_named_by_the_connection() {
    assert_eq!(
        addresses([192, 0, 2, 9], "203.0.113.7").await,
        ["192.0.2.9"]
    );
}

#[tokio::test]
async fn the_check_of_an_account_names_the_person_who_signs_in() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("[]", "application/json"))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/sign-in")
        .with_ip(PROXY)
        .header("x-forwarded-for", "203.0.113.7")
        .form(BTreeMap::from([
            ("username", "synthetic-user"),
            ("password", "synthetic-password"),
        ]))
        .await;
    let (signed, _) = forwarded(&viewer, 0).await;
    assert_eq!(signed, [["203.0.113.7"]]);
}
