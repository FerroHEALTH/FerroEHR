// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operational template of a specialised template over the wire, in both
//! published forms (#8344): without a `specialize` clause, as OPT2
//! `master03-opt_raw.adoc` §Artefact Structure defines it and `openehr-adl`
//! prints it, and with one, as the example of ITS-REST 1.1.0
//! `definition_template_adl2_upload` has it. Each is stored and served as it
//! was sent, and a composition commits under it with no source archetype
//! stored.

use axum::Router;
use http::{StatusCode, header};
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use serde_json::Value;

use crate::common::{self, BASE, create_ehr, etag_uid, send};

/// The template's id.
const TEMPLATE: &str = "openEHR-EHR-COMPOSITION.cnf_adl2_flat_a.v1.0.0";

/// The template's operational template, as `openehr-adl` prints it.
fn printed() -> String {
    let parse = |src: &str| parse_artefact(src, Dialect::Adl2).expect("the fixture parses");
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse(include_str!(
        "../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls"
    )));
    repo.insert(parse(include_str!(
        "../../../../corpus/fixtures/adl2/archetype/cnf_count_a.adls"
    )));
    let template = parse(include_str!(
        "../../../../corpus/fixtures/adl2/opt/flat_parity_a.adls"
    ));
    let opt = openehr_adl::opt::create_opt(&template, &repo)
        .expect("the operational template")
        .template;
    openehr_adl::print::print(&Archetype::AuthoredArchetype(Box::new(
        AuthoredArchetype::OperationalTemplate(Box::new(opt)),
    )))
    .expect("it prints")
}

async fn upload(app: &Router, source: &str) -> (StatusCode, String) {
    let req = common::req("POST", format!("{BASE}/definition/template/adl2"))
        .header(header::CONTENT_TYPE, "text/plain")
        .header("prefer", "return=representation")
        .body(source.to_owned())
        .build();
    let (status, _headers, body) = send(app, req).await;
    (status, body)
}

#[tokio::test]
async fn both_forms_are_stored_as_sent_and_take_a_composition() {
    let opt2 = printed();
    assert!(!opt2.contains("specialize"), "OPT2's form names no parent");
    let named = opt2.replacen(
        "\nlanguage\n",
        "\nspecialize\n    openEHR-EHR-COMPOSITION.cnf_encounter.v1\n\nlanguage\n",
        1,
    );
    assert_ne!(named, opt2, "the clause is added");

    for source in [opt2, named] {
        let (_pg, app) = common::test_router().await;
        let (status, body) = upload(&app, &source).await;
        assert_eq!(status, StatusCode::CREATED, "{body}\n{source}");

        let at = format!("{BASE}/definition/template/adl2/{TEMPLATE}");
        let get = common::req("GET", at.clone()).accept("text/plain").build();
        let (status, _headers, served) = send(&app, get).await;
        assert_eq!(status, StatusCode::OK, "{served}");
        assert_eq!(served, source, "served as it was sent");

        let example = common::req("GET", format!("{at}/example"))
            .accept("application/json")
            .build();
        let (status, _headers, composition) = send(&app, example).await;
        assert_eq!(status, StatusCode::OK, "{composition}");
        let ehr = create_ehr(&app).await;
        let commit = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .json(composition)
            .build();
        let (status, headers, body) = send(&app, commit).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let uid = etag_uid(&headers);
        let read = common::req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}"))
            .accept("application/json")
            .build();
        let (status, _headers, body) = send(&app, read).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let stored: Value = serde_json::from_str(&body).expect("a COMPOSITION");
        assert_eq!(
            stored["archetype_details"]["template_id"]["value"], TEMPLATE,
            "the composition reads back under its template"
        );
    }
}

/// A parent of another class is refused, whether or not it is stored.
#[tokio::test]
async fn a_parent_of_another_class_is_refused() {
    let (_pg, app) = common::test_router().await;
    let wrong = printed().replacen(
        "\nlanguage\n",
        "\nspecialize\n    openEHR-EHR-OBSERVATION.cnf_count_a.v1\n\nlanguage\n",
        1,
    );
    let (status, body) = upload(&app, &wrong).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("VSONCT"), "the rule is named: {body}");
}
