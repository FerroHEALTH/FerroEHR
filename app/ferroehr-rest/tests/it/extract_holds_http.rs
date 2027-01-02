// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The hold a professional placed on the person's access travels with an EHR Extract
//! (Regulation (EU) 2025/327 Art. 3(3), `docs/law/eu/ehds/text.html`).
//!
//! The list is an `ITEM_TREE` in `EXTRACT_SPEC.other_details` (RM `ehr_extract`, "Other
//! specification items. Archetypable."). No openEHR spec governs the list or what a
//! receiver does with it: our own design/extension.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferroehr::policy_register::Register;
use ferroehr::service::FerroEhrService;
use http::{Request, StatusCode, header};
use jiff::Timestamp;
use openehr_its::xml::runtime::{Namespace, to_xml};
use openehr_rm::prelude::Extract;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_delay_http::{
    admin, amend, app, commit, ehr_as, patient, patient_with, professional, read, send,
};
use crate::common;
use crate::common::EXT;
use crate::import_holds_http::{LIMIT, ago, compositions_of, exported, holds, own_record, version};
use crate::smart_extract_http::{extract, item, unheld};

/// The archetype of the list.
const ARCHETYPE: &str = "openEHR-EHR-ITEM_TREE.person_access_holds.v1";

/// A note that must not leave the server it was written on.
const NOTE: &str = "told by telephone first";

/// A server that holds no category, and the person's EHR on it.
struct Server {
    /// Keeps the database.
    _db: testkit::TestDb,
    /// Its pool.
    pool: PgPool,
    /// The service behind the routes.
    svc: Arc<FerroEhrService>,
    /// The routes.
    app: Router,
    /// The person's EHR.
    ehr: String,
}

impl Server {
    /// With the access-delay register off.
    async fn off() -> Self {
        let (db, pool, svc, app) = app(false).await;
        let ehr = own_record(&app, &pool).await;
        Self {
            _db: db,
            pool,
            svc,
            app,
            ehr,
        }
    }

    /// With the register on and a limit of `hours`.
    async fn on(hours: u32) -> Self {
        let server = Self::off().await;
        server.turn_on(hours).await;
        server
    }

    /// Turns the register on, for no category, with a limit of `hours`.
    async fn turn_on(&self, hours: u32) {
        let register =
            json!({ "enabled": true, "categories": [], "max_delay": format!("{hours}h") });
        self.svc
            .put_policy_register(Register::AccessDelay, 0, &register.to_string())
            .await
            .expect("turn the access delay on");
    }

    /// A composition a professional holds until `until`; its object id.
    async fn held(&self, until: Timestamp) -> String {
        let vo = commit(&self.app, &self.ehr).await;
        self.hold(&vo, until).await;
        vo
    }

    /// Holds `vo` until `until` as a professional.
    async fn hold(&self, vo: &str, until: Timestamp) {
        let hold = json!({ "ehr_id": self.ehr, "vo_id": vo, "until": until.to_string(),
            "note": NOTE });
        let (status, body) = admin(&self.app, "access-delay", &hold).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "hold: {body}");
    }

    /// Releases `vo` as a professional.
    async fn release(&self, vo: &str) {
        let released = json!({ "ehr_id": self.ehr, "vo_id": vo });
        let (status, body) = admin(&self.app, "access-delay/release", &released).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    }

    /// The answer to `credential`'s import of `document` into the person's EHR: the status,
    /// the notices and the body.
    async fn answers(&self, credential: &str, document: &Value) -> (StatusCode, String, String) {
        let request = Request::post(format!("{EXT}/message/import/{}", self.ehr))
            .header(header::AUTHORIZATION, credential)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(document.to_string()))
            .expect("a request");
        let (status, headers, body) = common::send(&self.app, request).await;
        let notices = headers
            .get("ferroehr-notices")
            .and_then(|notices| notices.to_str().ok())
            .unwrap_or_default();
        (status, notices.to_owned(), body)
    }

    /// The professional's import of `document`, which lands; its notices.
    async fn receives(&self, document: &Value) -> String {
        let (status, notices, body) = self.answers(&professional(), document).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "import: {body}");
        notices
    }

    /// What the person is answered for the object of `uid`.
    async fn person_reads(&self, uid: &str) -> StatusCode {
        read(&self.app, &self.ehr, object(uid), &patient(&self.ehr)).await
    }
}

