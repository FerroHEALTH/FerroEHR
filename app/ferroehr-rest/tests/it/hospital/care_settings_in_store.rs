// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each way the demographic API serves a care relationship judges it by the
//! access settings the store holds, on every server process of a deployment:
//! here on a second one that was not notified of the settings in force. No
//! openEHR spec governs the copies: our own design.

use ferroehr::config::profile::SpecProfile;
use http::StatusCode;
use serde_json::json;

use crate::common::{BASE, EXT};
use crate::ehr_access_replicas::unnotified;
use crate::hospital::build::{directive, eva_directives, naming, settle, world};
use crate::hospital::replicas::second_under;
use crate::hospital::world::{Answer, World, call};

/// One way the demographic API serves the relationship of Eva with the
/// Cardiology team.
#[derive(Debug, Clone, Copy)]
enum Way {
    /// A version of the relationship.
    Version,
    /// The `relationships` of her `PERSON`.
    OfSource,
    /// The `reverse_relationships` of the team.
    OfTarget,
    /// A query over the relationships.
    Query,
}

impl Way {
    /// Its answer to Dr. Jansen, who treats her, from `app`.
    async fn ask(self, world: &World, app: &axum::Router) -> Answer {
        let (container, version) = &world.stays["Cardiology"];
        let (method, uri, body) = match self {
            Self::Version => (
                "GET",
                format!(
                    "{EXT}/demographic/versioned_party_relationship/{container}/version/{version}"
                ),
                None,
            ),
            Self::OfSource => (
                "GET",
                format!("{BASE}/demographic/person/{}", world.eva),
                None,
            ),
            Self::OfTarget => (
                "GET",
                format!("{BASE}/demographic/group/{}", world.teams["Cardiology"]),
                None,
            ),
            Self::Query => (
                "POST",
                format!("{BASE}/query/aql"),
                Some(json!({ "q": "SELECT r/uid/value FROM PARTY_RELATIONSHIP r" })),
            ),
        };
        call(app, "jansen", method, &uri, Some("TREAT"), body.as_ref()).await
    }

    /// The answer once her settings refuse Dr. Jansen.
    fn refused(self) -> StatusCode {
        match self {
            Self::Version => StatusCode::NOT_FOUND,
            Self::OfSource | Self::OfTarget | Self::Query => StatusCode::OK,
        }
    }

    /// Whether `body` serves `relationship`. A refused version names the id
    /// the request asked for, as an unknown one does, so the version itself
    /// is looked for.
    fn serves(self, body: &str, relationship: &str) -> bool {
        match self {
            Self::Version => body.contains("ORIGINAL_VERSION"),
            Self::OfSource | Self::OfTarget | Self::Query => body.contains(relationship),
        }
    }
}

/// Eva's restriction against Dr. Jansen, committed through the first process,
/// decides `way` on the second, which no notification reached.
async fn judged_by_the_store(way: Way) {
    let mut world = Box::pin(world()).await;
    let mut config = world.config.clone();
    if matches!(way, Way::OfTarget) {
        config.spec_profile = SpecProfile::Stable;
    }
    let (svc, other, _drain) = second_under(&world, &config).await;
    let relationship = world.stays["Cardiology"].0.clone();
    let shown = way.ask(&world, &other).await;
    assert_eq!(shown.status, StatusCode::OK, "{way:?}: {}", shown.body);
    assert!(
        way.serves(&shown.body, &relationship),
        "{way:?} serves the relationship to who treats her: {}",
        shown.body
    );

    unnotified(&world.pool).await;
    let heard = svc.ehr_access_listened().notifications();
    let jansen = naming("PERSON", &world.people["jansen"].person);
    let refusing = directive("restriction", "deny", &json!({ "applies_to": jansen }));
    let settings = eva_directives(&world, None, &[refusing]);
    settle(&mut world, &settings).await;

    let answer = way.ask(&world, &other).await;
    assert_eq!(
        svc.ehr_access_listened().notifications(),
        heard,
        "the second process was not notified"
    );
    assert_eq!(answer.status, way.refused(), "{way:?}: {}", answer.body);
    assert!(
        !way.serves(&answer.body, &relationship),
        "{way:?} is judged by the settings the store holds: {}",
        answer.body
    );
}

#[tokio::test]
async fn a_version_of_a_care_relationship_is_judged_by_the_settings_in_the_store() {
    Box::pin(judged_by_the_store(Way::Version)).await;
}

#[tokio::test]
async fn the_care_relationships_of_a_person_are_judged_by_the_settings_in_the_store() {
    Box::pin(judged_by_the_store(Way::OfSource)).await;
}

#[tokio::test]
async fn the_care_relationships_that_name_a_team_are_judged_by_the_settings_in_the_store() {
    Box::pin(judged_by_the_store(Way::OfTarget)).await;
}

#[tokio::test]
async fn a_query_over_care_relationships_is_judged_by_the_settings_in_the_store() {
    Box::pin(judged_by_the_store(Way::Query)).await;
}
