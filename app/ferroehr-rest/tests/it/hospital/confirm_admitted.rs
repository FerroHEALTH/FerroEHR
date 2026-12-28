// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A request is confirmed by the policy it was admitted on: a change made
//! through another replica while the request runs decides it, also when
//! another request of its own replica has read the change by then. The run
//! admitted before the change leaves nothing, and the request runs once more
//! on the policy in force. No openEHR spec governs the copies: our own design.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use ferroehr::service::FerroEhrService;
use http::StatusCode;
use serde_json::json;

use crate::common::BASE;
use crate::hospital::abac::answered;
use crate::hospital::build::{composition, world};
use crate::hospital::confirm_after::{classify_the_encounter, recorded};
use crate::hospital::metrics::{instruments, reruns};
use crate::hospital::replicas::deaf_service;
use crate::hospital::world::{ENCOUNTER, World, call, router};

/// A replica that hears nothing, over the service `svc`: once `armed`, the
/// next request it admits before its handler runs meets the change of
/// [`classify_the_encounter`], and another request of the replica that
/// confirms its copies up front, before that handler starts.
async fn overtaken(
    world: &Arc<World>,
    svc: &Arc<FerroEhrService>,
    armed: &Arc<AtomicBool>,
) -> Router {
    let beside = router(&world.config, svc).await;
    let (changed, shared, armed) = (Arc::clone(world), Arc::clone(svc), Arc::clone(armed));
    let step = move || {
        let (world, svc) = (Arc::clone(&changed), Arc::clone(&shared));
        let (beside, armed) = (beside.clone(), Arc::clone(&armed));
        async move {
            if armed.swap(false, Ordering::AcqRel) {
                // A task of its own, outside the request's task-local state, as
                // another client's requests are.
                tokio::spawn(async move {
                    let held = svc.access_policy().in_force().version;
                    classify_the_encounter(&world).await;
                    let uri = format!(
                        "{BASE}/ehr/{}/versioned_composition/{}",
                        world.ehr, world.vitals.vo
                    );
                    call(&beside, "jansen", "GET", &uri, Some("TREAT"), None).await;
                    assert!(
                        svc.access_policy().in_force().version > held,
                        "the other request read the change"
                    );
                })
                .await
                .expect("the change and the other request");
            }
        }
    };
    let seamed = Arc::new(FerroEhrService::clone(svc).with_after_admission_seam(step));
    router(&world.config, &seamed).await
}

/// The compositions of the world's EHR as Dr. Jansen's query on `app` reads
/// them.
async fn queried(world: &World, app: &Router) -> Vec<String> {
    let body = json!({
        "q": format!(
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = '{}'",
            world.ehr
        )
    });
    let uri = format!("{BASE}/query/aql");
    let answer = call(app, "jansen", "POST", &uri, Some("TREAT"), Some(&body)).await;
    assert_eq!(answer.status, StatusCode::OK, "the query: {}", answer.body);
    let rows = answer.json()["rows"].as_array().expect("rows").clone();
    rows.iter()
        .map(|row| row[0].as_str().expect("a uid").to_owned())
        .collect()
}

/// A commit admitted before a policy change that refuses it is refused, though
/// its replica holds the change when the commit reaches the store: nothing is
/// stored, the request ran once more, and its records are the one refusal.
#[tokio::test]
async fn a_commit_admitted_before_a_change_its_replica_has_read_is_refused() {
    let (provider, exporter) = instruments();
    let world = Arc::new(Box::pin(world()).await);
    let (svc, _drain, _elsewhere) = deaf_service(&world).await;
    let armed = Arc::new(AtomicBool::new(false));
    let app = overtaken(&world, &svc, &armed).await;
    let uri = format!("{BASE}/ehr/{}/composition", world.ehr);
    let body = composition(ENCOUNTER, "Follow-up encounter", "Dr. Anna Jansen");
    let commit = || call(&app, "jansen", "POST", &uri, Some("TREAT"), Some(&body));
    let stored = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM clinical.version WHERE kind = 'COMPOSITION'",
        )
        .fetch_one(&world.pool)
        .await
        .expect("the count")
    };
    let landed = commit().await;
    assert_eq!(landed.status, StatusCode::CREATED, "{}", landed.body);
    let (held, before) = (stored().await, reruns(&provider, &exporter));

    armed.store(true, Ordering::Release);
    let refused = commit().await;
    assert!(!armed.load(Ordering::Acquire), "the change was made");
    answered(&refused, StatusCode::FORBIDDEN, Some("refused-sensitivity"));
    assert_eq!(stored().await, held, "neither run stored the encounter");
    assert_eq!(
        reruns(&provider, &exporter),
        before + 1,
        "the commit ran once more, and only once"
    );
    let records = recorded(&world, &refused.request_id()).await;
    assert!(!records.is_empty(), "the refusal is recorded");
    assert!(
        records.iter().all(|(_, outcome)| *outcome != 0),
        "no record tells of an admitted commit: {records:?}"
    );
}

/// A query admitted before a policy change that withholds a composition
/// withholds it, though its replica holds the change when the query's
/// statement runs, and the request ran once more.
#[tokio::test]
async fn a_query_admitted_before_a_change_its_replica_has_read_withholds() {
    let (provider, exporter) = instruments();
    let world = Arc::new(Box::pin(world()).await);
    let (svc, _drain, _elsewhere) = deaf_service(&world).await;
    let armed = Arc::new(AtomicBool::new(false));
    let app = overtaken(&world, &svc, &armed).await;
    let encounter = world.encounter.version.clone();
    let served = queried(&world, &app).await;
    assert!(served.contains(&encounter), "served before: {served:?}");
    let before = reruns(&provider, &exporter);

    armed.store(true, Ordering::Release);
    let withheld = queried(&world, &app).await;
    assert!(!armed.load(Ordering::Acquire), "the change was made");
    assert!(!withheld.contains(&encounter), "withheld: {withheld:?}");
    assert_eq!(
        reruns(&provider, &exporter),
        before + 1,
        "the query ran once more, and only once"
    );
}
