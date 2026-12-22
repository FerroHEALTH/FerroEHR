// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Server pages under `/server`.
//!
//! Each draws the CDR's state from its management surface. A page's reads
//! run at once and each stands alone, so an endpoint the deployment has not
//! opted in is drawn as its `404` beside the others.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::views::part::Part;
use crate::views::server::Standings;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/server", show);
    route.get("/server/health", health);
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
