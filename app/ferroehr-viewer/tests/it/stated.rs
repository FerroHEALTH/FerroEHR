// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a record states is not there or not known, on its summary: an
//! exclusion of adverse reactions beside the allergies, and every statement
//! that information is not available, each in its author's words.

use app::cdr::filed::{STATED, STATED_SECTIONS};
use app::cdr::record::MOST;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{AQL, SESSION_COOKIE, Viewer};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The composition that holds the statements.
const COMPOSITION: &str = "3c4d5e6f-2a3b-4c5d-8e9f-0a1b2c3d4e5f";

/// A row of the record's statements: its archetype, what it excludes, its words,
/// its comment and its reason, in a composition that started in 2024, with
/// `tail` behind its cells.
fn stated_row(
    archetype: &str,
    [excluded, words, comment, reason]: [Option<&str>; 4],
    tail: &str,
) -> String {
    let cell =
        |text: Option<&str>| text.map_or_else(|| String::from("null"), |text| format!("{text:?}"));
    format!(
        r#"["{COMPOSITION}::example.cdr::1","532",{{"_type":"PARTY_SELF"}},"openEHR-EHR-EVALUATION.{archetype}",{},{},{},{},
        "2024-02-01T09:00:00Z","2024-02-01T09:05:00Z"{tail}]"#,
        cell(excluded),
        cell(words),
        cell(comment),
        cell(reason)
    )
}

/// Answers the query `aql` with `rows`.
async fn answer(viewer: &Viewer, aql: &str, rows: &[String]) {
    viewer
        .serve_queried(&[aql], format!(r#"{{"rows":[{}]}}"#, rows.join(",")))
        .await;
}

/// The summary page of the invented record.
async fn summary_page(viewer: &Viewer) -> TestResponse {
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .app
        .get(format!("/patients/{EHR}"))
        .cookie(SESSION_COOKIE, &session)
        .await
}

/// An exclusion names what it excludes in the code of its element's name
/// (`openEHR-EHR-EVALUATION.exclusion_global.v1`, `at0002`: `at0007` is the
/// global exclusion of adverse reactions), and its words stay its author's.
#[tokio::test]
async fn an_exclusion_of_adverse_reactions_stands_beside_the_allergies_in_its_own_words() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let exclusion = "exclusion_global.v1";
    let words = "No known environmental allergies";
    let stated = [Some("at0007"), Some(words), Some("Asked at intake"), None];
    let rows = [
        stated_row(
            exclusion,
            [Some("at0005"), Some("No known medications"), None, None],
            "",
        ),
        stated_row(exclusion, stated, ""),
        stated_row(
            exclusion,
            [Some("at0003"), Some("No known problems"), None, None],
            "",
        ),
    ];
    answer(&viewer, STATED, &rows).await;
    let heading = r#",{"_type":"DV_TEXT","value":"Allergies"}"#;
    answer(
        &viewer,
        STATED_SECTIONS,
        &[stated_row(exclusion, stated, heading)],
    )
    .await;
    let page = summary_page(&viewer).await;
    let page = page.assert_inertia();
    page.equals("summary.stated.state", "read")
        .has_count("summary.stated.value.allergies", 1)
        .has_count("summary.stated.value.unavailable", 0)
        .has_count("summary.allergies.value", 3)
        .equals(
            "summary.allergies.value.0.start",
            "2026-11-02T09:15:00+01:00",
        )
        .equals(
            "summary.allergies.value.2.committed",
            "2025-03-12T10:30:00Z",
        );
    let said = "summary.stated.value.allergies.0";
    page.equals(&format!("{said}.words"), words)
        .equals(&format!("{said}.details.0"), "Asked at intake")
        .equals(&format!("{said}.start"), "2024-02-01T09:00:00Z")
        .equals(&format!("{said}.sections.0"), "Allergies");
}

/// The absence of information has no code for what it is about
/// (`openEHR-EHR-EVALUATION.absence`), so each is listed whatever it says, and
/// the rows AQL answers for its reasons are one statement.
#[tokio::test]
async fn what_is_stated_as_not_available_is_listed_with_its_reasons() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (allergies, medication) = (
        "No information about allergies",
        "No information about medication",
    );
    let rows = [
        stated_row(
            "absence.v2",
            [None, Some(allergies), None, Some("Unconscious")],
            "",
        ),
        stated_row(
            "absence.v2",
            [None, Some(allergies), None, Some("No relative present")],
            "",
        ),
        stated_row("absence.v1", [None, Some(medication), None, None], ""),
        stated_row("absence.v1", [None, None, None, None], ""),
    ];
    answer(&viewer, STATED, &rows).await;
    let page = summary_page(&viewer).await;
    let page = page.assert_inertia();
    page.has_count("summary.stated.value.allergies", 0)
        .equals("summary.stated.value.more", false)
        .has_count("summary.stated.value.unavailable", 3)
        .equals("summary.stated.value.unavailable.0.words", allergies)
        .has_count("summary.stated.value.unavailable.0.details", 2)
        .equals(
            "summary.stated.value.unavailable.0.details.1",
            "No relative present",
        )
        .equals("summary.stated.value.unavailable.1.words", medication)
        .equals("summary.stated.value.unavailable.2.words", None::<&str>);
}

/// A record whose statements could not be read is no record that states nothing.
#[tokio::test]
async fn statements_that_could_not_be_read_are_their_failure_beside_the_allergies() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(STATED))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    summary_page(&viewer)
        .await
        .assert_inertia()
        .equals("summary.stated.state", "failed")
        .equals("summary.allergies.state", "read");
}

/// The statements the limit cuts off could hold an exclusion of adverse
/// reactions, so the page is told that there are more.
#[tokio::test]
async fn statements_the_limit_cuts_off_say_that_there_are_more() {
    for (held, more) in [(MOST, false), (MOST + 1, true)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let other = [Some("at0005"), Some("No known medications"), None, None];
        let rows = vec![stated_row("exclusion_global.v1", other, ""); held];
        answer(&viewer, STATED, &rows).await;
        summary_page(&viewer)
            .await
            .assert_inertia()
            .has_count("summary.stated.value.allergies", 0)
            .equals("summary.stated.value.more", more);
    }
}
