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
    access_log, auth, compose, composition, compositions, contributions, dashboard, ehrs, errors,
    help, marks, parties, patients, preferences, record, status, stored, tags,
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
        route.get("/", dashboard::show);
        route.get("/patients", patients::index);
        route.post("/patients", patients::search);
        route.get("/patients/new", ehrs::new);
        route.post("/patients/new", ehrs::create);
        route.get("/patients/import", ehrs::import_form);
        route.post("/patients/import", ehrs::import);
        route.get("/patients/import/check", ehrs::import_form);
        route.post("/patients/import/check", ehrs::check);
        route.get("/patients/{ehr_id}", record::summary);
        route.delete("/patients/{ehr_id}", record::delete);
        route.get("/patients/{ehr_id}/problems", record::problems);
        route.get("/patients/{ehr_id}/medication", record::medication);
        route.get("/patients/{ehr_id}/results", record::results);
        route.get("/patients/{ehr_id}/status", status::show);
        route.get("/patients/{ehr_id}/contributions", contributions::index);
        route.get("/patients/{ehr_id}/legal-marks", marks::show);
        route.post(
            "/patients/{ehr_id}/legal-marks/restriction",
            marks::restrict,
        );
        route.post(
            "/patients/{ehr_id}/legal-marks/restriction/lift",
            marks::lift,
        );
        route.post("/patients/{ehr_id}/legal-marks/objection", marks::object);
        route.post("/patients/{ehr_id}/legal-marks/hold", marks::hold);
        route.post("/patients/{ehr_id}/legal-marks/release", marks::release);
        route.get("/patients/{ehr_id}/tags", tags::index);
        route.post("/patients/{ehr_id}/tags", tags::store);
        route.delete("/patients/{ehr_id}/tags", tags::destroy);
        route.get("/patients/{ehr_id}/access-log", access_log::index);
        route.get("/patients/{ehr_id}/access-log/{uid}", access_log::show);
        route.put("/patients/{ehr_id}/status", status::update);
        route.get("/patients/{ehr_id}/compositions", compositions::index);
        route.post("/patients/{ehr_id}/compositions", compositions::narrow);
        route.get("/patients/{ehr_id}/compositions/new", compose::new);
        route.post("/patients/{ehr_id}/compositions/new", compose::create);
        route.get("/patients/{ehr_id}/compositions/{uid}", composition::show);
        route.put("/patients/{ehr_id}/compositions/{uid}", compose::update);
        route.get("/patients/{ehr_id}/compositions/{uid}/edit", compose::edit);
        route.get(
            "/patients/{ehr_id}/compositions/{uid}/versions",
            composition::versions,
        );
        route.get(
            "/patients/{ehr_id}/compositions/{uid}/document",
            composition::document,
        );
        route.post("/patients/{ehr_id}/subject", patients::reveal);
        route.get("/parties", parties::index);
        route.post("/parties", parties::search);
        route.post("/parties/{uid}/identifier", parties::reveal);
        route.get("/preferences", preferences::show);
        route.put("/preferences", preferences::update);
        route.get("/queries/stored", stored::index);
        route.get("/queries/stored/{name}", stored::definition);
        route.get("/queries/stored/{name}/run", stored::run_form);
        route.post("/queries/stored/{name}/run", stored::run);
        route.get("/queries/stored/{name}/versions", stored::versions);
        route.delete("/queries/stored/{name}/versions/{version}", stored::delete);
        route.get("/help", help::show);
    });
    route.fallback(errors::not_found);
}
