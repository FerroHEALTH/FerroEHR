// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parties of an EHR Extract are judged as their own routes judge them: an
//! import lands no party its caller could not commit, all of the extract or
//! nothing, and an export writes in no party its caller could not read (RM
//! `ehr_extract` `master09-semantics.adoc` §Creation Semantics,
//! `extract_content_item.adoc` `is_masked`). No openEHR spec governs who writes
//! or reads a party: our own design.

use serde_json::{Value, json};
use uuid::Uuid;

use openehr_rm::prelude::Extract;

use crate::party_binding_source::{
    GROUP_TEMPLATE, LOGIN, PERSON_TEMPLATE, ROLE_TEMPLATE, group, key, mapping, person,
};
use crate::policy_fixtures::{capability, operation_code, scope};
use crate::policy_parties::{as_admin, as_clinician, body, create, plain};
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::party_binding::grants::operation::{GrantCeiling, Operation};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::service::message::import_policy::ImportPolicy;

/// A service whose mapping names the protected and the policy parties.
async fn service() -> (testkit::TestDb, FerroEhrService) {
    let (db, svc) = crate::fixtures::service().await;
    crate::fixtures::open_key_spaces(&db, &[LOGIN]).await;
    let mapping = mapping().with_policy().with_admin_role("ADMIN");
    let svc = svc
        .with_binding_mapping(mapping)
        .with_grant_ceiling(GrantCeiling::new(Operation::ALL));
    (db, svc)
}

/// The version `number` of the object `vo` received from another system.
pub(crate) fn received(vo: Uuid, number: u8, data: &Value) -> Value {
    json!({
        "_type": "ORIGINAL_VERSION",
        "uid": { "_type": "OBJECT_VERSION_ID", "value": format!("{vo}::source.example::{number}") },
        "lifecycle_state": crate::fixtures::change_type("532", "complete"),
        "contribution": { "_type": "OBJECT_REF", "namespace": "local", "type": "CONTRIBUTION",
            "id": { "_type": "HIER_OBJECT_ID", "value": Uuid::now_v7().to_string() } },
        "commit_audit": {
            "_type": "AUDIT_DETAILS", "system_id": "source.example",
            "time_committed": { "_type": "DV_DATE_TIME",
                "value": format!("2026-01-02T{number:02}:00:00Z") },
            "change_type": crate::fixtures::change_type("249", "creation"),
            "committer": { "_type": "PARTY_IDENTIFIED", "name": "Source" }
        },
        "data": data
    })
}

/// The content item of the class `class` holding `versions` of the object `vo`.
pub(crate) fn item(class: &str, vo: Uuid, versions: &[Value]) -> Value {
    json!({
        "_type": "OPENEHR_CONTENT_ITEM",
        "name": { "_type": "DV_TEXT", "value": "item" },
        "archetype_node_id": "OPENEHR_CONTENT_ITEM", "is_primary": true,
        "item": {
            "_type": class, "uid": { "_type": "HIER_OBJECT_ID", "value": vo.to_string() },
            "owner_id": { "_type": "OBJECT_REF", "namespace": "local", "type": "SYSTEM",
                "id": { "_type": "HIER_OBJECT_ID", "value": "source.example" } },
            "time_created": { "_type": "DV_DATE_TIME", "value": "2026-01-02T00:00:00Z" },
            "total_version_count": versions.len(), "extract_version_count": versions.len(),
            "versions": versions
        }
    })
}

/// The item of the party `vo` in the one version `data`.
pub(crate) fn party(vo: Uuid, data: &Value) -> Value {
    item("X_VERSIONED_PARTY", vo, &[received(vo, 1, data)])
}

/// The EXTRACT of a new EHR and `parties`.
pub(crate) fn extract(parties: &[Value]) -> Extract {
    let status = json!({
        "_type": "EHR_STATUS", "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": { "_type": "PARTY_SELF" }, "is_queryable": true, "is_modifiable": true
    });
    let vo = Uuid::now_v7();
    let mut items = vec![item(
        "X_VERSIONED_EHR_STATUS",
        vo,
        &[received(vo, 1, &status)],
    )];
    items.extend_from_slice(parties);
    extract_of(&items)
}

