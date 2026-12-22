// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /server`: the Server overview.
//!
//! It draws the CDR's state, posture and build from its management
//! surface. Its reads run at once and each stands
//! alone, so an endpoint the deployment has not opted in is drawn as its
//! `404` beside the others.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::views::part::Part;
use crate::views::server::Standings;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/server", show);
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
