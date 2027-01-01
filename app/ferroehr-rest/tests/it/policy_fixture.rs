// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Policy parties for the wire tests that read a grant (#5439): a
//! deployment's own `AGENT` carrying a client identifier and a `ROLE` whose
//! capability codes an operation of `openehr_access` with its scope
//! elements, committed through the service by an administrator. No openEHR
//! spec gives a capability an authorization meaning: our own design.

use std::sync::Arc;

use ferroehr::ids::VoId;
use ferroehr::party_binding::grants::operation::{GrantCeiling, Operation};
use ferroehr::party_binding::policy_mark::TERMINOLOGY;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::versioning::committer::{CommitterIdentity, with_committer};
use serde_json::{Value, json};

/// The administrator role of these tests.
const ADMIN: &str = "ADMIN";

/// A service over a migrated database holding the policy definitions under
/// an empty party mapping, as the server installs it, honouring every
/// operation.
pub(crate) async fn granting_service() -> (testkit::TestDb, Arc<FerroEhrService>) {
    let (db, pool) = crate::common::migrated_pool().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    (db, Arc::new(granting(svc).await))
}

/// The shipped party mapping, with the professionals of the suites.
pub(crate) fn shipped_mapping() -> ferroehr::party_binding::BindingMapping {
    let config = ferroehr::config::FerroEhrConfig::default();
    let sections = config.authz.party_binding.sections();
    let mapping = sections
        .binding_mapping(&[], ADMIN)
        .expect("the mapping compiles");
    crate::party_binding_http::professionals(mapping)
}

/// `svc` holding the policy definitions under an empty party mapping, as the
/// server installs it, honouring every operation.
pub(crate) async fn granting(svc: FerroEhrService) -> FerroEhrService {
    svc.seed_default_definitions()
        .await
        .expect("the policy definitions are seeded");
    let config = ferroehr::config::FerroEhrConfig::default();
    let sections = config.authz.party_binding.sections();
    svc.with_mapped_party_templates(sections.mapped_templates())
        .with_binding_mapping(shipped_mapping())
        .with_grant_ceiling(GrantCeiling::new(Operation::ALL))
}

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

fn coded(code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": TERMINOLOGY },
                "code_string": code } })
}

fn archetyped(archetype: &str) -> Value {
    json!({ "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0" })
}

fn identities(name: &str) -> Value {
    json!([{ "_type": "PARTY_IDENTITY", "archetype_node_id": "at0001", "name": text("name"),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0002", "name": text("details"),
            "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0003", "name": text("name"),
                        "value": text(name) }] } }])
}

/// A credentials element whose name is the terminology's `code`, holding the
/// `DV_TEXT` `value`.
pub(crate) fn scope(code: &str, value: &str) -> Value {
    json!({ "_type": "ELEMENT", "archetype_node_id": "at0030", "name": coded(code),
            "value": text(value) })
}

/// The scope element `code` whose value is the `DV_IDENTIFIER` `id` of
/// `issuer`, such as a `write_care_relationship` grant's `provider`.
pub(crate) fn identifier(code: &str, (issuer, id): (&str, &str)) -> Value {
    json!({ "_type": "ELEMENT", "archetype_node_id": "at0030", "name": coded(code),
            "value": { "_type": "DV_IDENTIFIER", "issuer": issuer, "id": id } })
}

/// The `write_care_relationship` grant of the care relationships and
/// memberships of the provider `provider`, to a target of each kind.
pub(crate) fn care_writer(provider: (&str, &str)) -> Value {
    let mut items = vec![identifier("provider", provider)];
    items.extend(
        ["PERSON", "ROLE", "GROUP", "ORGANISATION"]
            .into_iter()
            .map(|kind| scope("target_kind", kind)),
    );
    capability("write_care_relationship", &items)
}

/// A capability granting `operation`, with the further credentials `items`.
pub(crate) fn capability(operation: &str, items: &[Value]) -> Value {
    let mut all = vec![json!({ "_type": "ELEMENT", "archetype_node_id": "at0021",
                               "name": text("operation"), "value": coded(operation) })];
    all.extend_from_slice(items);
    json!({
        "_type": "CAPABILITY", "archetype_node_id": "at0020", "name": text("grant"),
        "credentials": { "_type": "ITEM_TREE", "archetype_node_id": "at0022", "name": text("terms"),
                         "items": all }
    })
}

/// Runs `fut` as an administrator.
pub(crate) async fn as_admin<F: Future>(fut: F) -> F::Output {
    let caller = CommitterIdentity {
        subject: "admin".to_owned(),
        id_type: "oauth2",
        issuer: Some("https://login.example".to_owned()),
        local_issuer: ferroehr::service::DEFAULT_SYSTEM_ID.into(),
        client: None,
        person: false,
        party: None,
        representative: false,
        bound: None,
        system: false,
        agent: None,
        external: None,
    };
    ferroehr::system_log::access_context::with_roles(
        vec![ADMIN.to_owned()],
        with_committer(Some(caller), Box::pin(fut)),
    )
    .await
}

/// Creates `body` as a party of `kind` on `svc` as an administrator; its
/// container.
pub(crate) async fn create(svc: &FerroEhrService, kind: PartyKind, body: &Value) -> VoId {
    let mut write = WriteRequest::new(
        openehr_its::json::from_canonical_value(body).expect("a canonical party"),
    );
    write.lifecycle_state = Some("532".to_owned());
    let created = as_admin(Box::pin(svc.party_create(kind, write)))
        .await
        .expect("the policy party commits");
    let uid = created.meta.expect("a version").uid;
    VoId(
        uid.split_once("::")
            .map_or(uid.as_str(), |(vo, _)| vo)
            .parse()
            .expect("a container uuid"),
    )
}

/// Commits the `AGENT` of `client_id` at `issuer` and a `ROLE` it performs
/// holding `capabilities` on `svc`; the `AGENT`'s container.
pub(crate) async fn grant(
    svc: &FerroEhrService,
    issuer: &str,
    client_id: &str,
    capabilities: &[Value],
) -> VoId {
    let agent_archetype = "openEHR-DEMOGRAPHIC-AGENT.connected_system.v1";
    let agent = create(
        svc,
        PartyKind::Agent,
        &json!({
            "_type": "AGENT", "archetype_node_id": agent_archetype,
            "archetype_details": archetyped(agent_archetype), "name": text("Connected system"),
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0010",
                "name": text("details"),
                "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0011",
                    "name": { "_type": "DV_CODED_TEXT", "value": "client_id", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" }, "code_string": "client_id" } },
                    "value": { "_type": "DV_IDENTIFIER", "issuer": issuer, "id": client_id,
                               "type": "client_id" } }] },
            "identities": identities(client_id)
        }),
    )
    .await;
    let role_archetype = "openEHR-DEMOGRAPHIC-ROLE.connected_system.v1";
    create(
        svc,
        PartyKind::Role,
        &json!({
            "_type": "ROLE", "archetype_node_id": role_archetype,
            "archetype_details": archetyped(role_archetype), "name": text("Connected system"),
            "identities": identities("connected system"),
            "performer": { "_type": "PARTY_REF", "namespace": "demographic", "type": "AGENT",
                           "id": { "_type": "HIER_OBJECT_ID", "value": agent.to_string() } },
            "capabilities": capabilities
        }),
    )
    .await;
    agent
}
