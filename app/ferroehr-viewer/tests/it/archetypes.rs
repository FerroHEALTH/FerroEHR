// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype list, an archetype's page and its file over a `wiremock`
//! CDR, which answers its own extension routes for archetypes and AQL for
//! the compositions of a template.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The Definition API's archetypes at the CDR.
const ARCHETYPES: &str = "/ferroehr/rest/extensions/v1/definition/archetype";

/// An ADL 1.4 archetype of the CKM.
const BLOOD_PRESSURE: &str = include_str!(
    "../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-OBSERVATION.blood_pressure.v2.adl"
);

/// Serves both summary lists, one source of each release and the
/// compositions of one template.
async fn serve(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    for adl in ["adl1.4", "adl2"] {
        Mock::given(method("GET"))
            .and(path(format!("{ARCHETYPES}/{adl}/summaries")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                fixture(&format!("archetype-summaries-{adl}.json"))?,
                "application/json",
            ))
            .mount(&viewer.cdr)
            .await;
    }
    for (route, source) in [
        (
            "adl1.4/openEHR-EHR-OBSERVATION.blood_pressure.v2",
            BLOOD_PRESSURE.to_owned(),
        ),
        (
            "adl2/openEHR-EHR-CLUSTER.anatomical_location.v1.0.0",
            fixture("archetype.adls")?,
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("{ARCHETYPES}/{route}")))
            .and(header("accept", "text/plain"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(source, "text/plain"))
            .mount(&viewer.cdr)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_string_contains("Example vital signs.v1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("count-compositions.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

#[tokio::test]
async fn the_archetype_pages_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    for address in [
        "/archetypes",
        "/archetypes/openEHR-EHR-OBSERVATION.pulse.v2",
        "/archetypes/openEHR-EHR-OBSERVATION.pulse.v2/download",
    ] {
        viewer.app.get(address).await.assert_redirect_to("/sign-in");
    }
}

#[tokio::test]
async fn the_list_holds_both_releases_with_their_facts() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/archetypes")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Archetypes")
        .has_count("archetypes.listing.value.rows", 4)
        .equals("archetypes.listing.value.total", 4)
        .equals("archetypes.listing.value.rows.0.adl", "2")
        .equals("archetypes.listing.value.rows.0.templates", 0)
        .equals("archetypes.listing.value.rows.2.concept", "Blood pressure")
        .equals("archetypes.listing.value.rows.2.templates", 2)
        .equals("archetypes.listing.value.rows.2.lifecycle", "published");
}

#[tokio::test]
async fn a_term_a_release_and_use_narrow_the_list() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/archetypes?q=PULSE&adl=1.4&inUse=true")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("archetypes.search", "PULSE")
        .equals("archetypes.adl", "1.4")
        .equals("archetypes.inUse", true)
        .has_count("archetypes.listing.value.rows", 1)
        .equals(
            "archetypes.listing.value.rows.0.id",
            "openEHR-EHR-OBSERVATION.pulse.v2",
        );
}

#[tokio::test]
async fn a_refused_list_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let list = viewer
        .app
        .get("/archetypes")
        .cookie(SESSION_COOKIE, &session)
        .await;
    list.assert_ok();
    list.assert_inertia()
        .equals("archetypes.listing.state", "failed")
        .equals("archetypes.listing.failure.status", 403);
    let page = viewer
        .app
        .get("/archetypes/openEHR-EHR-OBSERVATION.pulse.v2")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("archetype.header.state", "failed")
        .equals("archetype.definition", serde_json::Value::Null);
}

#[tokio::test]
async fn an_adl14_archetype_is_drawn_with_its_nodes_and_templates() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/archetypes/openEHR-EHR-OBSERVATION.blood_pressure.v2")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Archetype")
        .equals("archetype.header.value.archetype.concept", "Blood pressure")
        .equals(
            "archetype.header.value.templates.0.compositions",
            serde_json::Value::Null,
        )
        .equals("archetype.header.value.templates.1.compositions", 486_213)
        .equals("archetype.definition.value.nodes.0.code", "at0000")
        .equals("archetype.definition.value.nodes.4.name", "Systolic")
        .equals("archetype.definition.value.nodes.4.units.0", "mm[Hg]")
        .equals("archetype.definition.value.description.languages.0", "en");
}

#[tokio::test]
async fn an_adl2_archetype_is_drawn_with_its_nodes() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/archetypes/openEHR-EHR-CLUSTER.anatomical_location.v1.0.0")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("archetype.header.value.archetype.adl", "2")
        .has_count("archetype.definition.value.nodes", 3)
        .equals(
            "archetype.definition.value.description.licence",
            "CC BY-SA 4.0",
        );
}

#[tokio::test]
async fn an_unread_source_fails_beside_the_header() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/archetypes/openEHR-EHR-OBSERVATION.pulse.v2")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("archetype.header.state", "read")
        .equals("archetype.definition.state", "failed")
        .equals("archetype.definition.failure.status", 404);
}

#[tokio::test]
async fn an_archetype_the_cdr_does_not_store_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    for address in [
        "/archetypes/openEHR-EHR-OBSERVATION.none.v1",
        "/archetypes/openEHR-EHR-OBSERVATION.none.v1/download",
    ] {
        viewer
            .app
            .get(address)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
}

#[tokio::test]
async fn the_source_downloads_as_a_file_of_its_release() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await.expect("the CDR answers");
    for (id, name) in [
        (
            "openEHR-EHR-OBSERVATION.blood_pressure.v2",
            "openEHR-EHR-OBSERVATION.blood_pressure.v2.adl",
        ),
        (
            "openEHR-EHR-CLUSTER.anatomical_location.v1.0.0",
            "openEHR-EHR-CLUSTER.anatomical_location.v1.0.0.adls",
        ),
    ] {
        let file = viewer
            .app
            .get(format!("/archetypes/{id}/download"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        file.assert_ok();
        file.assert_header(
            "content-disposition",
            &format!("attachment; filename=\"{name}\""),
        );
    }
}
