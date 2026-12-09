// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Builds the hospital world through its public routes: the operator's
//! grant of the first SCIM client, SCIM for the staff with their role codes
//! and their care teams, the patient's and her representative's `PERSON`s
//! their logins bind, the Demographic API for the clients, the providers and
//! the care relationships, ITS-REST for the
//! record and Eva's own `EHR_ACCESS`, and the admin API for the controller's
//! `ACCESS_POLICY` with its rules (#5621).

use std::collections::BTreeMap;
use std::sync::Arc;

use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::sender::start;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{self, BASE, EXT};
use ferroehr::party_binding::grants::bootstrap::{ClientGrant, GrantElement, Granted, PersonGrant};
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::service::FerroEhrService;

use crate::hospital::world::{
    CONFIDENTIALITY, DEVICES, Doc, ENCOUNTER, LAB_TEMPLATE, LOGIN, MACHINES, MENTAL_HEALTH,
    PATIENTS, PROVIDERS, Provisioned, ROLES, ROOT, SCIM, SCIM_SCOPE, STAFF, TEAMS, VITALS, World,
    admit, call, capability, client, coded_in, config, day, named, party_ref, provider, read_party,
    region, replica, router, scim, term, text, update_party,
};

/// The extension FerroEHR's User attributes sit in.
const EXTENSION: &str = "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User";
/// FerroEHR's SCIM Group extension, which marks a care team.
const GROUP_EXTENSION: &str = "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:Group";

/// The audit configuration of every replica: the purposes of use the
/// hospital declares, recorded to the local store.
pub(crate) fn audit() -> AuditConfig {
    AuditConfig {
        purpose_codes: vec![
            "TREAT".to_owned(),
            "ETREAT".to_owned(),
            "HOPERAT".to_owned(),
        ],
        ..common::local_audit()
    }
}