/// The EXTRACT of `items` in one chapter.
pub(crate) fn extract_of(items: &[Value]) -> Extract {
    crate::typed_body::typed(&json!({
        "_type": "EXTRACT", "name": { "_type": "DV_TEXT", "value": "EHR Extract" },
        "archetype_node_id": "EXTRACT",
        "system_id": { "_type": "HIER_OBJECT_ID", "value": "source.example" },
        "time_created": { "_type": "DV_DATE_TIME", "value": "2026-01-02T12:00:00Z" },
        "sequence_nr": 1,
        "chapters": [{ "_type": "EXTRACT_CHAPTER",
            "name": { "_type": "DV_TEXT", "value": "content" },
            "archetype_node_id": "EXTRACT_CHAPTER", "items": items }]
    }))
}

/// Imports `parties` with a new EHR.
async fn imported(svc: &FerroEhrService, parties: &[Value]) -> Result<(), ServiceError> {
    let target = Some(EhrId(Uuid::now_v7()));
    Box::pin(svc.import_ehr(target, extract(parties), &Unscoped))
        .await
        .map(drop)
}

/// The versions of both stores and the capabilities and login keys in force.
pub(crate) async fn stored(db: &testkit::TestDb) -> (i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM clinical.version), (SELECT count(*) FROM party.version), \
                (SELECT count(*) FROM party.binding_capability), \
                (SELECT count(*) FROM party.binding_identifier)",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the stored rows")
}

/// A `PERSON` of no mapped template, which anyone writes.
pub(crate) fn anyone() -> Value {
    plain(
        "PERSON",
        "openEHR-DEMOGRAPHIC-PERSON.person.v0",
        "J. Jansen",
    )
}

/// A `PERSON` declaring that it is the subject of the records of a pseudonym.
fn claiming_a_record() -> Value {
    let mut body = anyone();
    body["details"] = json!({ "_type": "ITEM_TREE", "archetype_node_id": "at0009",
        "name": { "_type": "DV_TEXT", "value": "details" },
        "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0010",
            "name": operation_code("record_subject"),
            "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.7.1",
                "id": Uuid::now_v7().to_string(), "type": "PI" } }] });
    body
}

/// A party only an administrator commits is imported by an administrator alone,
/// by either import, and its dry run says so: nothing of the extract is stored
/// for another caller, and what the party grants never takes effect.
#[tokio::test]
async fn an_import_lands_no_party_its_caller_could_not_commit() {
    let (db, svc) = service().await;
    let agent = Uuid::now_v7();
    let grant = capability("import_ehr", &[scope("subject_namespace", "local")]);
    let professional = Uuid::now_v7();
    let cases = [
        (
            "a client's AGENT",
            PartyKind::Agent,
            agent,
            body("agent", &[]),
        ),
        (
            "a ROLE that grants",
            PartyKind::Role,
            Uuid::now_v7(),
            crate::policy_fixtures::role(VoId(agent), &[grant]),
        ),
        (
            "a PERSON with a login key",
            PartyKind::Person,
            professional,
            person(PERSON_TEMPLATE, &[key(&Uuid::now_v7().to_string())]),
        ),
        (
            "the professional ROLE",
            PartyKind::Role,
            Uuid::now_v7(),
            crate::party_binding_source::role(ROLE_TEMPLATE, VoId(professional), None),
        ),
        (
            "a care team",
            PartyKind::Group,
            Uuid::now_v7(),
            group(GROUP_TEMPLATE, "ward-9"),
        ),
        (
            "a PERSON that claims a record",
            PartyKind::Person,
            Uuid::now_v7(),
            claiming_a_record(),
        ),
    ];
    let ehr = crate::fixtures::create_ehr(&svc).await;
    for (what, kind, vo, data) in &cases {
        let before = stored(&db).await;
        let alone = as_clinician(create(&svc, *kind, data)).await;
        assert!(
            matches!(alone, Err(ServiceError::Forbidden(_))),
            "{what} on its own route: {alone:?}"
        );
        let parties = [party(Uuid::now_v7(), &anyone()), party(*vo, data)];
        let refused = as_clinician(imported(&svc, &parties)).await;
        assert!(
            matches!(refused, Err(ServiceError::Forbidden(_))),
            "{what}: {refused:?}"
        );
        let mut into = extract(&parties);
        if let Some(chapters) = &mut into.chapters {
            // The EHR has its EHR_STATUS already.
            let mut value = openehr_its::json::to_canonical_value(&chapters[0]);
            value["items"].as_array_mut().expect("items").remove(0);
            chapters[0] = crate::typed_body::typed(&value);
        }
        let refused = as_clinician(Box::pin(svc.import_ehr_extract(ehr, into, &Unscoped))).await;
        assert!(
            matches!(refused, Err(ServiceError::Forbidden(_))),
            "{what} into an EHR: {refused:?}"
        );
        let checked = as_clinician(Box::pin(svc.check_import(
            Some(EhrId(Uuid::now_v7())),
            extract(&parties),
            &Unscoped,
        )))
        .await;
        assert!(
            matches!(checked, Err(ServiceError::Forbidden(_))),
            "{what} in the dry run: {checked:?}"
        );
        assert_eq!(stored(&db).await, before, "{what}: nothing is stored");
        as_admin(imported(&svc, &parties))
            .await
            .unwrap_or_else(|error| panic!("an administrator imports {what}: {error:?}"));
        as_clinician(imported(&svc, &parties))
            .await
            .unwrap_or_else(|error| panic!("{what} is held, so nothing is written: {error:?}"));
    }
}