/// The object id of the version uid or object id `uid`.
fn object(uid: &str) -> &str {
    uid.split("::").next().expect("an object id")
}

/// The moment in `hours` from now, in whole seconds.
fn ahead(hours: i64) -> Timestamp {
    ago(-hours)
}

/// The member `of` a register row as a moment.
fn moment(row: &Value, of: &str) -> Timestamp {
    row[of]
        .as_str()
        .and_then(|at| at.parse().ok())
        .expect("a moment")
}

/// The list that tells of `held`, each an object and the end of its hold.
fn list(held: &[(&str, &str)]) -> Value {
    let element = |at: &str, value: Value| {
        json!({ "_type": "ELEMENT", "name": { "_type": "DV_TEXT", "value": at },
            "archetype_node_id": at, "value": value })
    };
    let items: Vec<Value> = held
        .iter()
        .map(|(object, until)| {
            json!({ "_type": "CLUSTER", "name": { "_type": "DV_TEXT", "value": "held" },
                "archetype_node_id": "id11", "items": [
                    element("id12", json!({ "_type": "DV_TEXT", "value": object })),
                    element("id13", json!({ "_type": "DV_DATE_TIME", "value": until })),
                ] })
        })
        .collect();
    json!({ "_type": "ITEM_TREE", "name": { "_type": "DV_TEXT", "value": "holds" },
        "archetype_node_id": ARCHETYPE, "items": items })
}

/// An `EXTRACT_SPEC` for the EHR `ehr` that states `other_details`.
fn specification(ehr: &str, other_details: &Value) -> Value {
    json!({
        "_type": "EXTRACT_SPEC",
        "extract_type": { "_type": "DV_CODED_TEXT", "value": "openehr-ehr",
            "defining_code": { "_type": "CODE_PHRASE", "code_string": "openehr-ehr",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } },
        "include_multimedia": false,
        "priority": 0,
        "link_depth": 0,
        "manifest": { "_type": "EXTRACT_MANIFEST", "entities": [{
            "_type": "EXTRACT_ENTITY_MANIFEST", "extract_id_key": ehr, "ehr_id": ehr }] },
        "other_details": other_details,
    })
}

/// The extract of `versions` of one composition whose specification states `other_details`.
fn stating(versions: &[Value], other_details: &Value) -> Value {
    let mut document = extract(&[item("X_VERSIONED_COMPOSITION", versions)]);
    document["specification"] = specification(&uuid::Uuid::now_v7().to_string(), other_details);
    document
}

/// The first version of a composition with a result, and the extract that tells of a hold on
/// it until `until`.
fn told(until: &str) -> (String, Value) {
    let first = unheld();
    let document = stating(
        &[version(&first, 1, ago(1), true)],
        &list(&[(object(&first), until)]),
    );
    (first, document)
}

/// Art. 3(3): what a professional holds at the source is absent for the person at the
/// receiver too, until the same end or until a professional there releases it.
#[tokio::test]
async fn a_professionals_hold_goes_with_the_extract() {
    let source = Server::on(72).await;
    let until = ahead(24);
    let vo = source.held(until).await;
    let document = compositions_of(exported(&source.app, &source.ehr).await);

    let receiver = Server::on(72).await;
    assert_eq!(receiver.receives(&document).await, "");
    assert_eq!(receiver.person_reads(&vo).await, StatusCode::NOT_FOUND);
    let staff = read(&receiver.app, &receiver.ehr, &vo, &professional()).await;
    assert_eq!(staff, StatusCode::OK, "a hold is for the person alone");

    let held = holds(&receiver.app, &receiver.ehr).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["basis"], "professional", "{held:?}");
    assert_eq!(moment(&held[0], "withheld_until"), until);
    receiver.release(&vo).await;
    assert_eq!(receiver.person_reads(&vo).await, StatusCode::OK);
}