/// The world: every party, the record, the policy and the directives.
pub(crate) async fn world() -> World {
    let config = config();
    let (db, pool) = common::migrated_pool().await;
    let (sender, drain) = start(audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(replica(&config, &pool, Some(sender)).await);
    let app = router(&config, &svc).await;
    let scim_agent = bootstrap(&svc).await;
    let mut people = BTreeMap::new();
    let root = STAFF.iter().find(|staff| staff.name == ROOT).expect("root");
    people.insert(
        ROOT,
        user(&app, SCIM, ROOT, (root.display, Some(root.role))).await,
    );
    grant_policy_writer(&svc, &people[ROOT].person).await;
    let hospital = provider(&app, "sint-example", &[]).await;
    acts_for(&app, &scim_agent, &hospital).await;
    let mut agents = clients(&app).await;
    for staff in STAFF.iter().filter(|staff| staff.name != ROOT) {
        people.insert(
            staff.name,
            user(&app, SCIM, staff.name, (staff.display, Some(staff.role))).await,
        );
    }
    people.insert(
        "frank",
        Provisioned {
            person: common::shipped_patient(&svc, (PATIENTS, "frank-login"), "Frank Visser").await,
        },
    );
    let mut teams = BTreeMap::new();
    for team in TEAMS {
        let members: Vec<&str> = STAFF
            .iter()
            .filter(|staff| staff.groups.contains(&team))
            .map(|staff| people[staff.name].person.as_str())
            .collect();
        teams.insert(team, group(&app, team, &members).await);
    }
    let region = region(&app, "Regional health network").await;
    let member = provider(&app, "member-clinic", &[&region]).await;
    let outside = provider(&app, "outside-clinic", &[]).await;
    let lab = provider(&app, "lab", &[]).await;
    agents.extend(system_clients(&app, (&member, &outside, &lab)).await);
    let eva = common::shipped_patient(&svc, (PATIENTS, "eva-login"), "Eva Visser").await;
    let ehr = ehr_of(&app, &eva).await;
    let other_ehr = ehr_of(&app, &people["gina"].person).await;
    let mut world = World {
        db,
        _drain: drain,
        pool,
        svc,
        app,
        config,
        people,
        agents,
        teams,
        region,
        eva,
        ehr,
        stays: BTreeMap::new(),
        other_ehr,
        encounter: Doc::default(),
        vitals: Doc::default(),
        mental: Doc::default(),
        hiv: Doc::default(),
        contribution: String::new(),
        policy: String::new(),
        access: String::new(),
    };
    content(&mut world).await;
    represent(&world).await;
    let admitted = day(-2);
    let stays: Vec<(&'static str, &str, Option<&str>)> = TEAMS
        .iter()
        .map(|team| (*team, admitted.as_str(), None))
        .collect();
    world.policy = policy(&world, &hospital, None).await;
    admit(&mut world, &stays).await;
    directives(&mut world, None).await;
    world
}

/// The SCIM User `user_name` of `client`, keyed by its own name, named
/// `display` and holding the role code `role` (#5621, #5625).
pub(crate) async fn user(
    app: &axum::Router,
    client: &str,
    user_name: &str,
    (display, role): (&str, Option<&str>),
) -> Provisioned {
    let body = json!({
        "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User", EXTENSION],
        "userName": user_name,
        "externalId": user_name,
        "name": { "formatted": display },
        EXTENSION: { "loginIdentifier": user_name }
    });
    let mut body = body;
    if let Some(role) = role {
        body["roles"] = json!([{ "value": role }]);
    }
    let (status, created) = scim(app, client, "POST", "/Users", Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{user_name}: {created}");
    Provisioned {
        person: created["id"].as_str().expect("an id").to_owned(),
    }
}

/// The SCIM care-team Group `name` of the hospital's client with `members`
/// (FerroEHR's Group extension, `careTeam`); its id.
pub(crate) async fn group(app: &axum::Router, name: &str, members: &[&str]) -> String {
    let body = json!({
        "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Group", GROUP_EXTENSION],
        "displayName": name,
        "externalId": crate::hospital::world::external_id(name),
        "members": members.iter().map(|id| json!({ "value": id })).collect::<Vec<_>>(),
        GROUP_EXTENSION: { "careTeam": true },
    });
    let (status, created) = scim(app, SCIM, "POST", "/Groups", Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{name}: {created}");
    created["id"].as_str().expect("an id").to_owned()
}

/// The operator grants the hospital's SCIM client, as `ferroehr
/// party-binding grant` does before any person is provisioned (#5620): it
/// provisions the logins of [`LOGIN`], assigns the staff's role codes and
/// keeps the care-team Groups of the hospital; its `AGENT`.
async fn bootstrap(svc: &FerroEhrService) -> String {
    let text = |code: &str, text: &str| GrantElement::Text {
        code: code.to_owned(),
        text: text.to_owned(),
    };
    let mut elements = vec![
        text("binding_issuer", LOGIN),
        text("token_scope", SCIM_SCOPE),
        text("role_terminology", ROLES),
    ];
    let mut roles: Vec<&str> = STAFF.iter().map(|staff| staff.role).collect();
    roles.sort_unstable();
    roles.dedup();
    elements.extend(roles.into_iter().map(|role| text("role", role)));
    svc.grant_client(&ClientGrant {
        issuer: MACHINES.to_owned(),
        client_id: SCIM.to_owned(),
        operation: Operation::ScimProvision,
        elements,
    })
    .await
    .expect("the operator grants the SCIM client");
    let granted = svc
        .grant_client(&ClientGrant {
            issuer: MACHINES.to_owned(),
            client_id: SCIM.to_owned(),
            operation: Operation::WriteCareRelationship,
            elements: vec![GrantElement::Identifier {
                code: "provider".to_owned(),
                issuer: PROVIDERS.to_owned(),
                id: "sint-example".to_owned(),
            }],
        })
        .await
        .expect("the operator grants the SCIM client its care teams");
    match granted {
        Granted::Created { agent, .. }
        | Granted::Added { agent, .. }
        | Granted::Already { agent } => agent.to_string(),
    }
}

/// `root` makes the client `AGENT` `agent` act for the `ORGANISATION`
/// `provider`, so a care-team Group it creates belongs to that provider.
async fn acts_for(app: &axum::Router, agent: &str, provider: &str) {
    let (version, mut body) = read_party(app, "agent", agent).await;
    body["relationships"] = json!([{
        "_type": "PARTY_RELATIONSHIP", "archetype_node_id": "at0040", "name": term("acts_for"),
        "source": party_ref("AGENT", agent),
        "target": party_ref("ORGANISATION", provider)
    }]);
    let answer = update_party(app, ROOT, ("agent", agent, &version), &body).await;
    assert_eq!(answer.status, StatusCode::OK, "acts for: {}", answer.body);
}

/// The operator grants `root`'s `PERSON` the writing of the controller's
/// policy, as `ferroehr party-binding grant` does.
async fn grant_policy_writer(svc: &FerroEhrService, person: &str) {
    svc.grant_person(&PersonGrant {
        person: person.parse().expect("a container"),
        operation: Operation::WriteAccessPolicy,
        elements: Vec::new(),
    })
    .await
    .expect("the operator grants the policy writer");
}

/// The ADT system, granted by `root`; its `AGENT`.
async fn clients(app: &axum::Router) -> BTreeMap<&'static str, String> {
    let adt = client(
        app,
        ROOT,
        ("adt", None),
        &[
            capability("write_care_relationship", &care_writer()),
            capability("access_demographic", &[]),
        ],
    )
    .await;
    BTreeMap::from([("adt", adt)])
}

/// The terms of the ADT system's `write_care_relationship` grant: the
/// hospital's care relationships and memberships, to a target of any kind.
fn care_writer() -> Vec<Value> {
    let provider = json!({ "_type": "DV_IDENTIFIER", "issuer": PROVIDERS, "id": "sint-example" });
    let mut items = vec![named("provider", &provider)];
    items.extend(
        ["PERSON", "ROLE", "GROUP", "ORGANISATION"]
            .into_iter()
            .map(|kind| named("target_kind", &text(kind))),
    );
    items
}

/// The lab system, the regional exchange's clients of a member provider and
/// of a provider outside the region, and the access service; their `AGENT`s.
async fn system_clients(
    app: &axum::Router,
    (member, outside, lab): (&str, &str, &str),
) -> BTreeMap<&'static str, String> {
    let query = capability("query_system_wide", &[]);
    let mut agents = BTreeMap::new();
    for (id, provider, held) in [
        ("hie-member", member, vec![query.clone()]),
        ("hie-outside", outside, vec![query.clone()]),
        (
            "access-service",
            member,
            vec![query.clone(), capability("access_service", &[])],
        ),
    ] {
        agents.insert(id, client(app, ROOT, (id, Some(provider)), &held).await);
    }
    let commits = capability(
        "commit_composition",
        &[
            named("template", &text(LAB_TEMPLATE)),
            named("origin", &term("device")),
            named("device_identifier_issuer", &text(DEVICES)),
            json!({ "_type": "CLUSTER", "archetype_node_id": "at0031", "name": term("facility"),
                    "items": [named("issuer", &text(PROVIDERS)), named("identifier", &text("lab"))] }),
        ],
    );
    agents.insert(
        "lab",
        client(app, ROOT, ("lab", Some(lab)), &[commits, query]).await,
    );
    agents
}