/// Every version of a received party is judged, not the last one alone, and the
/// versions of one party are of one kind.
#[tokio::test]
async fn an_import_judges_every_version_of_a_party() {
    let (db, svc) = service().await;
    let before = stored(&db).await;
    let vo = Uuid::now_v7();
    let versions = [
        received(vo, 1, &body("agent", &[])),
        received(
            vo,
            2,
            &plain("AGENT", "openEHR-DEMOGRAPHIC-AGENT.device.v0", "A device"),
        ),
    ];
    let earlier = item("X_VERSIONED_PARTY", vo, &versions);
    let refused = as_clinician(imported(&svc, &[earlier])).await;
    assert!(
        matches!(refused, Err(ServiceError::Forbidden(_))),
        "an earlier version: {refused:?}"
    );
    let grant = capability("import_ehr", &[scope("subject_namespace", "local")]);
    let mixed = [
        party(vo, &anyone()),
        party(vo, &crate::policy_fixtures::role(VoId(vo), &[grant])),
    ];
    for as_whom in ["anyone", "an administrator"] {
        let import = imported(&svc, &mixed);
        let refused = if as_whom == "anyone" {
            as_clinician(import).await
        } else {
            as_admin(import).await
        };
        assert!(
            matches!(refused, Err(ServiceError::BadRequest(_))),
            "two kinds by {as_whom}: {refused:?}"
        );
    }
    assert_eq!(stored(&db).await, before, "nothing is stored");
}

/// A new EHR whose content refers to `party`, its subject.
async fn naming(svc: &FerroEhrService, party: VoId) -> EhrId {
    let named = SubjectRef {
        id: party.to_string(),
        namespace: "demographic".to_owned(),
        r#type: "PERSON".to_owned(),
    };
    crate::fixtures::create_ehr_subject(svc, &named).await
}

/// The items of the demographics chapter of the export of `ehr`.
async fn exported(svc: &FerroEhrService, ehr: EhrId) -> Vec<Value> {
    let extract = Box::pin(svc.export_ehr(ehr, &Unscoped))
        .await
        .expect("the export");
    extract["chapters"]
        .as_array()
        .expect("chapters")
        .iter()
        .skip(1)
        .filter_map(|chapter| chapter["items"].as_array())
        .flatten()
        .cloned()
        .collect()
}

