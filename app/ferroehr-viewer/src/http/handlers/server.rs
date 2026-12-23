// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Server pages under `/server`.
//!
//! Each draws the CDR's state from its management surface. A page's reads
//! run at once and each stands alone, so an endpoint the deployment has not
//! opted in is drawn as its `404` beside the others.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use std::collections::BTreeMap;

use crate::cdr::Cdr;
use crate::cdr::dashboard::{COMPOSITIONS, EHRS, TemplateKind};
use crate::cdr::parties::Narrowing;
use crate::cdr::query::Scope;
use crate::cdr::server::{Metric, Report};
use crate::views::activity;
use crate::views::dashboard::{StoredQueries, Templates};
use crate::views::metrics::Metrics;
use crate::views::part::Part;
use crate::views::server::Standings;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/server", show);
    route.get("/server/health", health);
    route.get("/server/repository", repository);
    route.get("/server/api", api);
    route.get("/server/metrics", metrics);
    route.get("/server/activity", activity);
}

/// The Server overview.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let (status, readiness, build) = tokio::join!(
        cdr.full_status(&credential),
        cdr.readiness(&credential),
        cdr.build(&credential),
    );
    inertia::render(
        "Server/Overview",
        props! {
            status => Part::of("server status", status, Standings::from),
            readiness => Part::of("server health", readiness, std::convert::identity),
            build => Part::of("server build", build, std::convert::identity),
        },
    )
}

/// `GET /server/health`: whether the CDR answers, and each dependency its
/// readiness probe checks.
pub async fn health(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let (status, readiness) = tokio::join!(cdr.status(), cdr.readiness(&credential));
    inertia::render(
        "Server/Health",
        props! {
            live => Part::of("status", status, |status| status.status == "UP"),
            readiness => Part::of("server health", readiness, std::convert::identity),
            checked => laravel::now().timestamp().to_string(),
        },
    )
}

/// `GET /server/repository`: the repository's identity and what it holds.
pub async fn repository(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let none = BTreeMap::<&str, String>::new();
    let (every_party, bound) = Narrowing::default().count();
    let (identity, ehrs, compositions, versions, contributions, parties, adl14, adl2, stored) = tokio::join!(
        cdr.identity(&credential),
        cdr.count(&credential, Scope::Population, EHRS, &none),
        cdr.count(&credential, Scope::Population, COMPOSITIONS, &none),
        cdr.report_count(&credential, Report::CompositionVersion),
        cdr.report_count(&credential, Report::Contribution),
        cdr.count(&credential, Scope::Population, &every_party, &bound),
        cdr.templates(&credential, TemplateKind::Adl14),
        cdr.templates(&credential, TemplateKind::Adl2),
        cdr.stored_queries(&credential),
    );
    let templates = adl14.and_then(|adl14| adl2.map(|adl2| Templates::of(&adl14, &adl2)));
    inertia::render(
        "Server/Repository",
        props! {
            identity => Part::of("repository identity", identity, std::convert::identity),
            ehrs => Part::of("ehrs", ehrs, std::convert::identity),
            compositions => Part::of("compositions", compositions, std::convert::identity),
            versions => Part::of("composition versions", versions, std::convert::identity),
            contributions => Part::of("contributions", contributions, std::convert::identity),
            parties => Part::of("parties", parties, std::convert::identity),
            templates => Part::of("templates", templates, |templates| templates.adl14 + templates.adl2),
            storedQueries => Part::of("stored queries", stored, |list| StoredQueries::of(&list).total),
        },
    )
}

/// `GET /server/api`: the interfaces the CDR serves and how clients sign in.
pub async fn api(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let (build, discovery) = tokio::join!(cdr.build(&credential), cdr.discovery(&credential));
    inertia::render(
        "Server/Api",
        props! {
            bases => cdr.bases(),
            build => Part::of("build", build, std::convert::identity),
            smart => Part::of("SMART configuration", discovery, std::convert::identity),
        },
    )
}

/// `GET /server/metrics`: the values the CDR exports now.
pub async fn metrics(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let metrics = cdr.metrics(&credential).await;
    inertia::render(
        "Server/Metrics",
        props! {
            metrics => Part::of("metrics", metrics, Metrics::from),
            prometheus => cdr.bases().prometheus,
        },
    )
}

/// `GET /server/activity`: what the CDR does now, from its gauges.
pub async fn activity(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let (in_flight, pools, tasks, queue, workers, memory) = tokio::join!(
        cdr.metric(&credential, activity::IN_FLIGHT),
        cdr.metric(&credential, activity::POOLS),
        cdr.metric(&credential, activity::TASKS),
        cdr.metric(&credential, activity::QUEUE),
        cdr.metric(&credential, activity::WORKERS),
        cdr.metric(&credential, activity::MEMORY),
    );
    let total = |metric: Metric| activity::total(&metric);
    inertia::render(
        "Server/Activity",
        props! {
            inFlight => Part::of("requests in flight", in_flight, total),
            pools => Part::of("database connections", pools, |metric| activity::pools(&metric)),
            tasks => Part::of("runtime tasks", tasks, total),
            queue => Part::of("runtime queue", queue, total),
            workers => Part::of("runtime workers", workers, total),
            memory => Part::of("resident memory", memory, total),
        },
    )
}
