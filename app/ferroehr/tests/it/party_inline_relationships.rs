// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party update holding coded relationships in `PARTY.relationships`
//! (#7191): RM demographic `master02-demographic_package.adoc` §Party
//! Relationships places every relationship in its source party, and the
//! draft access control package (The Relationship Store) stores a care
//! relationship, a representation and a kinship one by one. Each is
//! committed as its own versioned `PARTY_RELATIONSHIP` in the party's
//! CONTRIBUTION, judged as one written on its own resource; a relationship
//! the party names by the `uid` of its head is updated, an older `uid` is
//! refused, an unchanged one commits nothing and one the party leaves out is
//! kept. Our own design over that package.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::care_writer_scope::{
    care_of, coded, forbidden, party_ref, person, relate, replica, update_person, ward,
};
use crate::policy_fixtures::{CARE_PROVIDER, care_provider, care_writer, create, granted};
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::party_binding::policy_mark::TERMINOLOGY;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;

/// The relationship containers the store holds, in order.
async fn containers(pool: &sqlx::PgPool) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT DISTINCT vo_id FROM party.version WHERE kind = 'PARTY_RELATIONSHIP' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("the containers read")
}

/// The number of versions of `vo`, and the body of the last one.
async fn versions(pool: &sqlx::PgPool, vo: Uuid) -> (i64, Value) {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM party.version WHERE vo_id = $1")
        .bind(vo)
        .fetch_one(pool)
        .await
        .expect("the versions count");
    let body: Option<String> = sqlx::query_scalar(
        "SELECT body::text FROM party.version WHERE vo_id = $1 \
         ORDER BY sys_version DESC LIMIT 1",
    )
    .bind(vo)
    .fetch_one(pool)
    .await
    .expect("the last version reads");
    let body = body.map_or(Value::Null, |text| {
        serde_json::from_str(&text).expect("a JSON body")
    });
    (count, body)
}

/// The `OBJECT_VERSION_ID` of the head of the relationship `vo`.
async fn head(svc: &FerroEhrService, vo: Uuid) -> String {
    svc.party_relationship_latest_meta(VoId(vo))
        .await
        .expect("the head reads")
        .expect("a head")
        .uid
}

/// A kinship of its own from the `PERSON` `source` to the `PERSON` `target`.
fn kinship(source: VoId, target: VoId) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.kinship.v0";
    json!({
        "_type": "PARTY_RELATIONSHIP",
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } },
        "name": coded(TERMINOLOGY, "related_to"),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "details" },
            "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0002",
                        "name": coded(TERMINOLOGY, "kinship"),
                        "value": coded("openehr", "254") }] },
        "source": party_ref("PERSON", source),
        "target": party_ref("PERSON", target)
    })
}

/// `body` holding `relationships`.
fn holding(mut body: Value, relationships: &[Value]) -> Value {
    body["relationships"] = json!(relationships);
    body
}

/// The ADT system's client and its `AGENT`, a ward of the care provider, and
/// a patient with the version uid of its `PERSON`.
async fn ward_and_patient(svc: &FerroEhrService) -> ((&'static str, VoId), VoId, (VoId, String)) {
    let (adt, _) = granted(svc, "adt", &[care_writer()]).await;
    care_provider(svc, CARE_PROVIDER).await;
    let (team, _) = create(svc, PartyKind::Group, &ward("Cardiology"))
        .await
        .expect("the GROUP commits");
    let patient = create(svc, PartyKind::Person, &person("Mr E"))
        .await
        .expect("the patient commits");
    (("adt", adt), team, patient)
}

#[tokio::test]
async fn a_care_relationship_held_in_a_person_is_stored_on_its_own() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (adt, team, (patient, uid)) = ward_and_patient(&svc).await;
    let body = holding(person("Mr E"), &[care_of(patient, team)]);
    update_person(&svc, Some(adt), (patient, &uid), &body)
        .await
        .expect("the ADT system writes the care relationship in the PERSON");
    let held = containers(&db.pool()).await;
    assert_eq!(held.len(), 1, "one relationship of its own: {held:?}");
    let (_, stored) = versions(&db.pool(), patient.0).await;
    assert!(
        stored.get("relationships").is_none(),
        "the PERSON version holds none: {stored}"
    );
    svc.grants().refresh().await.expect("the copy reads");
    let cared = svc
        .grants()
        .under_care_of(patient.0)
        .await
        .expect("the care reads");
    assert_eq!(cared.len(), 1, "the same ground as its own resource");
    assert_eq!(
        cared[0].writer(),
        Some(adt.1.0),
        "the fact names its writer"
    );
}

#[tokio::test]
async fn a_writer_refused_on_the_relationship_resource_is_refused_in_the_party() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (_, team, (patient, uid)) = ward_and_patient(&svc).await;
    let (bare, _) = granted(
        &svc,
        "bare-adt",
        &[crate::policy_fixtures::capability(
            "write_care_relationship",
            &[],
        )],
    )
    .await;
    let body = holding(person("Mr E"), &[care_of(patient, team)]);
    forbidden(
        update_person(&svc, Some(("bare-adt", bare)), (patient, &uid), &body).await,
        "a grant naming no provider writes none, in a party as on its resource",
    );
    assert_eq!(containers(&db.pool()).await, Vec::<Uuid>::new());
    assert_eq!(
        versions(&db.pool(), patient.0).await.0,
        1,
        "nothing of the party commits"
    );
}

