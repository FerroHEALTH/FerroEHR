// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Your access: who is signed in, how, and each scope of the session in
//! words, for a user and whoever helps them see why the CDR refuses
//! something. The page asks the CDR nothing, and no token reaches it.

use ferrohealth_session::record::Held;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::views::scope::Scope;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/your-access", show);
}

/// `GET /your-access`: the scopes of the session; who the user is and how
/// they signed in stands in the props every page shares.
pub async fn show(request: Request) -> Page {
    let scopes: Vec<Scope> = match request.extension::<Held>() {
        Some(Held::SignedIn(session)) => session
            .scopes()
            .iter()
            .map(|scope| Scope::from(scope.as_str()))
            .collect(),
        _ => Vec::new(),
    };
    inertia::render("YourAccess", props! { scopes => scopes })
}