/// `root` creates the EHR whose subject is the `PERSON` `person`; its id.
async fn ehr_of(app: &axum::Router, person: &str) -> String {
    let status = json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": text("EHR Status"),
        "subject": { "_type": "PARTY_SELF", "external_ref": party_ref("PERSON", person) },
        "is_queryable": true,
        "is_modifiable": true
    });
    let answer = call(
        app,
        ROOT,
        "POST",
        &format!("{BASE}/ehr"),
        None,
        Some(&status),
    )
    .await;
    assert_eq!(answer.status, StatusCode::CREATED, "EHR: {}", answer.body);
    answer.json()["ehr_id"]["value"]
        .as_str()
        .expect("an ehr_id")
        .to_owned()
}

/// A templateless COMPOSITION rooted at `archetype`, composed by `composer`.
pub(crate) fn composition(archetype: &str, name: &str, composer: &str) -> Value {
    json!({
        "_type": "COMPOSITION",
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0" },
        "name": text(name),
        "language": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
            "code_string": "nl" },
        "territory": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" },
            "code_string": "NL" },
        "category": coded_in("openehr", "433"),
        "composer": { "_type": "PARTY_IDENTIFIED", "name": composer }
    })
}

/// The lab analyser's result: the IPS composition of [`LAB_TEMPLATE`],
/// composed by the device, at the lab.
pub(crate) fn lab_result() -> Value {
    let mut result = common::ips_canonical_composition();
    if let Some(object) = result.as_object_mut() {
        object.remove("uid");
    }
    result["composer"] = json!({ "_type": "PARTY_IDENTIFIED", "name": "Lab analyser",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": DEVICES, "id": "analyser-1" }] });
    result["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "analyser-1" } });
    result["context"]["health_care_facility"] = json!({ "_type": "PARTY_IDENTIFIED",
        "name": "Lab",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": PROVIDERS, "id": "lab" }] });
    result
}

/// Commits `body` into the world's EHR as `caller`; the document and the
/// answer's headers.
pub(crate) async fn commit(world: &World, caller: &str, body: &Value) -> Doc {
    let answer = call(
        &world.app,
        caller,
        "POST",
        &format!("{BASE}/ehr/{}/composition", world.ehr),
        Some("TREAT"),
        Some(body),
    )
    .await;
    assert_eq!(
        answer.status,
        StatusCode::CREATED,
        "{caller} commits: {}",
        answer.body
    );
    let version = answer.etag();
    Doc {
        vo: crate::hospital::world::vo_of(&version),
        version,
    }
}

/// The record: the cardiology encounter, the vital signs, the mental-health
/// note and the lab's HIV result, each committed by its author before the
/// policy holds them to a care relationship.
async fn content(world: &mut World) {
    let (status, _, body) = crate::hospital::world::served(
        &world.app,
        common::req("POST", format!("{BASE}/definition/template/adl1.4"))
            .auth(crate::hospital::world::credential(ROOT))
            .header(http::header::CONTENT_TYPE, "application/xml")
            .body(common::ips_opt_xml())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "the lab's template: {body}");
    world.encounter = commit(
        world,
        "jansen",
        &composition(ENCOUNTER, "Cardiology encounter", "Dr. Anna Jansen"),
    )
    .await;
    world.vitals = commit(
        world,
        "devries",
        &composition(VITALS, "Vital signs", "Bram de Vries"),
    )
    .await;
    world.mental = commit(
        world,
        "smit",
        &composition(MENTAL_HEALTH, "Mental health note", "Dr. Carla Smit"),
    )
    .await;
    world.hiv = commit(world, "client:lab", &lab_result()).await;
    let answer = call(
        &world.app,
        ROOT,
        "GET",
        &format!(
            "{BASE}/ehr/{}/versioned_composition/{}/version/{}",
            world.ehr, world.vitals.vo, world.vitals.version
        ),
        None,
        None,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    answer.json()["contribution"]["id"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("a contribution: {}", answer.body))
        .clone_into(&mut world.contribution);
    let folder = json!({
        "_type": "FOLDER", "name": text("Eva's folders"),
        "archetype_node_id": "openEHR-EHR-FOLDER.directory.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.directory.v1" },
            "rm_version": "1.1.0" }
    });
    let answer = call(
        &world.app,
        ROOT,
        "POST",
        &format!("{BASE}/ehr/{}/directory", world.ehr),
        None,
        Some(&folder),
    )
    .await;
    assert_eq!(
        answer.status,
        StatusCode::CREATED,
        "directory: {}",
        answer.body
    );
    let answer = call(
        &world.app,
        ROOT,
        "PUT",
        &format!(
            "{BASE}/ehr/{}/composition/{}/tags",
            world.ehr, world.vitals.vo
        ),
        None,
        Some(&json!([{ "key": "ward", "value": "3" }])),
    )
    .await;
    assert!(
        answer.status.is_success(),
        "tags: {} {}",
        answer.status,
        answer.body
    );
}

/// `root` records Frank's representation of Eva: a `PARTY_RELATIONSHIP` of
/// its own of the default representation archetype, on the basis
/// `HL7_RoleCode::RESPRSN` for the hospital (draft access control package,
/// "A representation is").
async fn represent(world: &World) {
    let frank = &world.people["frank"].person;
    let archetype = ferroehr::party_binding::shipped::REPRESENTATION;
    let named = |code: &str| coded_in(ferroehr::party_binding::policy_mark::TERMINOLOGY, code);
    let representation = json!({
        "_type": "PARTY_RELATIONSHIP",
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0" },
        "name": named("represents"),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "name": text("Details"),
            "items": [
                { "_type": "ELEMENT", "archetype_node_id": "id3", "name": named("basis"),
                  "value": coded_in("HL7_RoleCode", "RESPRSN") },
                { "_type": "ELEMENT", "archetype_node_id": "id5", "name": named("provider"),
                  "value": { "_type": "DV_IDENTIFIER", "issuer": PROVIDERS,
                             "id": "sint-example", "type": "ORGANISATION" } }] },
        "source": party_ref("PERSON", frank),
        "target": party_ref("PERSON", &world.eva)
    });
    let uri = format!("{EXT}/demographic/party_relationship");
    let answer = call(&world.app, ROOT, "POST", &uri, None, Some(&representation)).await;
    assert_eq!(
        answer.status,
        StatusCode::CREATED,
        "representation: {}",
        answer.body
    );
}

/// The controller's policy of `controller`, written by `root` over
/// `preceding` (`None` creates it): a care relationship with a 14-day grace
/// and a purpose required, the mental-health note very restricted, the lab's
/// results restricted, and the professional who accessed withheld from the
/// patient's view of her log under a national provision of EHDS Art. 9(3);
/// its version.
pub(crate) async fn policy(world: &World, controller: &str, preceding: Option<&str>) -> String {
    let app = &world.app;
    let archetype = ferroehr::access_policy::ARCHETYPE;
    let classification = |name: &str, scope: Value, code: &str| {
        json!({ "_type": "ACCESS_CLASSIFICATION", "name": text(name),
                "archetype_node_id": "at0002",
                "data": scope,
                "sensitivities": [coded_in(CONFIDENTIALITY, code)] })
    };
    let body = json!({
        "_type": "ACCESS_POLICY",
        "name": text("Sint Example access policy"),
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0" },
        "controller": party_ref("ORGANISATION", controller),
        "classifications": [
            classification("Mental health", json!({ "_type": "ACCESS_DATA_SCOPE",
                "archetypes": [{ "_type": "ARCHETYPE_ID", "value": MENTAL_HEALTH }] }), "V"),
            classification("Lab results", json!({ "_type": "ACCESS_DATA_SCOPE",
                "templates": [LAB_TEMPLATE] }), "R"),
        ],
        "rules": rules(world),
        "justifications": [{ "_type": "ACCESS_JUSTIFICATION", "emergency": true,
            "purposes": purposes_of(&["ETREAT"]),
            "applies_to": role_scope("emergency-physician") }],
        "care_relationship_required": true,
        "relationship_grace": { "_type": "DV_DURATION", "value": "P14D" },
        "relationship_validity": [{ "_type": "ACCESS_RELATIONSHIP_VALIDITY",
            "default_period": { "_type": "DV_DURATION", "value": "P30D" },
            "max_period": { "_type": "DV_DURATION", "value": "P180D" } }],
        "purpose_required": true,
        "log_restrictions": [{ "_type": "ACCESS_LOG_RESTRICTION",
            "name": text("Professionals withheld"),
            "archetype_node_id": "id11",
            "accessor_kinds": [term("person")],
            "withheld": [
                coded_in(openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_ACCESS, "accessor_party"),
                coded_in(openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_ACCESS, "accessor_provider")
            ],
            "legal_grounds": [coded_in("urn:sint-example:national-law", "art-9-3")] }]
    });
    let mut req = common::req("PUT", format!("{EXT}/admin/access_policy"))
        .auth(crate::hospital::world::credential(ROOT))
        .json(body.to_string());
    req = match preceding {
        Some(version) => req.if_match(format!("\"{version}\"")),
        None => req.header(http::header::IF_NONE_MATCH, "*"),
    };
    let (status, headers, answer) = crate::hospital::world::served(app, req.build()).await;
    assert!(
        status == StatusCode::CREATED || status == StatusCode::OK,
        "the policy: {status} {answer}"
    );
    common::etag_uid(&headers)
}

/// An actor scope naming the role code `role` of [`ROLES`].
fn role_scope(role: &str) -> Value {
    json!([{ "_type": "ACCESS_ACTOR_SCOPE", "role": coded_in(ROLES, role) }])
}

/// The purpose-of-use codes `codes`.
fn purposes_of(codes: &[&str]) -> Value {
    codes
        .iter()
        .map(|code| coded_in(crate::hospital::world::PURPOSE_OF_USE, code))
        .collect()
}

/// The controller's rules (#5621, #5737): a professional reaches the record
/// only under a role of the staff table declaring a purpose that role may
/// declare, a deny with one permit exception per role; each role's
/// sensitivity clearances; the nurse's ban on writing the diagnosis summary
/// under the national rule of EHDS Art. 11(3); and the system clients and
/// access services of the hospital's clients for treatment alone.
fn rules(world: &World) -> Value {
    let rule = |effect: &str, extra: &Value| directive("controller_rule", effect, extra);
    let kinds = |kinds: &[&str]| -> Value {
        kinds
            .iter()
            .map(|kind| json!({ "_type": "ACCESS_ACTOR_SCOPE", "caller_kind": term(kind) }))
            .collect()
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut exceptions = Vec::new();
    let mut rules = Vec::new();
    for staff in STAFF {
        if seen.contains(&staff.role) {
            continue;
        }
        seen.push(staff.role);
        exceptions.push(rule(
            "permit",
            &json!({ "applies_to": role_scope(staff.role), "purposes": purposes_of(staff.purposes) }),
        ));
        if !staff.clearances.is_empty() {
            let cleared: Vec<Value> = staff
                .clearances
                .iter()
                .map(|code| coded_in(CONFIDENTIALITY, code))
                .collect();
            rules.push(rule(
                "permit",
                &json!({ "applies_to": role_scope(staff.role),
                         "data": [{ "_type": "ACCESS_DATA_SCOPE", "sensitivities": cleared }] }),
            ));
        }
    }
    rules.insert(
        0,
        rule(
            "deny",
            &json!({ "applies_to": kinds(&["professional"]), "exceptions": exceptions }),
        ),
    );
    rules.push(rule(
        "deny",
        &json!({
            "applies_to": role_scope("nurse"),
            "operations": [term("write")],
            "data": [{ "_type": "ACCESS_DATA_SCOPE", "templates": [LAB_TEMPLATE] }],
            "legal_grounds": [coded_in("urn:sint-example:national-law", "art-11-3")]
        }),
    ));
    let agents: Vec<Value> = ["hie-member", "hie-outside", "access-service", "lab"]
        .iter()
        .map(|agent| {
            rule(
                "permit",
                &json!({ "applies_to": naming("AGENT", &world.agents[agent]),
                         "purposes": purposes_of(&["TREAT"]) }),
            )
        })
        .collect();
    rules.push(rule(
        "deny",
        &json!({ "applies_to": kinds(&["system", "access_service"]), "exceptions": agents }),
    ));
    Value::Array(rules)
}

/// A directive of `kind` and `effect` with `extra` members.
pub(crate) fn directive(kind: &str, effect: &str, extra: &Value) -> Value {
    let mut d = json!({
        "_type": "ACCESS_DIRECTIVE",
        "name": text(kind),
        "archetype_node_id": "at0001",
        "kind": term(kind),
        "effect": term(effect),
        "emergency_override": false
    });
    if let (Some(d), Some(extra)) = (d.as_object_mut(), extra.as_object()) {
        d.extend(extra.clone());
    }
    d
}

/// An actor scope naming the party of `kind` `id`.
pub(crate) fn naming(kind: &str, id: &str) -> Value {
    json!([{ "_type": "ACCESS_ACTOR_SCOPE", "party": party_ref(kind, id) }])
}

/// A `DV_INTERVAL<DV_DATE_TIME>` from `from` days to `until` days from now.
pub(crate) fn validity(from: i64, until: i64) -> Value {
    let at = |days: i64| {
        jiff::Timestamp::now()
            .checked_add(jiff::SignedDuration::from_hours(days * 24))
            .expect("an instant")
            .to_string()
    };
    json!({ "_type": "DV_INTERVAL",
        "lower": { "_type": "DV_DATE_TIME", "value": at(from) },
        "upper": { "_type": "DV_DATE_TIME", "value": at(until) },
        "lower_unbounded": false, "upper_unbounded": false,
        "lower_included": true, "upper_included": true })
}

/// Eva's directives: the restriction against Gina, the mental-health
/// restriction with Dr. Smit's exception, the regional consent valid over
/// `consent` days (a year from yesterday by default), Frank's delegation, and
/// `extra` directives.
pub(crate) fn eva_directives(world: &World, consent: Option<(i64, i64)>, extra: &[Value]) -> Value {
    eva_settings(world, consent, true, extra)
}

/// Eva's directives once she lifted her restriction against Gina, which binds
/// every system caller's reads (#7365): the rest of [`eva_directives`].
pub(crate) fn eva_lifted_directives(world: &World, consent: Option<(i64, i64)>) -> Value {
    eva_settings(world, consent, false, &[])
}

/// Eva's settings, with the restriction against Gina when `gina` is set.
fn eva_settings(world: &World, consent: Option<(i64, i64)>, gina: bool, extra: &[Value]) -> Value {
    let (from, until) = consent.unwrap_or((-1, 365));
    let mut directives: Vec<Value> = gina
        .then(|| {
            directive(
                "restriction",
                "deny",
                &json!({ "applies_to": naming("PERSON", &world.people["gina"].person) }),
            )
        })
        .into_iter()
        .collect();
    directives.extend([
        directive(
            "restriction",
            "deny",
            &json!({
                "emergency_override": true,
                "data": [{ "_type": "ACCESS_DATA_SCOPE",
                    "archetypes": [{ "_type": "ARCHETYPE_ID", "value": MENTAL_HEALTH }] }],
                "exceptions": [directive("consent", "permit",
                    &json!({ "applies_to": naming("PERSON", &world.people["smit"].person) }))]
            }),
        ),
        directive(
            "consent",
            "permit",
            &json!({
                "applies_to": naming("GROUP", &world.region),
                "purposes": [coded_in(crate::hospital::world::PURPOSE_OF_USE, "TREAT")],
                "time_validity": validity(from, until)
            }),
        ),
        directive(
            "delegation",
            "permit",
            &json!({ "applies_to": naming("PERSON", &world.people["frank"].person) }),
        ),
    ]);
    directives.extend_from_slice(extra);
    json!({
        "_type": "ACCESS_DIRECTIVE_SETTINGS",
        "default_access": term("restricted"),
        "directives": directives
    })
}

/// Eva commits `settings` as the next `EHR_ACCESS` version of her EHR
/// through an ITS-REST CONTRIBUTION, as its subject (#5636); the answer.
pub(crate) async fn commit_settings(
    world: &World,
    settings: &Value,
) -> crate::hospital::world::Answer {
    let preceding = current_access(world).await;
    let committer = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": PATIENTS, "id": "eva-login" }] });
    let contribution = json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": { "_type": "AUDIT_DETAILS", "system_id": "ferroehr",
                "change_type": coded_in("openehr", "251"), "committer": committer },
            "lifecycle_state": coded_in("openehr", "532"),
            "preceding_version_uid": { "_type": "OBJECT_VERSION_ID", "value": preceding },
            "data": {
                "_type": "EHR_ACCESS",
                "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
                "archetype_details": { "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID",
                                      "value": "openEHR-EHR-EHR_ACCESS.generic.v1" },
                    "rm_version": "1.2.0" },
                "name": text("EHR Access"),
                "settings": settings
            }
        }],
        "audit": { "_type": "AUDIT_DETAILS", "system_id": "ferroehr",
            "change_type": coded_in("openehr", "251"), "committer": committer }
    });
    call(
        &world.app,
        &format!("eva:{}", world.ehr),
        "POST",
        &format!("{BASE}/ehr/{}/contribution", world.ehr),
        None,
        Some(&contribution),
    )
    .await
}

/// Commits Eva's directives with the regional consent over `consent` days,
/// and notes the `EHR_ACCESS` version they are.
pub(crate) async fn directives(world: &mut World, consent: Option<(i64, i64)>) {
    let settings = eva_directives(world, consent, &[]);
    settle(world, &settings).await;
}

/// Commits `settings` as Eva's `EHR_ACCESS` and notes its version.
pub(crate) async fn settle(world: &mut World, settings: &Value) {
    let answer = commit_settings(world, settings).await;
    assert_eq!(
        answer.status,
        StatusCode::CREATED,
        "Eva's directives: {}",
        answer.body
    );
    world.access = current_access(world).await;
}

/// The current version of Eva's `EHR_ACCESS`, as she reads it.
async fn current_access(world: &World) -> String {
    let answer = call(
        &world.app,
        &format!("eva:{}", world.ehr),
        "GET",
        &format!("{EXT}/ehr/{}/ehr_access", world.ehr),
        None,
        None,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "EHR_ACCESS: {}", answer.body);
    answer.etag()
}
