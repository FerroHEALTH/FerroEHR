// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who a patient is, by `[pix] demographics` (#8337): the name, the date
//! of birth and the sex the feed announces are written where the `PERSON` holds
//! none, the sex as the code its template binds to the one stated (#8369), and not at all without the setting. PMIR 1.6.0 §2:3.93.4.1.3 leaves the
//! Consumer's handling to its capabilities: the rules are our own design.

use ferroehr::config::binding::person::PatientSection;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use fhir_types::codec::{Json as _, Object, Path};
use ihe_iti::pmir::server::notification::Notice;
use serde_json::{Value, json};
use stub_server::MockServer;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, PATIENT, identifier, patient};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{Patient, consumer, versions};
use crate::pmir_read_back::{check, held, read_all};
use crate::pmir_refusals::receive;
use crate::pmir_subscription::{created, subscription};
use crate::policy_fixtures::create;

/// The shipped template's places.
fn places() -> PatientSection {
    PatientSection {
        template_id: PATIENT.to_owned(),
        identifier: "/details[id2]/items[id3]".to_owned(),
        record_subject: Some("/details[id2]/items[id36]".to_owned()),
        name: Some("/identities[id6]/details[id7]/items[id8]".to_owned()),
        birth_date: Some("/details[id2]/items[id4]".to_owned()),
        sex: Some("/details[id2]/items[id5]".to_owned()),
        ..PatientSection::default()
    }
}

/// The Registry's `Patient` of `who`, with the national identifier `national`
/// and the members `more`.
fn stated(who: &Patient, national: &str, more: &Value) -> Value {
    let mut body = json!({ "resourceType": "Patient", "id": who.pix, "active": true,
        "identifier": [{ "system": NATIONAL, "value": national },
                       { "system": CLINICAL, "value": who.pseudonym }] });
    if let (Some(body), Some(more)) = (body.as_object_mut(), more.as_object()) {
        body.extend(more.clone());
    }
    body
}

fn ada() -> Value {
    json!({ "name": [{ "use": "official", "given": ["Ada"], "family": "Voorbeeld" }],
        "birthDate": "1971-03-04", "gender": "female",
        "address": [{ "city": "Nergens" }], "telecom": [{ "system": "phone", "value": "000" }] })
}

/// A message of the feed that states `patient`.
async fn announce(svc: &FerroEhrService, message: &str, patient: &Value) {
    let object: Object = serde_json::from_str(&patient.to_string()).expect("an object");
    let patient = fhir_types::r4::patient::Patient::from_json(&object, &mut Path::root("Patient"))
        .expect("a FHIR Patient");
    receive(svc, message, &[Notice::Updated(Box::new(patient))]).await;
    applied(svc).await;
}

/// The stored body of the one `PERSON`.
async fn person(db: &testkit::TestDb) -> Value {
    let body: String = sqlx::query_scalar(
        "SELECT v.body::text FROM party.vo_head h JOIN party.version v \
           ON v.tier = h.tier AND v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.kind = 'PERSON' AND EXISTS (SELECT 1 FROM party.binding_record_subject s \
           WHERE s.holder_id = h.vo_id)",
    )
    .fetch_one(&db.pool())
    .await
    .expect("one PERSON declares a pseudonym");
    serde_json::from_str(&body).expect("the body is JSON")
}

/// The name, the date of birth and the code of the sex `body` holds.
fn card(body: &Value) -> [Option<String>; 3] {
    let element = |items: Option<&Value>, node: &str, value: &str| {
        items?
            .as_array()?
            .iter()
            .find(|item| item["archetype_node_id"] == node)?
            .pointer(value)?
            .as_str()
            .map(str::to_owned)
    };
    let details = body.pointer("/details/items");
    [
        element(
            body.pointer("/identities/0/details/items"),
            "id8",
            "/value/value",
        ),
        element(details, "id4", "/value/value"),
        element(details, "id5", "/value/defining_code/code_string"),
    ]
}

/// `name` and `birth_date`, and the shipped template's code for `female`.
fn told(name: &str, birth_date: &str) -> [Option<String>; 3] {
    [name, birth_date, "at11"].map(|value| Some(value.to_owned()))
}