/// The clone of a whole record keeps the hold as an import into a record does.
#[tokio::test]
async fn a_cloned_record_keeps_a_professionals_hold() {
    let source = Server::on(72).await;
    let vo = source.held(ahead(24)).await;
    let document = exported(&source.app, &source.ehr).await;

    let (_db, _pool, svc, target) = app(false).await;
    svc.put_policy_register(
        Register::AccessDelay,
        0,
        r#"{"enabled": true, "categories": [], "max_delay": "72h"}"#,
    )
    .await
    .expect("turn the access delay on");
    let (status, body) = send(
        &target,
        "POST",
        &format!("{EXT}/message/import"),
        &professional(),
        Some(("application/json", document.to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "clone: {body}");
    let held = holds(&target, &source.ehr).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["vo_id"], vo.as_str(), "{held:?}");
    assert_eq!(held[0]["basis"], "professional", "{held:?}");
}

/// An extract in XML tells of the hold as one in JSON does.
#[tokio::test]
async fn the_hold_goes_with_an_extract_in_xml() {
    let source = Server::on(72).await;
    let vo = source.held(ahead(24)).await;
    let document: Extract =
        openehr_its::json::from_canonical_value(&exported(&source.app, &source.ehr).await)
            .expect("an EXTRACT");
    let document = to_xml(&document, "extract", Namespace::V2).expect("XML");

    let (_db, _pool, _svc, target) = app(false).await;
    let uri = format!("{EXT}/message/import");
    let body = Some(("application/xml", document));
    let (status, body) = send(&target, "POST", &uri, &professional(), body).await;
    assert_eq!(status, StatusCode::CREATED, "clone: {body}");
    let held = holds(&target, &source.ehr).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["vo_id"], vo.as_str(), "{held:?}");
}

/// The list names the object and the end, and nothing of why it is held.
#[tokio::test]
async fn the_list_names_the_object_and_the_end_alone() {
    let source = Server::on(72).await;
    let until = ahead(24);
    let vo = source.held(until).await;
    commit(&source.app, &source.ehr).await;
    let document = exported(&source.app, &source.ehr).await;

    let stated = &document["specification"]["other_details"];
    assert_eq!(stated["_type"], "ITEM_TREE", "{stated}");
    assert_eq!(stated["archetype_node_id"], ARCHETYPE, "{stated}");
    let held = stated["items"].as_array().expect("the held objects");
    assert_eq!(held.len(), 1, "one of the two is held: {stated}");
    assert_eq!(held[0]["items"][0]["value"]["value"], vo.as_str());
    let end: Timestamp = held[0]["items"][1]["value"]["value"]
        .as_str()
        .and_then(|end| end.parse().ok())
        .expect("the end");
    assert_eq!(end, until);
    assert_eq!(held[0]["items"].as_array().map(Vec::len), Some(2));
    assert!(!document.to_string().contains(NOTE), "the note stays here");
}

/// The Member State of the receiver decides which categories are delayed there, so the hold a
/// category placed is not told; nor is one that a professional released.
#[tokio::test]
async fn a_hold_by_category_and_a_released_one_are_not_told() {
    let (_db, _pool, _svc, by_category) = app(true).await;
    let ehr = ehr_as(&by_category, &professional(), None).await;
    commit(&by_category, &ehr).await;
    assert_eq!(holds(&by_category, &ehr).await.len(), 1);
    let document = exported(&by_category, &ehr).await;
    assert_eq!(document["specification"].get("other_details"), None);

    let source = Server::on(72).await;
    let vo = source.held(ahead(24)).await;
    source.release(&vo).await;
    let document = exported(&source.app, &source.ehr).await;
    assert_eq!(document["specification"].get("other_details"), None);
}

/// A request states no hold of this server: its list is taken out, or gives way to the
/// holds that stand here.
#[tokio::test]
async fn a_request_cannot_state_a_hold() {
    let source = Server::on(72).await;
    let vo = commit(&source.app, &source.ehr).await;
    let claimed = ahead(48).to_string();
    let request = specification(&source.ehr, &list(&[(&vo, &claimed)]));
    let export = || async {
        let uri = format!("{EXT}/message/export");
        let body = Some(("application/json", request.to_string()));
        let (status, body) = send(&source.app, "POST", &uri, &professional(), body).await;
        assert_eq!(status, StatusCode::OK, "export: {body}");
        serde_json::from_str::<Value>(&body).expect("EXTRACT json")
    };
    let document = export().await;
    assert_eq!(document["specification"].get("other_details"), None);

    source.hold(&vo, ahead(24)).await;
    let document = export().await;
    assert!(!document.to_string().contains(&claimed), "{document}");
    let stated = &document["specification"]["other_details"]["items"];
    assert_eq!(stated.as_array().map(Vec::len), Some(1), "{stated}");
}

