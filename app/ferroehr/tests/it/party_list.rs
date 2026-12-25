// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list (#8350) over a real PostgreSQL 19: rows that differ read
//! differently. RM demographic `PARTY.type()` is the text of a party's `name`
//! attribute, and only its `identities` name it, so a person without one has
//! no name; `ROLE.performer` says whose role a role is. Every name and
//! identifier is invented. No openEHR spec governs a list of parties: our own
//! design.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::patient_list::{FEMALE, patient, service};
use crate::policy_fixtures::{
    ADMIN, as_admin, as_holding, capability, create, granted, role, scope,
};
use ferroehr::ids::VoId;
use ferroehr::party_binding::card::Untold;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::party_list::{PartyEntry, PartyListRequest, PartyPage};
use ferroehr::service::demographic::types::PartyKind;

const LOGIN: &str = "urn:example:basic-user";
const PROFESSIONAL: &str = "openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1";

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A `DV_IDENTIFIER` element of the default person definitions.
fn identifier(issuer: &str, id_type: &str, id: &str) -> Value {
    json!({ "_type": "ELEMENT", "archetype_node_id": "id3", "name": text("Identifier"),
            "value": { "_type": "DV_IDENTIFIER", "issuer": issuer, "id": id, "type": id_type } })
}

/// The `PERSON` a provisioning client makes of `login`, with the identity
/// texts `names`, and a registration number that is no account.
fn professional(login: &str, names: &[&str]) -> Value {
    let mut details = json!({ "_type": "ITEM_TREE", "archetype_node_id": "id5",
                              "name": text("structure") });
    if !names.is_empty() {
        details["items"] = names
            .iter()
            .map(|name| {
                json!({ "_type": "ELEMENT", "archetype_node_id": "id6", "name": text("Name"),
                        "value": text(name) })
            })
            .collect();
    }
    json!({
        "_type": "PERSON", "archetype_node_id": PROFESSIONAL,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": PROFESSIONAL },
            "template_id": { "_type": "TEMPLATE_ID", "value": format!("{PROFESSIONAL}.0.0") } },
        "name": text("Healthcare professional"),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "name": text("details"),
            "items": [ identifier("urn:example:register", "registration", "SYN-88112210"),
                       identifier(LOGIN, "login", login),
                       identifier(LOGIN, "scim_user_name", login) ] },
        "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "id4",
            "name": text("Person name"), "details": details }]
    })
}

async fn person(svc: &FerroEhrService, body: &Value) -> VoId {
    create(svc, PartyKind::Person, body)
        .await
        .expect("the PERSON is created")
        .0
}

/// A `ROLE` performed by the `PERSON` `performer` granting it scopes.
async fn scopes_of(svc: &FerroEhrService, performer: VoId) -> VoId {
    let mut body = role(
        performer,
        &[capability(
            "hold_scopes",
            &[scope("scope", "user/aql-*.rs")],
        )],
    );
    body["performer"]["type"] = json!("PERSON");
    create(svc, PartyKind::Role, &body)
        .await
        .expect("the ROLE is created")
        .0
}

fn request(search: Option<&str>, kind: Option<PartyKind>) -> PartyListRequest {
    PartyListRequest {
        search: search.map(str::to_owned),
        uid: None,
        kind,
        offset: 0,
        limit: 25,
    }
}

async fn admin_page(svc: &FerroEhrService, request: &PartyListRequest) -> PartyPage {
    as_admin(async { Box::pin(svc.party_list(request)).await })
        .await
        .expect("the list reads")
}

fn row(page: &PartyPage, id: VoId) -> &PartyEntry {
    page.entries
        .iter()
        .find(|entry| entry.party.id == id.0)
        .expect("the party is listed")
}