#[tokio::test]
async fn by_default_the_store_never_learns_who_the_patient_is() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    announce(&svc, "first", &stated(&a, "NAT-A", &ada())).await;
    assert_eq!(card(&person(&db).await), [None, None, None]);
}

#[tokio::test]
async fn the_setting_writes_the_three_and_nothing_else_and_changes_none_later() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await.with_pmir_demographics(&places());
    let a = Patient::registered(&svc).await;
    announce(&svc, "first", &stated(&a, "NAT-A", &ada())).await;
    let held = person(&db).await;
    assert_eq!(card(&held), told("Ada Voorbeeld", "1971-03-04"));
    let text = held.to_string();
    for value in ["Nergens", "000\""] {
        assert!(!text.contains(value), "only the three are taken over");
    }

    let other =
        json!({ "name": [{ "text": "Ada Anders" }], "birthDate": "1972", "gender": "male" });
    announce(&svc, "second", &stated(&a, "NAT-A", &other)).await;
    assert_eq!(person(&db).await, held, "what is held stays");
    assert_eq!(versions(&db).await, 1);
}

#[tokio::test]
async fn what_somebody_wrote_stays_and_the_rest_is_filled() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await.with_pmir_demographics(&places());
    let a = Patient::registered(&svc).await;
    let by_hand = patient("By Hand", &[identifier(NATIONAL, "NAT-A", "NI")], &[]);
    create(&svc, PartyKind::Person, &by_hand)
        .await
        .expect("the PERSON commits");
    announce(&svc, "first", &stated(&a, "NAT-A", &ada())).await;
    assert_eq!(card(&person(&db).await), told("By Hand", "1971-03-04"));
}

/// Two official names do not say which one holds.
#[tokio::test]
async fn what_cannot_be_told_is_left_out_and_the_message_applies() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await.with_pmir_demographics(&places());
    let a = Patient::registered(&svc).await;
    let unclear = json!({ "name": [{ "use": "official", "text": "One" },
            { "use": "official", "text": "Two" }],
        "birthDate": "1971" });
    announce(&svc, "first", &stated(&a, "NAT-A", &unclear)).await;
    assert_eq!(
        card(&person(&db).await),
        [None, Some("1971".to_owned()), None]
    );
}

/// A patient from before the setting is filled in when everybody is read back.
#[tokio::test]
async fn reading_back_fills_the_patients_from_before_the_setting() {
    let registry = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/fhir/Subscription"))
        .respond_with(created(&registry))
        .mount(&registry)
        .await;
    let _active = held(&registry, "active", true).await;
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let a = Patient::registered(&svc).await;
    announce(&svc, "first", &stated(&a, "NAT-A", &ada())).await;
    Mock::given(method("GET"))
        .and(path(format!("/fhir/Patient/{}", a.pix)))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/fhir+json")
                .set_body_json(stated(&a, "NAT-A", &ada())),
        )
        .mount(&registry)
        .await;

    let svc = svc.with_pmir_demographics(&places());
    let subscription = subscription(&registry);
    for expected in [2, 2] {
        crate::pmir_operator::read_back(&svc).await;
        check(&svc, &subscription).await;
        check(&svc, &subscription).await;
        read_all(&svc, &subscription).await;
        while crate::pmir_refusals::apply(&svc).await.is_some() {}
        assert_eq!(
            card(&person(&db).await),
            told("Ada Voorbeeld", "1971-03-04")
        );
        assert_eq!(versions(&db).await, expected, "filled once");
    }
}

/// The shipped template binds no code to `other` or `unknown`, because none of
/// its codes means the same.
#[tokio::test]
async fn a_sex_the_template_binds_no_code_to_is_left_out() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await.with_pmir_demographics(&places());
    let a = Patient::registered(&svc).await;
    for (message, gender) in [("first", "other"), ("second", "unknown")] {
        let stated_sex = json!({ "birthDate": "1971", "gender": gender });
        announce(&svc, message, &stated(&a, "NAT-A", &stated_sex)).await;
        assert_eq!(
            card(&person(&db).await),
            [None, Some("1971".to_owned()), None],
            "{gender}"
        );
    }
    announce(
        &svc,
        "third",
        &stated(&a, "NAT-A", &json!({ "gender": "male" })),
    )
    .await;
    assert_eq!(card(&person(&db).await)[2].as_deref(), Some("at10"));
}