/// The receiver's limit binds the hold: it ends no later than that long after the import.
#[tokio::test]
async fn the_hold_ends_within_the_limit_of_the_receiver() {
    let receiver = Server::on(72).await;
    let (first, document) = told(&ahead(500).to_string());
    receiver.receives(&document).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::NOT_FOUND);
    let held = holds(&receiver.app, &receiver.ehr).await;
    assert_eq!(held.len(), 1, "{held:?}");
    let began = moment(&held[0], "withheld_at");
    assert_eq!(moment(&held[0], "withheld_until"), began + LIMIT);
}

/// A hold whose end passed on the way holds nothing.
#[tokio::test]
async fn a_hold_that_has_ended_holds_nothing() {
    let receiver = Server::on(72).await;
    for end in [ago(1).to_string(), "0001-01-01T00:00:00Z".to_owned()] {
        let (first, document) = told(&end);
        assert_eq!(receiver.receives(&document).await, "", "{end}");
        assert_eq!(receiver.person_reads(&first).await, StatusCode::OK, "{end}");
    }
    assert_eq!(
        holds(&receiver.app, &receiver.ehr).await,
        Vec::<Value>::new()
    );
}

/// With the register off the hold is stored and withholds nothing, and the answer says so;
/// it withholds once the register is on.
#[tokio::test]
async fn a_receiver_without_the_delay_says_that_the_hold_is_not_in_force() {
    let receiver = Server::off().await;
    let until = ahead(24);
    let (first, document) = told(&until.to_string());
    let notices = receiver.receives(&document).await;
    assert!(notices.contains("holds-not-in-force=1"), "{notices:?}");
    assert_eq!(receiver.person_reads(&first).await, StatusCode::OK);
    let held = holds(&receiver.app, &receiver.ehr).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(moment(&held[0], "withheld_until"), until);

    receiver.turn_on(72).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::NOT_FOUND);
}

/// What another system states in `other_details` is its own, and an extract without the list
/// says nothing of holds.
#[tokio::test]
async fn an_extract_without_the_list_imports_as_before() {
    let receiver = Server::on(72).await;
    let first = unheld();
    let mut foreign = list(&[("no object", "no end")]);
    foreign["archetype_node_id"] = json!("openEHR-EHR-ITEM_TREE.other_system.v1");
    let document = stating(&[version(&first, 1, ago(1), true)], &foreign);
    assert_eq!(receiver.receives(&document).await, "");
    assert_eq!(receiver.person_reads(&first).await, StatusCode::OK);

    let second = unheld();
    let plain = extract(&[item(
        "X_VERSIONED_COMPOSITION",
        &[version(&second, 1, ago(1), true)],
    )]);
    assert_eq!(receiver.receives(&plain).await, "");
    assert_eq!(receiver.person_reads(&second).await, StatusCode::OK);
    assert_eq!(
        holds(&receiver.app, &receiver.ehr).await,
        Vec::<Value>::new()
    );
}

