// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART `composition-` scope of a write on an imported COMPOSITION (master08
//! §Resource Scopes): an update and a delete need a grant for the template the copy
//! states, though this server does not hold that template.

use axum::body::Body;
use ferroehr::service::ehr::scope::Unscoped;
use http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::version_update::WriteRequest;

use crate::commit_set_rules_http::{FIRST, event, next};
use crate::common;
use crate::smart_contribution_http::{CREATE, World};
use crate::smart_extract_http::{imported, item, received};
use crate::smart_http::{config, issuer, token};

const BASE: &str = "/ferroehr/rest/openehr/v1";
/// The template the copy states, which no server of the test holds.
const STATED: &str = "Invented.Absent.v1";
/// A grant on the template the update names, and on no other.
const NAMED: &str = "user/composition-International*.cruds";
/// A grant on both templates.
const BOTH: &str = "user/composition-International*.cruds user/composition-Invented*.cruds";

/// A service over the store of `db`.
fn service(db: &testkit::TestDb) -> FerroEhrService {
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
}

/// Sets the template of each composition of the extract `value` to `stated`, or
/// takes it out.
fn restate(value: &mut Value, stated: Option<&str>) {
    match value {
        Value::Object(members) => {
            if members.get("_type") == Some(&json!("COMPOSITION")) {
                let details = &mut members["archetype_details"];
                match (stated, details.as_object_mut()) {
                    (Some(stated), _) => details["template_id"]["value"] = json!(stated),
                    (None, Some(details)) => drop(details.remove("template_id")),
                    (None, None) => {}
                }
            }
            members
                .values_mut()
                .for_each(|value| restate(value, stated));
        }
        Value::Array(items) => items.iter_mut().for_each(|value| restate(value, stated)),
        _ => {}
    }
}

/// Imports into `target` an EHR with one IPS composition that states the template
/// `stated`, or none; returns the EHR and the uid of the composition's version.
async fn import(target: &FerroEhrService, stated: Option<&str>) -> (EhrId, String) {
    let db = testkit::db().await.expect("the source database");
    let source = service(&db);
    source
        .template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("the IPS template uploads");
    let ehr = EhrId(uuid::Uuid::now_v7());
    Box::pin(source.create_ehr_with_id_meta(ehr, WriteRequest::new(None)))
        .await
        .expect("the EHR is created");
    let composition = openehr_its::json::from_canonical_value(&common::ips_canonical_composition())
        .expect("the IPS composition decodes");
    let uid = Box::pin(source.create_composition(ehr, WriteRequest::new(composition)))
        .await
        .expect("the source commits")
        .version_uid();
    let mut extract = source.export_ehr(ehr, &Unscoped).await.expect("the export");
    restate(&mut extract, stated);
    let extract = openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&extract)
        .expect("an EXTRACT");
    Box::pin(target.import_ehr(None, extract, &Unscoped))
        .await
        .expect("the import");
    (ehr, uid)
}

/// An update and a delete of the copy answer `403` under a grant on the template
/// the update names alone, and pass under one on both.
#[tokio::test]
async fn a_write_on_an_imported_composition_needs_a_grant_on_the_template_it_states() {
    assert_a_write_needs(Some(STATED), NAMED, BOTH).await;
}

/// A copy that states no template is written under a grant on every template alone.
#[tokio::test]
async fn a_write_on_an_imported_composition_of_no_template_needs_a_grant_on_every_one() {
    assert_a_write_needs(None, BOTH, "user/composition-*.cruds").await;
}

/// An update and a delete of a copy that states the template `stated`, or none,
/// answer `403` under the grant `short`, and the update passes under `enough`.
async fn assert_a_write_needs(stated: Option<&str>, short: &str, enough: &str) {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    let svc = service(&db);
    svc.template_adl14_upload(&common::ips_opt_xml())
        .await
        .expect("the IPS template uploads");
    let (ehr, uid) = import(&svc, stated).await;
    let object = uid.split("::").next().expect("an object id");
    let write = |method: Method, path: &str, scope: &str, body: Body| {
        Request::builder()
            .method(method)
            .uri(format!("{BASE}/ehr/{ehr}/composition/{path}"))
            .header(header::AUTHORIZATION, token(&uri, scope, &json!({})))
            .header(header::IF_MATCH, format!("\"{uid}\""))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .expect("a request")
    };
    let mut unnamed = common::ips_canonical_composition();
    unnamed
        .as_object_mut()
        .expect("a COMPOSITION")
        .remove("uid");
    let ips = || Body::from(unnamed.to_string());

    let (status, _, body) = common::send(&app, write(Method::PUT, object, short, ips())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) =
        common::send(&app, write(Method::DELETE, &uid, short, Body::empty())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, body) = common::send(&app, write(Method::PUT, object, enough, ips())).await;
    assert!(status.is_success(), "{status} {body}");
}

/// What an import of `items` under a grant to create alone is answered, without the
/// `instance` of the problem, which names the one request (RFC 9457 §3.1.5).
async fn answered(world: &World, items: &[Value]) -> (StatusCode, bool, Value) {
    let (status, challenged, said) = imported(world, CREATE, items).await;
    let mut said: Value = serde_json::from_str(&said).expect("a problem");
    let problem = said.as_object_mut().expect("an object");
    problem.remove("instance").expect("it names its request");
    (status, challenged, said)
}

/// Under a grant to create alone, an extract of an EHR that was erased here gets the
/// refusal an extract of an EHR that is here gets, text included.
#[tokio::test]
async fn a_grant_to_create_gets_one_refusal_for_an_erased_source_and_one_in_use() {
    let world = World::new().await;
    let source = world.made("ehr", None).await;
    let held = world
        .made(&format!("ehr/{source}/composition"), Some(event(FIRST)))
        .await;
    let changed = received(&next(&held), 9, Some(&event(FIRST)));
    let mut of_source = item("X_VERSIONED_COMPOSITION", &[changed]);
    of_source["item"]["owner_id"]["id"]["value"] = json!(source);
    let items = [of_source];

    let in_use = answered(&world, &items).await;
    assert_eq!(in_use.0, StatusCode::FORBIDDEN, "{}", in_use.2);
    let erased = EhrId(source.parse().expect("an EHR id"));
    let deleted = service(&world.db).admin_ehr_delete(erased).await;
    deleted.expect("erased");
    assert_eq!(answered(&world, &items).await, in_use);
}
