// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer's routes.
//!
//! A path holds no identifier but the ids the CDR mints, and a search travels
//! in a `POST` body, so no request line, span or log line carries a subject
//! id, a name, a birth date or a search term.

use ferrohealth_session::paths::{CALLBACK, LAUNCH, LOGIN, LOGOUT, SESSION};
use ferrohealth_session::routes::{callback, launch, login, logout, watch};
use http::Method;
use laravel::routing::Router;

use crate::http::handlers::{
    access, access_log, aql, archetype, archetype_upload, archetypes, auth, compose, composition,
    compositions, contributions, dashboard, ehrs, errors, help, parties, party, patients,
    preferences, record, status, stored, tags, template, template_compositions, template_upload,
    templates, value_set,
};
use crate::http::middleware::signed_in::signed_in;
use crate::sign_in::{EXPIRED, SIGN_IN, SIGNED_OUT, ViewerPages};

/// The `web` routes: the sign-in, the pages behind a live session, and the
/// fallback that answers every other path with the not-found page.
pub fn web(route: &mut Router) {
    route.get(LOGIN, login::<ViewerPages>);
    route.get(LAUNCH, launch::<ViewerPages>);
    route.get(CALLBACK, callback::<ViewerPages>);
    route.post(LOGOUT, logout::<ViewerPages>);
    route.on(&[Method::GET, Method::POST], SESSION, watch::<ViewerPages>);
    route.get(SIGN_IN, auth::sign_in);
    route.post(SIGN_IN, auth::basic);
    route.get(SIGNED_OUT, auth::ended);
    route.get(EXPIRED, auth::ended);
    route.put("/language", preferences::language);
    route.middleware(signed_in).group(|route| {
        // Each page module declares its own routes; one line per module, in name order.
        access::routes(route);
        access_log::routes(route);
        aql::routes(route);
        archetype::routes(route);
        archetype_upload::routes(route);
        archetypes::routes(route);
        compose::routes(route);
        composition::routes(route);
        compositions::routes(route);
        contributions::routes(route);
        dashboard::routes(route);
        ehrs::routes(route);
        help::routes(route);
        parties::routes(route);
        party::routes(route);
        patients::routes(route);
        preferences::routes(route);
        record::routes(route);
        status::routes(route);
        stored::routes(route);
        tags::routes(route);
        template::routes(route);
        template_compositions::routes(route);
        template_upload::routes(route);
        templates::routes(route);
        value_set::routes(route);
    });
    route.fallback(errors::not_found);
}
