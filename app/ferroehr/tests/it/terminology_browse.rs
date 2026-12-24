// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Browsing a terminology server through `FhirTerminologyProvider`, over a
//! `wiremock` server: the concept search, one concept with its parents and
//! children, and the value sets with their counts, each one FHIR call
//! (FHIR R4B `ValueSet/$expand`, `CodeSystem/$lookup` and the `ValueSet`
//! search). No network.

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Missing;
use ferroehr::service::terminology::browse::{
    Concept, ConceptPage, Designation, FoundConcept, ListedValueSet, Neighbour,
};
use serde_json::{Value, json};
use stub_server::MockServer;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

use crate::fixtures::provider;
use crate::terminology_wire::{operation, parameter};

/// The code system the cases search, an invented one.
const SYSTEM: &str = "http://example.org/fhir/CodeSystem/findings";

/// A value set of the server, an invented one.
const VALUE_SET: &str = "http://example.org/fhir/ValueSet/severity";

/// `ValueSet.expansion.timestamp` is 1..1 in FHIR R4B.
const TIMESTAMP: &str = "2026-12-01T00:00:00Z";

/// The inputs of the one request `server` received, by name.
async fn inputs(server: &MockServer) -> Vec<(String, Value)> {
    let requests = server.received_requests().await.expect("requests are kept");
    let [request] = requests.as_slice() else {
        panic!("one call, not {}", requests.len());
    };
    let body: Value = serde_json::from_slice(&request.body).expect("a JSON body");
    body["parameter"]
        .as_array()
        .expect("the inputs")
        .iter()
        .map(|input| {
            let input = input.as_object().expect("an input");
            let name = input["name"].as_str().expect("a name").to_owned();
            let value = input
                .iter()
                .find(|(key, _)| *key != "name")
                .map(|(_, value)| value.clone())
                .expect("a value");
            (name, value)
        })
        .collect()
}

/// An `$expand` answer of `expansion`.
fn expanded(expansion: Value) -> ResponseTemplate {
    let mut expansion = expansion;
    expansion["timestamp"] = json!(TIMESTAMP);
    ResponseTemplate::new(200).set_body_json(json!({
        "resourceType": "ValueSet",
        "status": "active",
        "expansion": expansion,
    }))
}

fn is_unknown(error: &ServiceError) -> bool {
    matches!(error, ServiceError::NotFound(refusal) if refusal.kind == Missing::VersionedObject)
}