/// Three logins with one grant each: every grant names its operation and its
/// own holder, and every holder is told by its login.
#[tokio::test]
async fn three_grants_of_three_logins_name_three_holders() {
    let (_db, svc) = service().await;
    let mut held = Vec::new();
    for login in ["ada", "bram", "cleo"] {
        let holder = person(&svc, &professional(login, &[])).await;
        held.push((scopes_of(&svc, holder).await, holder, login));
    }
    let page = admin_page(&svc, &request(None, Some(PartyKind::Role))).await;
    assert_eq!(page.total, 3);
    for (grant, holder, login) in held {
        let entry = row(&page, grant);
        assert_eq!(entry.party.summary.grants, [Operation::HoldScopes]);
        let performer = entry.performer.as_ref().expect("the role names its holder");
        assert_eq!(performer.id, holder.0);
        assert_eq!(performer.kind, PartyKind::Person);
        let first = performer
            .summary
            .identifiers
            .first()
            .expect("the holder has an identifier");
        assert_eq!((first.id.as_str(), first.account), (login, true));
    }
}

/// A person whose identities hold no text has a type and no name, and its
/// login stands once, before the number that is no account.
#[tokio::test]
async fn a_person_without_a_name_has_its_type_and_its_login() {
    let (_db, svc) = service().await;
    let nameless = person(&svc, &professional("ada", &[])).await;
    let named = person(&svc, &professional("bram", &["Bram Example"])).await;
    let page = admin_page(&svc, &request(None, Some(PartyKind::Person))).await;

    let summary = &row(&page, nameless).party.summary;
    assert_eq!(summary.r#type.as_deref(), Some("Healthcare professional"));
    assert_eq!((summary.name.as_deref(), summary.untold), (None, None));
    let identifiers: Vec<(&str, bool)> = summary
        .identifiers
        .iter()
        .map(|one| (one.id.as_str(), one.account))
        .collect();
    assert_eq!(identifiers, [("ada", true), ("SYN-88112210", false)]);

    let summary = &row(&page, named).party.summary;
    assert_eq!(summary.name.as_deref(), Some("Bram Example"));
}

/// A name in parts is told as one, with its parts and in their order.
#[tokio::test]
async fn a_name_in_parts_gives_its_parts() {
    let (_db, svc) = service().await;
    let mut body = patient("whole", "1980-01-01", FEMALE);
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.person.v1";
    body["archetype_node_id"] = json!(archetype);
    body["archetype_details"] = json!({ "_type": "ARCHETYPED", "rm_version": "1.1.0",
        "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } });
    body["identities"][0]["details"]["items"] = json!([
        { "_type": "ELEMENT", "archetype_node_id": "id8", "name": text("given"), "value": text("Alice") },
        { "_type": "ELEMENT", "archetype_node_id": "id9", "name": text("family"), "value": text("Bloom") }
    ]);
    let id = person(&svc, &body).await;
    let page = admin_page(&svc, &request(None, None)).await;
    let summary = &row(&page, id).party.summary;
    assert_eq!(
        (summary.name.as_deref(), summary.untold),
        (None, Some(Untold::Parts))
    );
    assert_eq!(summary.name_parts, ["Alice", "Bloom"]);
}

/// The identifier of a `PERSON` of the patient template is a patient's,
/// whatever its type says.
#[tokio::test]
async fn a_patients_identifier_is_no_account() {
    let (_db, svc) = service().await;
    let mut body = patient("Ada Proef", "1980-01-01", FEMALE);
    let items = body["details"]["items"]
        .as_array_mut()
        .expect("the details hold items");
    items.insert(0, identifier(LOGIN, "login", "SYN-4410"));
    let id = person(&svc, &body).await;
    let page = admin_page(&svc, &request(None, None)).await;
    let identifiers = &row(&page, id).party.summary.identifiers;
    assert_eq!(identifiers.len(), 1);
    assert!(identifiers.iter().all(|one| !one.account));
}

/// A client's identifier names the client, so it is an account.
#[tokio::test]
async fn a_client_is_told_by_its_client_id() {
    let (_db, svc) = service().await;
    let (client, _) = granted(&svc, "lab-engine", &[capability("access_demographic", &[])]).await;
    let page = admin_page(&svc, &request(None, Some(PartyKind::Agent))).await;
    let identifiers = &row(&page, client).party.summary.identifiers;
    let first = identifiers.first().expect("the client id");
    assert_eq!((first.id.as_str(), first.account), ("lab-engine", true));
}

/// Only an administrator reads a policy party: anyone else gets neither the
/// row nor its count.
#[tokio::test]
async fn a_grant_is_listed_for_an_administrator_only() {
    let (_db, svc) = service().await;
    let holder = person(&svc, &professional("ada", &["Ada Example"])).await;
    let grant = scopes_of(&svc, holder).await;
    let asked = request(None, None);

    let seen = as_holding(&[ADMIN], async { Box::pin(svc.party_list(&asked)).await })
        .await
        .expect("the list reads");
    assert_eq!(seen.total, 2);

    let seen = as_holding(&["CLINICIAN"], async {
        Box::pin(svc.party_list(&asked)).await
    })
    .await
    .expect("the list reads");
    let ids: Vec<Uuid> = seen.entries.iter().map(|entry| entry.party.id).collect();
    assert_eq!((seen.total, ids.as_slice()), (1, [holder.0].as_slice()));
    assert!(!ids.contains(&grant.0));
}

/// A search matches a part of a name in any case and a whole identifier,
/// never a part of one.
#[tokio::test]
async fn a_search_matches_a_name_part_or_a_whole_identifier() {
    let (_db, svc) = service().await;
    let ada = person(&svc, &professional("ada", &["Ada Example"])).await;
    let bram = person(&svc, &professional("bram", &["Bram Voorbeeld"])).await;
    for (search, want) in [
        ("voorb", vec![bram.0]),
        ("ada", vec![ada.0]),
        ("bram", vec![bram.0]),
        ("SYN-8811", vec![]),
    ] {
        let page = admin_page(&svc, &request(Some(search), None)).await;
        let ids: Vec<Uuid> = page.entries.iter().map(|entry| entry.party.id).collect();
        assert_eq!(ids, want, "searched {search}");
        assert_eq!(
            usize::try_from(page.total),
            Ok(want.len()),
            "counted {search}"
        );
    }
}

/// One party is asked for by its id, and one the caller may not read is not
/// answered.
#[tokio::test]
async fn one_party_is_asked_for_by_its_id() {
    let (_db, svc) = service().await;
    let holder = person(&svc, &professional("ada", &[])).await;
    let grant = scopes_of(&svc, holder).await;
    let asked = PartyListRequest {
        uid: Some(grant.0),
        ..request(None, None)
    };
    let page = admin_page(&svc, &asked).await;
    assert_eq!((page.total, page.entries.len()), (1, 1));
    let performer = row(&page, grant).performer.as_ref();
    assert_eq!(performer.map(|party| party.id), Some(holder.0));

    let hidden = as_holding(&["CLINICIAN"], async {
        Box::pin(svc.party_list(&asked)).await
    })
    .await
    .expect("the list reads");
    assert_eq!((hidden.total, hidden.entries.len()), (0, 0));
}

/// The pages follow one another, the newest commit first, and a deleted party
/// is in none.
#[tokio::test]
async fn the_pages_follow_one_another_without_a_deleted_party() {
    let (_db, svc) = service().await;
    let first = person(&svc, &professional("ada", &[])).await;
    let second = person(&svc, &professional("bram", &[])).await;
    let (_, uid) = create(&svc, PartyKind::Person, &professional("cleo", &[]))
        .await
        .expect("the PERSON is created");
    crate::policy_fixtures::delete(&svc, PartyKind::Person, &uid).await;
    let mut seen = Vec::new();
    for offset in 0..3 {
        let asked = PartyListRequest {
            offset,
            limit: 1,
            ..request(None, None)
        };
        let page = admin_page(&svc, &asked).await;
        assert_eq!(page.total, 2);
        seen.extend(page.entries.iter().map(|entry| entry.party.id));
    }
    assert_eq!(seen, [second.0, first.0]);
}
