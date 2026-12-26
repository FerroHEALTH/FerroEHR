// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Server pages under `/server`.
//!
//! Each draws the CDR's state from its management surface. A page's reads
//! run at once and each stands alone. An endpoint the CDR has switched off is
//! named with the setting that opens it, beside what the others answered.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use std::collections::BTreeMap;

use ferrohealth_health::document::Readiness;

use crate::cdr::dashboard::{Adl, COMPOSITIONS, EHRS};
use crate::cdr::parties::Narrowing;
use crate::cdr::query::Scope;
use crate::cdr::server::{Metric, Report};
use crate::cdr::{Cdr, CdrError, Credential};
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

/// The management endpoints among `endpoints`, by the name of their setting,
/// that the CDR has switched off.
#[must_use]
pub fn off<const N: usize>(endpoints: [(&'static str, bool); N]) -> Vec<&'static str> {
    endpoints
        .into_iter()
        .filter_map(|(endpoint, off)| off.then_some(endpoint))
        .collect()
}

/// The CDR's readiness, and whether it names each indicator's detail: with
/// the management endpoint off, the public document gives the states alone.
async fn checked(cdr: &Cdr, credential: &Credential) -> (Part<Readiness>, bool) {
    match cdr.readiness(credential).await {
        Err(error) if error.switched_off() => (
            Part::managed(
                "public readiness",
                cdr.public_readiness().await,
                std::convert::identity,
            ),
            false,
        ),
        read => (
            Part::of("server health", read, std::convert::identity),
            true,
        ),
    }
}

/// The Server overview.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let (status, (readiness, detailed), build) = tokio::join!(
        cdr.full_status(&credential),
        checked(&cdr, &credential),
        cdr.build(&credential),
    );
    let status = Part::managed("server status", status, Standings::from);
    let build = Part::managed("server build", build, std::convert::identity);
    let off = off([
        ("status", status.is_off()),
        ("health", !detailed),
        ("info", build.is_off()),
    ]);
    inertia::render(
        "Server/Overview",
        props! {
            off => off,
            status => status,
            readiness => readiness,
            build => build,
        },
    )
}

/// `GET /server/health`: whether the CDR answers, and each dependency its
/// readiness probe checks.
pub async fn health(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let (status, (readiness, detailed)) = tokio::join!(cdr.status(), checked(&cdr, &credential));
    inertia::render(
        "Server/Health",
        props! {
            off => off([("health", !detailed)]),
            live => Part::of("status", status, |status| status.status == "UP"),
            readiness => readiness,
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
        cdr.templates(&credential, Adl::Adl14),
        cdr.templates(&credential, Adl::Adl2),
        cdr.stored_queries(&credential),
    );
    let templates = adl14.and_then(|adl14| adl2.map(|adl2| Templates::of(&adl14, &adl2)));
    let identity = Part::managed("repository identity", identity, std::convert::identity);
    inertia::render(
        "Server/Repository",
        props! {
            off => off([("env", identity.is_off())]),
            identity => identity,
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
    let build = Part::managed("build", build, std::convert::identity);
    inertia::render(
        "Server/Api",
        props! {
            off => off([("info", build.is_off())]),
            bases => cdr.bases(),
            build => build,
            smart => Part::managed("SMART configuration", discovery, std::convert::identity),
        },
    )
}

/// `GET /server/metrics`: the values the CDR exports now.
pub async fn metrics(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    // The list alone says whether the endpoint is off: a listed metric that is refused is a fault.
    let metrics = match cdr.metric_names(&credential).await {
        Ok(names) => Part::of(
            "metrics",
            cdr.metrics(&credential, &names).await,
            Metrics::from,
        ),
        Err(error) => Part::managed("metrics", Err::<Vec<Metric>, _>(error), Metrics::from),
    };
    inertia::render(
        "Server/Metrics",
        props! {
            off => off([("metrics", metrics.is_off())]),
            metrics => metrics,
            prometheus => format!("{}/prometheus", cdr.bases().management),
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
    // A gauge the CDR does not export is a `404` as well, so the endpoint is off when all are.
    let every = [&in_flight, &pools, &tasks, &queue, &workers, &memory]
        .iter()
        .all(|read| read.as_ref().is_err_and(CdrError::switched_off));
    let total = |metric: Metric| activity::total(&metric);
    inertia::render(
        "Server/Activity",
        props! {
            off => off([("metrics", every)]),
            inFlight => Part::managed("requests in flight", in_flight, total),
            pools => Part::managed("database connections", pools, |metric| activity::pools(&metric)),
            tasks => Part::managed("runtime tasks", tasks, total),
            queue => Part::managed("runtime queue", queue, total),
            workers => Part::managed("runtime workers", workers, total),
            memory => Part::managed("resident memory", memory, total),
        },
    )
}
