// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What every response keeps: no token, `no-store`, `no-referrer`, the CSP with this
//! request's nonce, and history encryption on every page.

use std::io::Write;
use std::sync::{Arc, Mutex};

use laravel::testing::MakesHttpRequests as _;

use crate::support::{ACCESS, REFRESH, SESSION_COOKIE, Viewer, carried};

#[tokio::test]
async fn no_answer_of_the_sign_in_or_a_page_carries_a_token() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, mut answers) = viewer.sign_in().await.expect("the user signs in");
    answers.push(viewer.app.get("/sign-in").await);
    answers.push(
        viewer
            .app
            .get("/session")
            .cookie(SESSION_COOKIE, &session)
            .await,
    );
    for answer in &answers {
        let carried = carried(answer);
        for token in [ACCESS, REFRESH] {
            assert!(
                !carried.contains(token),
                "a token reached the browser: {carried}"
            );
        }
    }
    assert!(
        !session.contains(ACCESS) && !session.contains(REFRESH),
        "the session cookie carries an opaque id"
    );
}

#[tokio::test]
async fn every_answer_is_no_store() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, mut answers) = viewer.sign_in().await.expect("the user signs in");
    answers.push(viewer.app.get("/sign-in").await);
    answers.push(viewer.app.get("/").await);
    answers.push(viewer.app.get("/no-such-page").await);
    answers.push(viewer.app.get("/build/assets/app-AAAAAAAA.js").await);
    answers.push(
        viewer
            .app
            .get("/session")
            .cookie(SESSION_COOKIE, &session)
            .await,
    );
    for answer in &answers {
        answer.assert_header("cache-control", "no-store");
    }
}

#[tokio::test]
async fn every_answer_sends_no_referrer_and_refuses_framing_and_sniffing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, mut answers) = viewer.sign_in().await.expect("the user signs in");
    answers.push(viewer.app.get("/sign-in").await);
    answers.push(viewer.app.get("/no-such-page").await);
    answers.push(
        viewer
            .app
            .get("/session")
            .cookie(SESSION_COOKIE, &session)
            .await,
    );
    for answer in &answers {
        answer.assert_header("referrer-policy", "no-referrer");
        answer.assert_header("cross-origin-opener-policy", "same-origin");
        answer.assert_header("x-content-type-options", "nosniff");
        answer.assert_header("x-frame-options", "SAMEORIGIN");
    }
}

#[tokio::test]
async fn a_document_carries_its_nonce_in_the_policy_and_on_its_scripts() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    page.assert_ok();
    let policy = page
        .header("content-security-policy")
        .expect("a policy")
        .to_owned();
    let nonce = policy
        .split("'nonce-")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .expect("a nonce");
    assert!(policy.contains("object-src 'none'"), "{policy}");
    assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
    page.assert_see(&format!("nonce=\"{nonce}\""));
}

#[tokio::test]
async fn every_page_encrypts_its_history() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    assert!(
        page.assert_inertia().page().encrypt_history,
        "the page encrypts its history"
    );
}

#[tokio::test]
async fn the_policy_lets_the_sign_out_form_reach_the_providers_end_session_endpoint() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let page = viewer.app.get("/sign-in").await;
    let policy = page
        .header("content-security-policy")
        .expect("a policy")
        .to_owned();
    let end_session = url::Url::parse(&viewer.provider.uri()).expect("an endpoint");
    let origin = end_session.origin().ascii_serialization();
    assert!(
        policy.contains(&format!("form-action 'self' {origin};")),
        "{policy}"
    );
}

#[tokio::test]
async fn a_form_another_site_posts_without_the_token_changes_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let forged = viewer
        .app
        .put("/language")
        .header("sec-fetch-site", "cross-site")
        .form(std::collections::BTreeMap::from([("locale", "nl")]))
        .await;
    assert!(
        forged.cookie("ferroehr_viewer_preferences").is_none(),
        "a cross-site form without the CSRF token kept a preference: {}",
        carried(&forged)
    );
}

/// What a request writes to the log, spans and their fields included.
#[derive(Clone, Default)]
struct Written(Arc<Mutex<Vec<u8>>>);

impl Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_refused_form_goes_back_to_the_page_it_names_and_logs_no_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let written = Written::default();
    let log = written.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
        .with_writer(move || log.clone())
        .finish();
    let held = tracing::subscriber::set_default(subscriber);
    let record = "/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/care";
    for (page, back) in [
        (record, record),
        ("https://elsewhere.example.org/patients", "/"),
        ("//elsewhere.example.org/patients", "/"),
    ] {
        let refused = viewer
            .app
            .put("/language")
            .header("console-page", page)
            .form(std::collections::BTreeMap::from([("locale", "xx")]))
            .await;
        refused.assert_redirect_to(back);
    }
    drop(held);
    let log = String::from_utf8(written.0.lock().expect("the log").clone()).expect("a text log");
    assert!(log.contains("/language"), "the log is read: {log}");
    for page in ["7d2f9a1c", "elsewhere.example.org"] {
        assert!(!log.contains(page), "the page reached the log: {log}");
    }
}

/// Where a refused form lands: sent from `peer` over plain `http` with the
/// headers of a proxy that ends TLS, to a viewer that trusts `10.0.0.0/8`.
async fn refused_form_from(peer: [u8; 4]) -> String {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let refused = viewer
        .app
        .put("http://viewer.example.org/language")
        .with_ip(peer)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "203.0.113.7")
        .header("referer", "https://viewer.example.org/patients")
        .form(std::collections::BTreeMap::from([("locale", "xx")]))
        .await;
    refused.header("location").expect("a location").to_owned()
}

#[tokio::test]
async fn a_refused_form_behind_a_trusted_proxy_goes_back_to_its_page_over_https() {
    assert_eq!(
        refused_form_from([10, 0, 0, 5]).await,
        "https://viewer.example.org/patients"
    );
}

// NOTE: RFC 7239 §8.1: a forwarded header anybody can send says nothing about the browser.
#[tokio::test]
async fn the_forwarded_headers_of_any_other_sender_are_ignored() {
    assert_eq!(
        refused_form_from([192, 0, 2, 9]).await,
        "http://viewer.example.org/",
        "the viewer takes the request as it came, over http"
    );
}

// NOTE: RFC 7239 §8.1: a proxy that sets the other two may pass a client's X-Forwarded-Host on.
#[tokio::test]
async fn a_forwarded_host_reaches_no_redirect_and_no_address() {
    const FORGED: &str = "evil.example.org";
    let viewer = Viewer::start().await.expect("the viewer starts");
    let behind_proxy = |request: laravel::testing::TestRequest| {
        request
            .with_ip([10, 0, 0, 5])
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", "203.0.113.7")
            .header("x-forwarded-host", FORGED)
    };
    let form = std::collections::BTreeMap::from([("locale", "xx")]);
    let refused = viewer.app.put("http://viewer.example.org/language");
    let refused = behind_proxy(refused).form(form.clone()).await;
    assert_eq!(
        refused.header("location"),
        Some("https://viewer.example.org/")
    );
    let refused = viewer.app.put("http://viewer.example.org/language");
    let refused = behind_proxy(refused)
        .header("referer", format!("https://{FORGED}/patients"))
        .form(form)
        .await;
    assert_eq!(
        refused.header("location"),
        Some("https://viewer.example.org/")
    );
    for page in ["/", "/sign-in", "/no-such-page"] {
        let answer = viewer.app.get(format!("http://viewer.example.org{page}"));
        let answer = carried(&behind_proxy(answer).await);
        assert!(!answer.contains(FORGED), "{page} names the host: {answer}");
    }
}
