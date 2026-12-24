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

use crate::http::handlers;
use crate::http::middleware::readable_record::readable_record;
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
    route.get(SIGN_IN, handlers::auth::sign_in);
    route.post(SIGN_IN, handlers::auth::basic);
    route.get(SIGNED_OUT, handlers::auth::ended);
    route.get(EXPIRED, handlers::auth::ended);
    route.put("/language", handlers::preferences::language);
    // A page of a record is drawn only once the CDR let the user read it.
    let gates = (signed_in, readable_record);
    route.middleware(gates).group(|route| {
        // Each page module declares its own routes; one line per module, in name order.
        handlers::access::routes(route);
        handlers::access_log::routes(route);
        handlers::access_policy::routes(route);
        handlers::access_policy_edit::routes(route);
        handlers::access_review::routes(route);
        handlers::access_settings::routes(route);
        handlers::aql::routes(route);
        handlers::archetype::routes(route);
        handlers::archetype_upload::routes(route);
        handlers::archetypes::routes(route);
        handlers::archive::routes(route);
        handlers::audit::routes(route);
        handlers::audit_delivery::routes(route);
        handlers::audit_record::routes(route);
        handlers::build::routes(route);
        handlers::care::routes(route);
        handlers::care_offers::routes(route);
        handlers::care_one::routes(route);
        handlers::cohort::routes(route);
        handlers::compose::routes(route);
        handlers::composition::routes(route);
        handlers::compositions::routes(route);
        handlers::contribute::routes(route);
        handlers::contributions::routes(route);
        handlers::dashboard::routes(route);
        handlers::directory::routes(route);
        handlers::ehrs::routes(route);
        handlers::export::routes(route);
        handlers::give::routes(route);
        handlers::party_offers::routes(route);
        handlers::help::routes(route);
        handlers::identity::routes(route);
        handlers::integrity::routes(route);
        handlers::justification::routes(route);
        handlers::launch::routes(route);
        handlers::logging::routes(route);
        handlers::marks::routes(route);
        handlers::membership::routes(route);
        handlers::parties::routes(route);
        handlers::party::routes(route);
        handlers::party_form::routes(route);
        handlers::party_relationship::routes(route);
        handlers::patients::routes(route);
        handlers::policy_registers::routes(route);
        handlers::preferences::routes(route);
        handlers::record::routes(route);
        handlers::repository::routes(route);
        handlers::retention::routes(route);
        handlers::server::routes(route);
        handlers::settings::routes(route);
        handlers::status::routes(route);
        handlers::stored::routes(route);
        handlers::tags::routes(route);
        handlers::template::routes(route);
        handlers::template_compositions::routes(route);
        handlers::template_upload::routes(route);
        handlers::templates::routes(route);
        handlers::terminology::routes(route);
        handlers::value_set::routes(route);
        handlers::your_access::routes(route);
    });
    route.fallback(handlers::errors::not_found);
}