/// An export writes a policy party in for an administrator alone, as its own
/// route serves it, and says to any other caller that it was left out, as it says
/// to everybody of a party under a restriction of processing (GDPR Art. 18(2)); a
/// relationship is no party, so none is written in for anybody.
#[tokio::test]
async fn an_export_writes_in_no_party_its_caller_could_not_read() {
    let (db, svc) = service().await;
    let (agent, _) = as_admin(create(&svc, PartyKind::Agent, &body("agent", &[])))
        .await
        .expect("the client's AGENT");
    let (person, _) = as_admin(create(&svc, PartyKind::Person, &anyone()))
        .await
        .expect("a PERSON");
    let relationship = json!({
        "_type": "PARTY_RELATIONSHIP",
        "archetype_node_id": "org.example::openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.friend.v1",
        "name": { "_type": "DV_TEXT", "value": "friend" },
        "source": crate::party_binding_source::party_ref("PERSON", person),
        "target": crate::party_binding_source::party_ref("PERSON", person)
    });
    let relationship = as_admin(Box::pin(crate::fixtures::create_relationship(
        &svc,
        crate::party_binding_source::version(&relationship, "532", None),
    )))
    .await
    .expect("a relationship");

    let (of_agent, of_person) = (naming(&svc, agent).await, naming(&svc, person).await);
    let of_relationship = naming(&svc, relationship).await;
    let masked = as_clinician(exported(&svc, of_agent)).await;
    assert_eq!(masked.len(), 1, "one item for the reference: {masked:?}");
    assert_eq!(masked[0]["is_masked"], json!(true), "{masked:?}");
    assert_eq!(masked[0]["uid"]["value"], json!(agent.to_string()));
    assert!(masked[0].get("item").is_none(), "no content: {masked:?}");
    let whole = as_admin(exported(&svc, of_agent)).await;
    assert_eq!(whole[0]["item"]["_type"], json!("X_VERSIONED_PARTY"));

    let read = as_clinician(exported(&svc, of_person)).await;
    assert_eq!(read[0]["item"]["_type"], json!("X_VERSIONED_PARTY"));
    sqlx::query("UPDATE party.vo_head SET restricted_at = now() WHERE vo_id = $1")
        .bind(person)
        .execute(&db.pool())
        .await
        .expect("the PERSON is restricted");
    for restricted in [
        as_clinician(exported(&svc, of_person)).await,
        as_admin(exported(&svc, of_person)).await,
    ] {
        assert_eq!(restricted[0]["is_masked"], json!(true), "{restricted:?}");
    }
    let none: [Value; 0] = [];
    assert_eq!(as_clinician(exported(&svc, of_relationship)).await, none);
    assert_eq!(as_admin(exported(&svc, of_relationship)).await, none);
}

/// The administrator's role opens no import: an administrator without a grant of the
/// import is refused as anybody is.
#[tokio::test]
async fn an_administrator_without_the_grant_imports_nothing() {
    let (db, svc) = service().await;
    let svc = svc.with_import_policy(ImportPolicy::new(Vec::new()));
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let before = stored(&db).await;
    let parties = [party(Uuid::now_v7(), &anyone())];
    let refused = as_admin(imported(&svc, &parties)).await;
    assert!(
        matches!(refused, Err(ServiceError::Forbidden(_))),
        "a clone: {refused:?}"
    );
    let into = extract_of(&parties);
    let refused = as_admin(Box::pin(svc.import_ehr_extract(ehr, into, &Unscoped))).await;
    assert!(
        matches!(refused, Err(ServiceError::Forbidden(_))),
        "into an EHR: {refused:?}"
    );
    assert_eq!(stored(&db).await, before, "nothing is stored");
}

/// An extract brings back no party that was erased here (GDPR Art. 17): an import, a
/// dry run and an import into an EHR are refused and store nothing. A party that is
/// here is skipped as before. The access log says each time who it was. No openEHR spec
/// governs a physical deletion: our own design.
#[tokio::test]
async fn an_import_brings_no_erased_party_back() {
    let (db, svc) = service().await;
    let (svc, trail) = crate::operator_acts::recording(svc, &db.pool()).await;
    let (gone, here) = (Uuid::now_v7(), Uuid::now_v7());
    let parties = [party(gone, &anyone()), party(here, &anyone())];
    imported(&svc, &parties).await.expect("the first import");
    svc.physical_party_delete(VoId(gone)).await.expect("erased");
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let before = stored(&db).await;

    let clone = Some(EhrId(Uuid::now_v7()));
    let checked = Box::pin(svc.check_import(clone, extract(&parties), &Unscoped))
        .await
        .expect("the dry run answers");
    let clone = imported(&svc, &parties).await;
    let into = extract_of(&parties);
    let into = Box::pin(svc.import_ehr_extract(ehr, into, &Unscoped)).await;
    assert_eq!(
        stored(&db).await,
        before,
        "nothing is stored: {clone:?}, {into:?}"
    );
    for refused in [checked.refusal, clone.err(), into.err()] {
        assert!(
            matches!(&refused, Some(ServiceError::Conflict(_))),
            "{refused:?}"
        );
        let refused = refused.expect("a refusal");
        let message = refused.message();
        assert!(message.contains(&gone.to_string()), "{message}");
        assert!(!message.contains(&here.to_string()), "{message}");
    }
    imported(&svc, &parties[1..])
        .await
        .expect("without the erased one");
    crate::operator_acts::drained(svc, trail).await;
    let noted: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT resource_id, count(*) FROM audit.access_trail \
          WHERE resource_id LIKE 'erased-party-id:%' GROUP BY resource_id",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the access records");
    assert_eq!(noted, [(Some(format!("erased-party-id:{gone}")), 3)]);
}
