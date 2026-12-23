// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the archetype summary lists
//! (`/definition/archetype/{adl1.4,adl2}/summaries`), driven through the
//! assembled router over a real `FerroEhrService` on a real `PostgreSQL`
//! (#7896).
//!
//! No openEHR spec governs these routes: the CDR's own extension beside the
//! id lists.

use axum::Router;
use http::{StatusCode, header};
use serde::Deserialize;

use crate::common;
use crate::common::send_body;

/// The ADL 1.4 archetype the prescription template is built on.
const PRESCRIPTION: &str = "openEHR-EHR-COMPOSITION.prescription.v1";

/// The COMPOSITION the ADL 2 template specialises, and its interface id.
const ENCOUNTER: &str =
    include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls");
const ENCOUNTER_ID: &str = "openEHR-EHR-COMPOSITION.cnf_encounter.v1";

/// The ADL 2 archetype the template uses, and one no template uses.
const USED: &str = "openEHR-EHR-OBSERVATION.sum_used.v1.0.0";
const UNUSED: &str = "openEHR-EHR-OBSERVATION.sum_unused.v1.0.0";

/// The ADL 2 template.
const TEMPLATE: &str = "openEHR-EHR-COMPOSITION.sum_uses.v1.0.0";

/// One archetype of a summary list.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    archetype_id: String,
    concept: Option<String>,
    lifecycle_state: Option<String>,
    created_timestamp: String,
    templates: Vec<String>,
}

/// A shared fixture of the knowledge corpus.
fn knowledge(path: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/fixtures/service/knowledge")
        .join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Upload `body` as `media_type` to `path` and assert it is stored.
async fn upload(app: &Router, path: &str, media_type: &str, body: String) {
    let req = common::req("POST", common::full(path))
        .header(header::CONTENT_TYPE, media_type)
        .body(body)
        .build();
    let (status, answer) = send_body(app, req).await;
    assert_eq!(status, StatusCode::CREATED, "{path}: {answer}");
}

/// The summary list at `path`.
async fn summaries(app: &Router, path: &str) -> Vec<Summary> {
    let req = common::req("GET", common::full(path)).build();
    let (status, body) = send_body(app, req).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).unwrap_or_else(|e| panic!("{path}: {e}: {body}"))
}

/// An ADL 2 archetype `hrid` whose root `OBSERVATION[id1]` is named `name`.
fn archetype(hrid: &str, name: &str) -> String {
    format!(
        "archetype (adl_version=2.0.6; rm_release=1.1.0)\n    {hrid}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    OBSERVATION[id1] matches {{ *}}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1\"] = <text = <\"{name}\"> description = <\"{name}.\">>\n        >\n    >\n"
    )
}

/// An ADL 2 template whose `content` holds one `use_archetype` of [`USED`].
fn template() -> String {
    format!(
        "template (adl_version=2.0.6; rm_release=1.1.0)\n    {TEMPLATE}\n\n\
         specialize\n    {ENCOUNTER_ID}\n\n\
         language\n    original_language = <[ISO_639-1::en]>\n\n\
         description\n    original_author = <[\"name\"] = <\"FerroEHR tests\">>\n    lifecycle_state = <\"published\">\n    details = <\n        \
         [\"en\"] = <\n            language = <[ISO_639-1::en]>\n        >\n    >\n\n\
         definition\n    COMPOSITION[id1.1] matches {{\n        \
         content matches {{\n            \
         use_archetype OBSERVATION[id2.1, {USED}]\n        }}\n    }}\n\n\
         terminology\n    term_definitions = <\n        [\"en\"] = <\n            \
         [\"id1.1\"] = <text = <\"Root\"> description = <\"Root.\">>\n            \
         [\"id2.1\"] = <text = <\"Filler\"> description = <\"Filler.\">>\n        >\n    >\n"
    )
}

