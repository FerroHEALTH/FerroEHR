// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lifecycle state of a care relationship and of a membership over a
//! `wiremock` CDR: a change and an end keep the state of the version they
//! replace, and one that is out of use is not written at all.

#![expect(
    clippy::disallowed_types,
    reason = "a contribution is matched by the canonical JSON it holds"
)]

use laravel::testing::MakesHttpRequests as _;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_term::codes::VersionLifecycleState::{self, Abandoned, Complete, Inactive, Incomplete};
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockBuilder, ResponseTemplate};

use crate::care::{CONTRIBUTION, serve_care};
use crate::lost_answer::document;
use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The CDR's own extensions.
const EXTENSIONS: &str = "/ferroehr/rest/extensions/v1";

/// The invented EHR, a care relationship of its subject and a membership.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";
const CARE: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7";
const MEMBERSHIP: &str = "6f00ff00-0000-4000-8000-000000000001";

/// Where the CDR serves the membership and takes its next version.
const MEMBERSHIPS: &str = "/ferroehr/rest/extensions/v1/demographic/party_relationship/6f00ff00-0000-4000-8000-000000000001";

/// Which of the two relationships a case writes.
#[derive(Clone, Copy)]
pub(crate) enum Stored {
    /// The care relationship.
    Care,
    /// The membership.
    Membership,
}

impl Stored {
    /// Its id.
    fn uid(self) -> &'static str {
        match self {
            Self::Care => CARE,
            Self::Membership => MEMBERSHIP,
        }
    }

    /// Its current version.
    fn version(self) -> String {
        format!("{}::example.cdr::1", self.uid())
    }

    /// The write of its next version in the lifecycle state `code`, and the
    /// status the CDR answers it with.
    fn next(self, code: &str) -> (MockBuilder, u16) {
        match self {
            Self::Care => {
                let state = json!({ "defining_code": { "code_string": code } });
                let sent = json!({ "versions": [{ "lifecycle_state": state }] });
                let write = Mock::given(method("POST"))
                    .and(path(CONTRIBUTION))
                    .and(body_partial_json(sent));
                (write, 201)
            }
            Self::Membership => {
                let state = format!("lifecycle_state.code_string=\"{code}\"");
                let write = Mock::given(method("PUT"))
                    .and(path(MEMBERSHIPS))
                    .and(header("openehr-version", state.as_str()));
                (write, 204)
            }
        }
    }

    /// Where the CDR serves its versions.
    fn versioned(self) -> String {
        format!(
            "{EXTENSIONS}/demographic/versioned_party_relationship/{}",
            self.uid()
        )
    }

    /// Its page.
    fn page(self) -> String {
        match self {
            Self::Care => format!("/patients/{EHR}/care/{CARE}"),
            Self::Membership => format!("/memberships/{MEMBERSHIP}"),
        }
    }
}

/// Serves the current version of `stored`, which holds `data`, in the
/// lifecycle state `state`.
pub(crate) async fn serve_state_of(
    viewer: &Viewer,
    stored: Stored,
    state: VersionLifecycleState,
    data: &PartyRelationship,
) {
    let at = format!("{}/version/{}", stored.versioned(), stored.version());
    viewer.serve_version(&at, state, data).await;
}

/// Serves the document `body` at `at`.
async fn serve(viewer: &Viewer, at: &str, body: &str) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture(body).expect("a fixture"), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

/// A viewer whose CDR holds `stored` in `state`, and the session of a
/// signed-in user.
async fn holding(stored: Stored, state: VersionLifecycleState) -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let held = match stored {
        Stored::Care => {
            viewer.serve_record().await.expect("the record's reads");
            let status = format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status");
            serve(&viewer, &status, "ehr-status.json").await;
            serve_care(&viewer, &document("care-relationships.json")).await;
            let mut listed: Vec<PartyRelationship> =
                serde_json::from_str(&fixture("care-relationships.json").expect("a fixture"))
                    .expect("the relationships");
            listed.remove(0)
        }
        Stored::Membership => {
            let history = format!("{}/revision_history", stored.versioned());
            serve(&viewer, &history, "membership-history.json").await;
            serde_json::from_str(&fixture("membership.json").expect("a fixture"))
                .expect("a membership")
        }
    };
    serve_state_of(&viewer, stored, state, &held).await;
    (viewer, session)
}

/// The answer to a change of `stored`, or to its end.
async fn written(
    viewer: &Viewer,
    session: &str,
    stored: Stored,
    end: bool,
) -> laravel::testing::TestResponse {
    let page = stored.page();
    let version = stored.version();
    let request = if end {
        viewer
            .app
            .post(format!("{page}/end"))
            .form([("version", version.as_str())])
    } else {
        viewer.app.put(&page).form([
            ("version", version.as_str()),
            ("role", "ATND"),
            ("roleText", "Attending physician"),
            ("roleTerminology", "HL7_ParticipationType"),
            ("from", "2026-11-01"),
            ("until", "2027-01-31"),
        ])
    };
    request
        .header("referer", format!("http://localhost{page}"))
        .cookie(SESSION_COOKIE, session)
        .await
}

/// ITS-REST 1.1.0 overview, "openehr-version and openehr-audit-details": a
/// save that names no state makes the version complete.
#[tokio::test]
async fn a_change_and_an_end_keep_the_state_of_the_version_they_replace() {
    for stored in [Stored::Care, Stored::Membership] {
        for (state, code) in [(Complete, "532"), (Incomplete, "553")] {
            for end in [false, true] {
                let (viewer, session) = holding(stored, state).await;
                let (write, answered) = stored.next(code);
                write
                    .respond_with(ResponseTemplate::new(answered))
                    .expect(1)
                    .mount(&viewer.cdr)
                    .await;
                written(&viewer, &session, stored, end)
                    .await
                    .assert_redirect_to(stored.page());
            }
        }
    }
}

/// The access policy counts a complete and an incomplete relationship alone,
/// so a change of one out of use must not open a record again.
#[tokio::test]
async fn a_relationship_out_of_use_is_not_written() {
    for stored in [Stored::Care, Stored::Membership] {
        for state in [Inactive, Abandoned] {
            for end in [false, true] {
                let (viewer, session) = holding(stored, state).await;
                for write in [
                    Mock::given(method("PUT")),
                    Mock::given(method("POST")).and(path(CONTRIBUTION)),
                ] {
                    write
                        .respond_with(ResponseTemplate::new(204))
                        .expect(0)
                        .mount(&viewer.cdr)
                        .await;
                }
                written(&viewer, &session, stored, end)
                    .await
                    .assert_invalid_messages(&[("lifecycle", "lifecycle")]);
            }
        }
    }
}

/// A posted version of another relationship is no version of this one.
#[tokio::test]
async fn a_version_of_another_relationship_is_refused() {
    for (stored, other) in [
        (Stored::Care, Stored::Membership),
        (Stored::Membership, Stored::Care),
    ] {
        let (viewer, session) = holding(stored, Complete).await;
        viewer
            .app
            .post(format!("{}/end", stored.page()))
            .form([("version", other.version().as_str())])
            .header("referer", format!("http://localhost{}", stored.page()))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("version", "stale")]);
    }
}