/// A list that cannot be followed is refused and nothing of the extract is stored: the
/// person could read at once what it meant to hold.
#[tokio::test]
async fn a_list_that_cannot_be_followed_refuses_the_import() {
    let receiver = Server::on(72).await;
    let first = unheld();
    let held = object(&first);
    let end = ahead(24).to_string();
    let good = list(&[(held, &end)]);
    let changed = |at: &str, to: Value| {
        let mut list = good.clone();
        *list.pointer_mut(at).expect("a place in the list") = to;
        list
    };
    let elsewhere = uuid::Uuid::now_v7().to_string();
    let local = end.trim_end_matches('Z').to_owned();
    let more = json!([
        good["items"][0]["items"][0],
        good["items"][0]["items"][1],
        good["items"][0]["items"][1]
    ]);
    for (what, wrong) in [
        ("an object of no version", list(&[(&elsewhere, &end)])),
        ("an object twice", list(&[(held, &end), (held, &end)])),
        ("no object", list(&[])),
        ("no id", list(&[("the result", &end)])),
        ("an id in capitals", list(&[(&held.to_uppercase(), &end)])),
        ("no moment", list(&[(held, "tomorrow")])),
        ("no time zone", list(&[(held, &local)])),
        (
            "another class",
            changed("/items/0/items/1/value/_type", json!("DV_TEXT")),
        ),
        (
            "another node",
            changed("/items/0/archetype_node_id", json!("id19")),
        ),
        ("one item more", changed("/items/0/items", more)),
    ] {
        let document = stating(&[version(&first, 1, ago(1), true)], &wrong);
        let (status, _, body) = receiver.answers(&professional(), &document).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{what}: {body}");
    }
    let stored = read(&receiver.app, &receiver.ehr, held, &professional()).await;
    assert_eq!(stored, StatusCode::NOT_FOUND);
    assert_eq!(
        holds(&receiver.app, &receiver.ehr).await,
        Vec::<Value>::new()
    );
}

/// Once a professional here released the object, the person reads it, whatever a later
/// extract tells of it.
#[tokio::test]
async fn what_was_released_here_stays_released() {
    let receiver = Server::on(72).await;
    let end = ahead(24).to_string();
    let (first, document) = told(&end);
    receiver.receives(&document).await;
    receiver.release(object(&first)).await;

    let second = stating(
        &[version(&first, 2, Timestamp::now(), true)],
        &list(&[(object(&first), &end)]),
    );
    assert_eq!(receiver.receives(&second).await, "");
    assert_eq!(receiver.person_reads(&first).await, StatusCode::OK);
    assert_eq!(holds(&receiver.app, &receiver.ehr).await.len(), 1);
}

/// The version an import adds is the latest one (RM common `VERSIONED_OBJECT.latest_version`,
/// "the most recently added version"), so its hold applies after a version written here too;
/// a deletion brings nothing to hold.
#[tokio::test]
async fn the_version_an_import_adds_is_held_after_one_from_here() {
    let receiver = Server::on(72).await;
    let first = unheld();
    let plain = extract(&[item(
        "X_VERSIONED_COMPOSITION",
        &[version(&first, 1, ago(3), true)],
    )]);
    receiver.receives(&plain).await;
    amend(&receiver.app, &receiver.pool, &receiver.ehr, object(&first)).await;

    let second = stating(
        &[version(&first, 2, ago(2), true)],
        &list(&[(object(&first), &ahead(24).to_string())]),
    );
    receiver.receives(&second).await;
    assert_eq!(holds(&receiver.app, &receiver.ehr).await.len(), 1);
    assert_eq!(receiver.person_reads(&first).await, StatusCode::NOT_FOUND);

    let gone = unheld();
    let deletion = stating(
        &[version(&gone, 1, ago(1), false)],
        &list(&[(object(&gone), &ahead(24).to_string())]),
    );
    receiver.receives(&deletion).await;
    assert_eq!(holds(&receiver.app, &receiver.ehr).await.len(), 1);
}

/// What the person or a representative committed at the source, and what the person imports
/// themself, is not held from them.
#[tokio::test]
async fn what_the_person_wrote_or_imports_is_not_held() {
    let receiver = Server::on(72).await;
    let end = ahead(24).to_string();
    let (first, mut document) = told(&end);
    document["chapters"][0]["items"][0]["item"]["versions"][0]["commit_audit"]["committer"] =
        json!({ "_type": "PARTY_SELF" });
    receiver.receives(&document).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::OK);

    let (second, document) = told(&end);
    let person = patient_with(&receiver.ehr, "patient/composition-*.cruds");
    let (status, _, body) = receiver.answers(&person, &document).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "import: {body}");
    assert_eq!(receiver.person_reads(&second).await, StatusCode::OK);
    assert_eq!(
        holds(&receiver.app, &receiver.ehr).await,
        Vec::<Value>::new()
    );
}
