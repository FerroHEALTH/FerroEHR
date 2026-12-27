// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /settings`: the configuration the CDR runs with, redacted, by
//! section, each value read-only because it comes from the CDR's file.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::http::handlers::server::off;
use crate::views::part::Part;
use crate::views::settings::sections;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/settings", show);
}

/// The Settings page.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let configuration = cdr.configuration(&credential).await;
    let sections = Part::managed("configuration", configuration, sections);
    inertia::render(
        "Settings",
        props! {
            off => off([("env", sections.is_off())]),
            sections => sections,
        },
    )
}