#[tokio::test]
async fn a_search_expands_the_whole_code_system_with_a_filter_and_a_page() {
    let server = MockServer::start().await;
    operation("/ValueSet/$expand")
        .respond_with(expanded(json!({
            "total": 24,
            "offset": 25,
            "contains": [
                {"system": SYSTEM, "code": "a", "display": "Pneumonia"},
                {"system": SYSTEM, "code": "b", "display": "Lobar pneumonia", "inactive": true},
                {"system": SYSTEM, "abstract": true, "display": "A group", "contains": [
                    {"system": SYSTEM, "code": "c"}
                ]}
            ]
        })))
        .mount(&server)
        .await;
    let found = provider(&server.uri())
        .search_concepts(SYSTEM, "pneu", 25, 10)
        .await
        .expect("the search answers");
    let concept = |code: &str, text: Option<&str>, inactive| FoundConcept {
        code: code.to_owned(),
        text: text.map(str::to_owned),
        inactive,
    };
    assert_eq!(
        found,
        ConceptPage {
            terminology_id: SYSTEM.to_owned(),
            total: Some(24),
            offset: 25,
            concepts: vec![
                concept("a", Some("Pneumonia"), None),
                concept("b", Some("Lobar pneumonia"), Some(true)),
                concept("c", None, None),
            ],
        }
    );
    let sent = inputs(&server).await;
    let input = |name: &str| {
        sent.iter()
            .find(|(sent, _)| sent == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(input("filter"), Some(json!("pneu")));
    assert_eq!(input("offset"), Some(json!(25)));
    assert_eq!(input("count"), Some(json!(10)));
    assert_eq!(
        input("valueSet").expect("the value set is sent")["compose"]["include"],
        json!([{ "system": SYSTEM }])
    );
    assert_eq!(input("url"), None);
}

#[tokio::test]
async fn a_search_of_an_unknown_code_system_is_not_found() {
    let server = MockServer::start().await;
    operation("/ValueSet/$expand")
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let error = provider(&server.uri())
        .search_concepts(SYSTEM, "pneu", 0, 10)
        .await
        .expect_err("the system is unknown");
    assert!(is_unknown(&error), "{error:?}");
}

#[tokio::test]
async fn an_offset_fhir_cannot_carry_is_refused_before_the_server_is_asked() {
    let server = MockServer::start().await;
    let error = provider(&server.uri())
        .search_concepts(SYSTEM, "pneu", u64::from(u32::MAX), 10)
        .await
        .expect_err("the offset is too large");
    assert!(matches!(error, ServiceError::BadRequest(_)), "{error:?}");
    let asked = server.received_requests().await.expect("requests are kept");
    assert_eq!(asked.len(), 0);
}

#[tokio::test]
async fn a_concept_names_its_designations_its_parents_and_its_children() {
    let server = MockServer::start().await;
    operation("/CodeSystem/$lookup")
        .and(parameter("system", SYSTEM))
        .and(parameter("code", "a"))
        .and(parameter("property", "parent"))
        .and(parameter("property", "child"))
        .and(parameter("property", "designation"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "name", "valueString": "Findings"},
                {"name": "display", "valueString": "Pneumonia"},
                {"name": "designation", "part": [
                    {"name": "language", "valueCode": "nl"},
                    {"name": "value", "valueString": "pneumonie"}
                ]},
                {"name": "designation", "part": [
                    {"name": "use", "valueCoding": {"code": "fsn", "display": "Fully specified name"}},
                    {"name": "value", "valueString": "Pneumonia (disorder)"}
                ]},
                {"name": "property", "part": [
                    {"name": "code", "valueCode": "parent"},
                    {"name": "value", "valueCode": "p"},
                    {"name": "description", "valueString": "Pneumonitis"}
                ]},
                {"name": "property", "part": [
                    {"name": "code", "valueCode": "child"},
                    {"name": "value", "valueCode": "c1"}
                ]},
                {"name": "property", "part": [
                    {"name": "code", "valueCode": "child"},
                    {"name": "value", "valueCode": "c2"}
                ]}
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let concept = provider(&server.uri())
        .concept(SYSTEM, "a")
        .await
        .expect("the concept is known");
    let neighbour = |code: &str, text: Option<&str>| Neighbour {
        code: code.to_owned(),
        text: text.map(str::to_owned),
    };
    assert_eq!(
        concept,
        Concept {
            terminology_id: SYSTEM.to_owned(),
            code: "a".to_owned(),
            text: Some("Pneumonia".to_owned()),
            designations: vec![
                Designation {
                    language: Some("nl".to_owned()),
                    usage: None,
                    text: "pneumonie".to_owned(),
                },
                Designation {
                    language: None,
                    usage: Some("Fully specified name".to_owned()),
                    text: "Pneumonia (disorder)".to_owned(),
                },
            ],
            parents: vec![neighbour("p", Some("Pneumonitis"))],
            children: vec![neighbour("c1", None), neighbour("c2", None)],
        }
    );
}

#[tokio::test]
async fn an_unknown_concept_is_not_found_and_a_failing_server_is_a_fault() {
    for (status, unknown) in [(404, true), (500, false), (403, false)] {
        let server = MockServer::start().await;
        operation("/CodeSystem/$lookup")
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let error = provider(&server.uri())
            .concept(SYSTEM, "a")
            .await
            .expect_err("the server refuses");
        assert_eq!(is_unknown(&error), unknown, "{status}: {error:?}");
        assert_eq!(
            matches!(error, ServiceError::Fault(_)),
            !unknown,
            "{status}: {error:?}"
        );
    }
}

/// A `searchset` of one value set, with `next` as its link to a next page.
fn searchset(url: Option<&str>, next: Option<String>) -> ResponseTemplate {
    let mut resource = json!({
        "resourceType": "ValueSet",
        "title": "Severity",
        "version": "2026-06",
        "status": "active",
    });
    if let Some(url) = url {
        resource["url"] = json!(url);
    }
    let link = next.map_or_else(
        || json!([]),
        |next| json!([{ "relation": "next", "url": next }]),
    );
    let mut bundle = json!({
        "resourceType": "Bundle",
        "type": "searchset",
        "total": 41,
        "entry": [{ "resource": resource, "search": { "mode": "match" } }],
    });
    if link != json!([]) {
        bundle["link"] = link;
    }
    ResponseTemplate::new(200).set_body_json(bundle)
}

#[tokio::test]
async fn the_value_sets_are_searched_by_title_and_paged_by_the_servers_own_link() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/ValueSet"))
        .and(query_param("title", "sev"))
        .and(query_param("_count", "10"))
        .and(query_param_is_missing("page"))
        .respond_with(searchset(
            Some(VALUE_SET),
            Some(format!("{}/ValueSet?title=sev&page=2", server.uri())),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/ValueSet"))
        .and(query_param("page", "2"))
        .respond_with(searchset(Some(VALUE_SET), None))
        .expect(1)
        .mount(&server)
        .await;
    let provider = provider(&server.uri());
    let first = provider
        .value_sets(Some("sev"), 10, None)
        .await
        .expect("the first page");
    assert_eq!(first.total, Some(41));
    assert_eq!(
        first.value_sets,
        [ListedValueSet {
            value_set_id: VALUE_SET.to_owned(),
            title: Some("Severity".to_owned()),
            version: Some("2026-06".to_owned()),
            status: Some("active".to_owned()),
        }]
    );
    let cursor = first.cursor.expect("a next page");
    assert!(
        !cursor.contains(&server.address().port().to_string()),
        "the cursor names no server: {cursor}"
    );
    let second = provider
        .value_sets(None, 10, Some(&cursor))
        .await
        .expect("the second page");
    assert_eq!(second.cursor, None);
}

#[tokio::test]
async fn a_value_set_without_a_url_is_not_listed() {
    let server = MockServer::start().await;
    Mock::given(path("/ValueSet"))
        .respond_with(searchset(None, None))
        .mount(&server)
        .await;
    let page = provider(&server.uri())
        .value_sets(None, 10, None)
        .await
        .expect("the page");
    assert_eq!(page.value_sets.len(), 0);
}

#[tokio::test]
async fn a_cursor_no_page_gave_is_refused_before_the_server_is_asked() {
    let server = MockServer::start().await;
    let provider = provider(&server.uri());
    // `not base64`, then `Patient?name=a` and `ValueSet` without a query.
    for cursor in ["%%", "UGF0aWVudD9uYW1lPWE", "VmFsdWVTZXQ"] {
        let error = provider
            .value_sets(None, 10, Some(cursor))
            .await
            .expect_err(cursor);
        assert!(
            matches!(error, ServiceError::BadRequest(_)),
            "{cursor}: {error:?}"
        );
    }
    let asked = server.received_requests().await.expect("requests are kept");
    assert_eq!(asked.len(), 0);
}

#[tokio::test]
async fn an_expired_page_is_the_callers_and_a_refused_search_the_servers() {
    let server = MockServer::start().await;
    Mock::given(path("/ValueSet"))
        .respond_with(ResponseTemplate::new(410))
        .mount(&server)
        .await;
    let provider = provider(&server.uri());
    // `ValueSet?page=9`.
    let expired = provider
        .value_sets(None, 10, Some("VmFsdWVTZXQ_cGFnZT05"))
        .await
        .expect_err("the page has expired");
    assert!(
        matches!(expired, ServiceError::BadRequest(_)),
        "{expired:?}"
    );
    let refused = provider
        .value_sets(None, 10, None)
        .await
        .expect_err("the search is refused");
    assert!(matches!(refused, ServiceError::Fault(_)), "{refused:?}");
}

#[tokio::test]
async fn a_value_sets_count_is_the_total_of_an_empty_expansion() {
    for (expansion, count) in [(json!({ "total": 4 }), Some(4)), (json!({}), None)] {
        let server = MockServer::start().await;
        operation("/ValueSet/$expand")
            .and(parameter("url", VALUE_SET))
            .respond_with(expanded(expansion))
            .mount(&server)
            .await;
        let counted = provider(&server.uri())
            .value_set_count(VALUE_SET)
            .await
            .expect("the set is known");
        assert_eq!(counted, count);
        let sent = inputs(&server).await;
        assert!(sent.contains(&("count".to_owned(), json!(0))), "{sent:?}");
    }
}

#[tokio::test]
async fn an_unknown_value_set_has_no_count() {
    let server = MockServer::start().await;
    operation("/ValueSet/$expand")
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let error = provider(&server.uri())
        .value_set_count(VALUE_SET)
        .await
        .expect_err("the set is unknown");
    assert!(is_unknown(&error), "{error:?}");
}