#[tokio::test]
async fn a_relationship_named_by_its_head_is_updated_and_an_older_one_refused() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (adt, team, (patient, uid)) = ward_and_patient(&svc).await;
    let stay = relate(&svc, adt, &care_of(patient, team))
        .await
        .expect("the ADT system writes the care relationship");
    let first = head(&svc, stay.0).await;
    let mut held = care_of(patient, team);
    held["uid"] = json!({ "_type": "OBJECT_VERSION_ID", "value": first });

    let uid = update_person(
        &svc,
        Some(adt),
        (patient, &uid),
        &holding(person("Mr E"), &[held.clone()]),
    )
    .await
    .expect("a party read put back commits");
    assert_eq!(
        versions(&db.pool(), stay.0).await.0,
        1,
        "an unchanged relationship commits no version"
    );

    let mut moved = held.clone();
    moved["time_validity"]["upper"]["value"] = json!("2027-12-01");
    let uid = update_person(
        &svc,
        Some(adt),
        (patient, &uid),
        &holding(person("Mr E"), &[moved.clone()]),
    )
    .await
    .expect("a changed relationship named by its head commits");
    let (count, stored) = versions(&db.pool(), stay.0).await;
    assert_eq!(count, 2, "a new version of the same relationship");
    assert_eq!(
        stored["time_validity"]["upper"]["value"],
        json!("2027-12-01")
    );
    assert_eq!(containers(&db.pool()).await, vec![stay.0]);

    moved["time_validity"]["upper"]["value"] = json!("2028-01-01");
    match update_person(
        &svc,
        Some(adt),
        (patient, &uid),
        &holding(person("Mr E"), &[moved]),
    )
    .await
    {
        Err(ServiceError::Conflict(refusal)) => assert!(
            refusal.message.starts_with("relationships[0]: ") && refusal.message.contains(&first),
            "the refusal names the relationship: {refusal:?}"
        ),
        other => panic!("a copy older than the head is refused: {other:?}"),
    }

    let mut foreign = care_of(patient, team);
    foreign["uid"] = json!({ "_type": "OBJECT_VERSION_ID",
        "value": format!("{}::ferroehr.local::1", Uuid::now_v7()) });
    match update_person(
        &svc,
        Some(adt),
        (patient, &uid),
        &holding(person("Mr E"), &[foreign]),
    )
    .await
    {
        Err(ServiceError::Unprocessable { violation, .. }) => assert_eq!(
            violation.path(),
            Some("relationships[0]/uid"),
            "{violation:?}"
        ),
        other => panic!("a uid naming no stored relationship is refused: {other:?}"),
    }
}

#[tokio::test]
async fn a_relationship_the_party_leaves_out_is_kept() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (adt, team, (patient, uid)) = ward_and_patient(&svc).await;
    let stay = relate(&svc, adt, &care_of(patient, team))
        .await
        .expect("the ADT system writes the care relationship");
    update_person(&svc, None, (patient, &uid), &person("Mr E. Example"))
        .await
        .expect("the PERSON updates without it");
    let (count, stored) = versions(&db.pool(), stay.0).await;
    assert_eq!(count, 1, "nothing of the relationship commits");
    assert_eq!(
        stored["name"]["defining_code"]["code_string"],
        json!("under_care_of")
    );
    svc.grants().refresh().await.expect("the copy reads");
    assert_eq!(
        svc.grants()
            .under_care_of(patient.0)
            .await
            .expect("the care reads")
            .len(),
        1
    );
}

#[tokio::test]
async fn a_kinship_and_a_representation_held_in_a_person_are_stored_on_their_own() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (mother, _) = create(&svc, PartyKind::Person, &person("Mrs M"))
        .await
        .expect("the mother commits");
    let (child, uid) = create(&svc, PartyKind::Person, &person("C"))
        .await
        .expect("the child commits");
    let guardian = crate::party_binding_source::representation(
        crate::party_binding_source::REPRESENTATION,
        (child, mother),
        "GUARD",
        None,
    );
    let body = holding(person("C"), &[kinship(child, mother), guardian]);
    update_person(&svc, None, (child, &uid), &body)
        .await
        .expect("an administrator writes both in the PERSON");
    let held = containers(&db.pool()).await;
    assert_eq!(held.len(), 2, "two relationships of their own: {held:?}");
    let mut codes = Vec::new();
    for container in held {
        let (_, stored) = versions(&db.pool(), container).await;
        assert_eq!(stored["source"]["id"]["value"], json!(child.to_string()));
        codes.push(stored["name"]["defining_code"]["code_string"].clone());
    }
    codes.sort_by_key(ToString::to_string);
    assert_eq!(codes, vec![json!("related_to"), json!("represents")]);
    let (_, stored) = versions(&db.pool(), child.0).await;
    assert!(stored.get("relationships").is_none(), "{stored}");
}

/// A service read of a party shows the relationships stored on their own
/// whose source it is, beside its own version, as a REST read does (#7252):
/// a kinship, which any caller reading the party may see.
#[tokio::test]
async fn a_service_party_read_shows_the_relationships_whose_source_it_is() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (adt, _, (patient, _)) = ward_and_patient(&svc).await;
    let (sibling, _) = create(&svc, PartyKind::Person, &person("Ms E"))
        .await
        .expect("the sibling commits");
    relate(&svc, adt, &kinship(patient, sibling))
        .await
        .expect("the kinship commits");
    let (read, shown) = crate::policy_fixtures::as_admin(async {
        Box::pin(svc.party_get(
            PartyKind::Person,
            crate::fixtures::at(patient.to_string()),
            None,
        ))
        .await
    })
    .await
    .expect("the PERSON reads");
    assert!(read.meta.is_some(), "the version reads");
    assert_eq!(shown.bodies.len(), 1, "{:?}", shown.bodies);
    assert_eq!(
        shown.bodies[0]["source"]["id"]["value"],
        json!(patient.to_string())
    );
}