/// An ADL 1.4 archetype answers its concept, lifecycle state and upload time,
/// with no template before one uses it and the template's id after.
#[tokio::test]
async fn an_adl14_archetype_answers_its_facts_and_the_template_that_uses_it() {
    let (_pg, app) = common::test_router().await;
    let path = "/definition/archetype/adl1.4/summaries";
    assert!(
        summaries(&app, path).await.is_empty(),
        "an empty store lists nothing"
    );

    let source = knowledge(&format!("archetypes/{PRESCRIPTION}.adl"));
    upload(&app, "/definition/archetype/adl1.4", "text/plain", source).await;
    let listed = summaries(&app, path).await;
    let [only] = listed.as_slice() else {
        panic!("one archetype: {listed:?}");
    };
    assert_eq!(only.archetype_id, PRESCRIPTION);
    assert_eq!(only.concept.as_deref(), Some("Prescription"));
    assert_eq!(only.lifecycle_state.as_deref(), Some("AuthorDraft"));
    assert!(
        only.created_timestamp.parse::<jiff::Timestamp>().is_ok(),
        "an RFC 3339 instant: {}",
        only.created_timestamp
    );
    assert!(only.templates.is_empty(), "no template uses it yet");

    let opt = knowledge("operational_templates/prescription.opt");
    upload(&app, "/definition/template/adl1.4", "application/xml", opt).await;
    let listed = summaries(&app, path).await;
    assert_eq!(
        listed.first().map(|s| s.templates.as_slice()),
        Some(["prescription".to_owned()].as_slice()),
        "the stored template names it: {listed:?}"
    );
}

/// An ADL 2 archetype a template uses names it, and one no template uses
/// names none.
#[tokio::test]
async fn an_adl2_archetype_names_the_templates_that_use_it() {
    let (_pg, app) = common::test_router().await;
    let artefacts = "/definition/template/adl2";
    upload(&app, artefacts, "text/plain", ENCOUNTER.to_owned()).await;
    upload(&app, artefacts, "text/plain", archetype(USED, "Used")).await;
    upload(&app, artefacts, "text/plain", archetype(UNUSED, "Unused")).await;
    upload(&app, artefacts, "text/plain", template()).await;

    let listed = summaries(&app, "/definition/archetype/adl2/summaries").await;
    let find = |id: &str| {
        listed
            .iter()
            .find(|s| s.archetype_id == id)
            .unwrap_or_else(|| panic!("{id} is listed: {listed:?}"))
    };
    let used = find(USED);
    assert_eq!(used.concept.as_deref(), Some("Used"));
    assert_eq!(used.lifecycle_state.as_deref(), Some("published"));
    assert_eq!(used.templates, [TEMPLATE]);
    assert!(find(UNUSED).templates.is_empty(), "no template uses it");
}

/// The summary lists page by `offset` and `fetch` as the id lists do, and
/// refuse a cursor that is not a number.
#[tokio::test]
async fn the_summary_lists_page_and_refuse_a_non_numeric_cursor() {
    let (_pg, app) = common::test_router().await;
    let artefacts = "/definition/template/adl2";
    upload(&app, artefacts, "text/plain", archetype(USED, "Used")).await;
    upload(&app, artefacts, "text/plain", archetype(UNUSED, "Unused")).await;
    let path = "/definition/archetype/adl2/summaries";

    let first = summaries(&app, &format!("{path}?fetch=1")).await;
    let second = summaries(&app, &format!("{path}?offset=1&fetch=1")).await;
    let ids: Vec<&str> = first
        .iter()
        .chain(&second)
        .map(|s| s.archetype_id.as_str())
        .collect();
    assert_eq!(ids, [UNUSED, USED], "HRID order, one per page");
    assert!(
        summaries(&app, &format!("{path}?offset=2"))
            .await
            .is_empty(),
        "an offset past the end yields nothing"
    );

    let req = common::req("GET", common::full(&format!("{path}?offset=many"))).build();
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}
