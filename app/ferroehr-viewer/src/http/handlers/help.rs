// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /help`: the book, what is new, the diagnostic and About.
//!
//! About names the manufacturer with its postal address and contact
//! (Regulation (EU) 2025/327 Art. 30(1)(g), Regulation (EU) 2017/745 Annex I
//! section 23.2(c)). It states this build of the viewer (`crate::about`), and
//! the CDR's own release and the ITS-REST release it implements, read from
//! its public status document; a read that fails is drawn as its failure
//! beside the build.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::about::BUILD;
use crate::cdr::Cdr;
use crate::manufacturer::MANUFACTURER;
use crate::views::part::Part;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/help", show);
}

/// The CDR as About states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    /// The CDR's release.
    pub version: String,
    /// The ITS-REST release it implements.
    pub rest_api: String,
}

/// The help page.
pub async fn show(cdr: Inject<Cdr>) -> Page {
    let server = Part::of("status", cdr.standing().await, |status| Server {
        version: status.server_version,
        rest_api: status.openehr_rest_api_version,
    });
    inertia::render(
        "Help",
        props! { build => BUILD, server => server, manufacturer => MANUFACTURER },
    )
}
