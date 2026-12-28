// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The addresses the CDR serves, which every call of the viewer is held to.
//!
//! They are the operations of the CDR's own OpenAPI document, which its suite
//! holds against what it serves, and the routes `tests/served/beside.txt`
//! names beside it. [`guard`] stands before every other answer of a test CDR
//! and fails the case that asked for anything else, so no stub can hide a page
//! that never works. `tests/served/served.ts` holds the stub of the browser
//! suite to the same two files. No specification governs this: our own test
//! design.
//!
//! To use it in another console, change [`document`] and write its own
//! `beside.txt`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::IgnoredAny;
use stub_server::MockServer;
use wiremock::{Mock, Request, ResponseTemplate};

/// The CDR's OpenAPI document.
fn document() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .with_file_name("ferroehr-rest")
        .join("tests/it/snapshots/served-openapi.json")
}

/// The part of an OpenAPI document that names its operations.
#[expect(
    clippy::zero_sized_map_values,
    reason = "serde reads a JSON object as a map, never as a set"
)]
#[derive(serde::Deserialize)]
struct Document {
    paths: BTreeMap<String, BTreeMap<String, IgnoredAny>>,
}

/// One route: its method and the segments of its path.
struct Route {
    method: String,
    segments: Vec<String>,
}

impl Route {
    /// The route of `method` on `path`.
    fn new(method: &str, path: &str) -> Self {
        Self {
            method: method.to_ascii_uppercase(),
            segments: path.split('/').map(str::to_owned).collect(),
        }
    }

    /// Whether the route takes `method` on `path`; an identifier takes any
    /// one segment that is not empty.
    fn takes(&self, method: &str, path: &str) -> bool {
        self.method == method
            && self.segments.len() == path.split('/').count()
            && self
                .segments
                .iter()
                .zip(path.split('/'))
                .all(|(own, asked)| {
                    if own.starts_with('{') {
                        !asked.is_empty()
                    } else {
                        own == asked
                    }
                })
    }
}

/// The routes the CDR serves.
pub(crate) struct Served(Vec<Route>);

impl Served {
    /// Reads the document and the list beside it.
    pub(crate) fn read() -> std::io::Result<Self> {
        let document: Document = serde_json::from_slice(&std::fs::read(document())?)?;
        let beside = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/served/beside.txt"),
        )?;
        let mut routes: Vec<Route> = document
            .paths
            .iter()
            .flat_map(|(path, item)| item.keys().map(|method| Route::new(method, path)))
            .collect();
        routes.extend(
            beside
                .lines()
                .filter(|line| !line.starts_with('#'))
                .filter_map(|line| {
                    let mut words = line.split(' ');
                    Some(Route::new(words.next()?, words.next()?))
                }),
        );
        Ok(Self(routes))
    }

    /// Whether the CDR serves `method` on `path`.
    pub(crate) fn serves(&self, method: &str, path: &str) -> bool {
        self.0.iter().any(|route| route.takes(method, path))
    }
}

/// Fails the case whose viewer asks `cdr` for an address the CDR does not
/// serve. Mounted before every other answer, at the first priority.
pub(crate) async fn guard(cdr: &MockServer) -> std::io::Result<()> {
    let routes = Arc::new(Served::read()?);
    Mock::given(move |request: &Request| {
        !routes.serves(request.method.as_str(), request.url.path())
    })
    .respond_with(ResponseTemplate::new(404))
    .with_priority(1)
    .expect(0)
    .named("a call to an address the CDR does not serve")
    .mount(cdr)
    .await;
    Ok(())
}

#[test]
fn an_address_below_the_wrong_base_is_not_served() {
    let served = Served::read().expect("the served routes read");
    for (method, path) in [
        ("GET", "admin/restriction"),
        ("GET", "ehr/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/ehr_access"),
        (
            "DELETE",
            "demographic/party_relationship/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821",
        ),
        ("POST", "definition/archetype/adl1.4"),
    ] {
        let at = |base: &str| format!("/ferroehr/rest/{base}/{path}");
        assert!(served.serves(method, &at("extensions/v1")), "{path}");
        assert!(!served.serves(method, &at("openehr/v1")), "{path}");
    }
}

#[test]
fn an_address_is_served_for_its_own_methods_alone() {
    let served = Served::read().expect("the served routes read");
    let aql = "/ferroehr/rest/openehr/v1/query/aql";
    assert!(served.serves("POST", aql));
    assert!(!served.serves("DELETE", aql));
}

#[test]
fn an_identifier_takes_one_segment_and_never_none() {
    let served = Served::read().expect("the served routes read");
    let template = "/ferroehr/rest/openehr/v1/definition/template/adl1.4";
    assert!(served.serves("GET", &format!("{template}/Vital%20signs")));
    assert!(!served.serves("GET", &format!("{template}/")));
    assert!(!served.serves("GET", &format!("{template}/a/b/c")));
}

#[test]
fn a_route_outside_the_document_is_served_when_the_list_names_it() {
    let served = Served::read().expect("the served routes read");
    assert!(served.serves("GET", "/ferroehr/rest/.well-known/smart-configuration"));
    assert!(served.serves("GET", "/management/health"));
    assert!(!served.serves("GET", "/management/nothing"));
}

#[tokio::test]
async fn a_call_to_a_wrong_address_fails_its_case_whatever_a_stub_answers() {
    for (path, fails) in [
        ("/ferroehr/rest/extensions/v1/admin/restriction", false),
        ("/ferroehr/rest/openehr/v1/admin/restriction", true),
    ] {
        let cdr = MockServer::start().await;
        guard(&cdr).await.expect("the served routes read");
        Mock::given(wiremock::matchers::path(path))
            .respond_with(ResponseTemplate::new(200))
            .mount(&cdr)
            .await;
        reqwest::get(format!("{}{path}", cdr.uri()))
            .await
            .expect("the test CDR answers");
        let verified = tokio::spawn(async move { cdr.verify().await }).await;
        assert_eq!(verified.is_err(), fails, "{path}");
    }
}
