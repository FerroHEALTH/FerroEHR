// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The deletion of an ADL2 artefact another stored artefact depends on.
//!
//! AOM2 VARXR (`AM/docs/AOM2/master04.5-constraint_model-class_definitions.adoc`
//! §Validity Rules: `C_ARCHETYPE_ROOT`) requires every archetype reference to
//! "refer to an artefact that can be found in the current repository", so an
//! artefact in use is not deleted. No openEHR spec governs a deletion of a
//! definition artefact: our own design. Each test pins one sentence the book's
//! "Deleting a template" section says of it.

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;

use crate::adl2_fixture::adl2_source;
use crate::adl2_resolution::{TEMPLATE_PARENT, template_using};
use crate::fixtures::artefact_stored;

const OBSERVATION: &str = "openEHR-EHR-OBSERVATION.del_constituent.v1.0.0";

/// Stores each source, in order.
async fn upload(svc: &FerroEhrService, sources: &[String]) {
    for source in sources {
        svc.template_adl2_upload(source)
            .await
            .unwrap_or_else(|e| panic!("stored: {e:?}\n{source}"));
    }
}

/// The message of the conflict the deletion of `hrid` is refused with.
async fn refused(svc: &FerroEhrService, hrid: &str) -> String {
    let refused = svc.delete_artefact(hrid).await.expect_err("still in use");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
    refused.to_string()
}

/// An archetype two templates fill a slot with is not deleted: the refusal
/// names both, and the archetype stays stored.
#[tokio::test]
async fn an_archetype_templates_use_is_refused_naming_every_template() {
    let (db, svc) = crate::fixtures::service().await;
    let users = [
        "openEHR-EHR-COMPOSITION.del_uses_a.v1.0.0",
        "openEHR-EHR-COMPOSITION.del_uses_b.v1.0.0",
    ];
    upload(
        &svc,
        &[
            TEMPLATE_PARENT.to_owned(),
            adl2_source("archetype", OBSERVATION, None),
            template_using(users[0], OBSERVATION),
            template_using(users[1], OBSERVATION),
        ],
    )
    .await;

    let message = refused(&svc, OBSERVATION).await;
    for template in users {
        assert!(message.contains(template), "{message}");
    }
    assert!(
        artefact_stored(&db.pool(), OBSERVATION).await,
        "a refused deletion removes nothing"
    );
}

/// A specialised archetype keeps its parent, and so does every artefact built
/// on it: the refusal names the child and the template that uses the child.
#[tokio::test]
async fn a_specialisation_parent_is_refused_naming_the_child_and_its_users() {
    const PARENT: &str = "openEHR-EHR-OBSERVATION.del_parent.v1.0.0";
    const CHILD: &str = "openEHR-EHR-OBSERVATION.del_parent-child.v1.0.0";
    let (db, svc) = crate::fixtures::service().await;
    let template = "openEHR-EHR-COMPOSITION.del_uses_child.v1.0.0";
    upload(
        &svc,
        &[
            TEMPLATE_PARENT.to_owned(),
            adl2_source("archetype", PARENT, None),
            adl2_source("archetype", CHILD, Some(PARENT)),
            template_using(template, CHILD),
        ],
    )
    .await;

    let message = refused(&svc, PARENT).await;
    assert!(message.contains(CHILD), "{message}");
    assert!(message.contains(template), "{message}");
    assert!(artefact_stored(&db.pool(), PARENT).await);
}

/// An archetype nothing uses is deleted and leaves a template on another
/// archetype compiling, and once its template is gone the used archetype is
/// deleted too.
#[tokio::test]
async fn an_archetype_nothing_uses_is_deleted_and_a_used_one_after_its_users() {
    let (db, svc) = crate::fixtures::service().await;
    let unused = "openEHR-EHR-OBSERVATION.del_unused.v1.0.0";
    let user = "openEHR-EHR-COMPOSITION.del_user.v1.0.0";
    upload(
        &svc,
        &[
            TEMPLATE_PARENT.to_owned(),
            adl2_source("archetype", OBSERVATION, None),
            adl2_source("archetype", unused, None),
            template_using(user, OBSERVATION),
        ],
    )
    .await;

    svc.delete_artefact(unused).await.expect("nothing uses it");
    svc.template_adl2_opt_json(user.to_owned(), None)
        .await
        .expect("the template still compiles");

    svc.delete_artefact(user).await.expect("the template goes");
    svc.delete_artefact(OBSERVATION)
        .await
        .expect("its archetype goes after it");
    for hrid in [unused, user, OBSERVATION] {
        assert!(!artefact_stored(&db.pool(), hrid).await, "{hrid}");
    }
}
