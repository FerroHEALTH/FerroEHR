// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ABAC rules of the hospital scenario, one test each: the care
//! relationship and its grace, the clearance, the restriction against the
//! ex-partner and its invisibility (EHDS Art. 8), the mental-health
//! restriction with its exception, the break-glass (Art. 11(5)), the subject
//! (Art. 3) and her representative, the regional consent, and the opt-out
//! from the access services (Art. 10). Each access's entry in the access log
//! is checked, and the chains verify at the end. The decision procedure is
//! our own design (#5487).

use http::StatusCode;
use serde_json::{Value, json};

use crate::common;
use crate::common::{BASE, EXT};
use crate::hospital::build::{directive, eva_directives, eva_lifted_directives, settle, world};
use crate::hospital::ledger::{Expect, Ledger};
use crate::hospital::world::{Answer, Ask, Doc, World, admit, ask, call, day};

/// The read of `doc` in Eva's EHR by `caller` declaring `purpose`.
pub(crate) async fn read(world: &World, caller: &str, doc: &Doc, purpose: Option<&str>) -> Answer {
    call(
        &world.app,
        caller,
        "GET",
        &format!("{BASE}/ehr/{}/composition/{}", world.ehr, doc.vo),
        purpose,
        None,
    )
    .await
}

/// The read of Eva's EHR itself by `caller` declaring `purpose`.
async fn read_ehr(world: &World, caller: &str, ehr: &str, purpose: Option<&str>) -> Answer {
    call(
        &world.app,
        caller,
        "GET",
        &format!("{BASE}/ehr/{ehr}"),
        purpose,
        None,
    )
    .await
}

/// The composition ids of Eva's EHR an AQL query scoped to it returns to
/// `caller` declaring `purpose`, and the answer.
pub(crate) async fn queried(
    world: &World,
    caller: &str,
    purpose: Option<&str>,
) -> (Vec<String>, Answer) {
    let body = json!({ "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c" });
    let answer = ask(
        &world.app,
        caller,
        ("POST", &format!("{BASE}/query/aql")),
        Ask {
            purpose,
            body: Some(&body),
            scope: Some(&world.ehr),
        },
    )
    .await;
    assert_eq!(
        answer.status,
        StatusCode::OK,
        "{caller}'s query: {}",
        answer.body
    );
    let mut ids: Vec<String> = answer.json()["rows"]
        .as_array()
        .map_or_default(Vec::as_slice)
        .iter()
        .filter_map(|row| row[0].as_str())
        .map(|uid| uid.split("::").next().unwrap_or_default().to_owned())
        .collect();
    ids.sort();
    (ids, answer)
}

/// The versioned objects of `docs`, sorted.
pub(crate) fn ids(docs: &[&Doc]) -> Vec<String> {
    let mut ids: Vec<String> = docs.iter().map(|doc| doc.vo.clone()).collect();
    ids.sort();
    ids
}

/// Asserts `answer` is `status` with the refusal `code` in its problem body.
#[track_caller]
pub(crate) fn answered(answer: &Answer, status: StatusCode, code: Option<&str>) {
    assert_eq!(answer.status, status, "{}", answer.body);
    let named = code.map_or(Value::Null, |code| json!(code));
    assert_eq!(answer.refusal(), named, "{}", answer.body);
}

/// The answer of a restriction says nothing: no restriction, no refusal
/// code, the body an unknown EHR's.
#[track_caller]
fn says_nothing(answer: &Answer) {
    assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.body);
    let lowered = answer.body.to_lowercase();
    assert!(
        !lowered.contains("restrict")
            && !lowered.contains("refused")
            && !lowered.contains("directive"),
        "the answer names the restriction: {}",
        answer.body
    );
    assert_eq!(answer.json()["type"], "about:blank", "{}", answer.body);
}

const TREATMENT: Expect = Expect::granted(&["treatment relationship"]);

/// Dr. Jansen, rostered on Cardiology, reads the cardiology encounter of a
/// patient under Cardiology's care, on the grounds of that care relationship.
#[tokio::test]
async fn dr_jansen_reads_the_cardiology_data() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let answer = read(&world, "jansen", &world.encounter, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(&world, "the encounter", &answer, TREATMENT);
    ledger.verify(&world).await;
}

/// Discharged from Cardiology, Eva stays readable to Dr. Jansen within the
/// 14-day grace the policy gives, and past it she is refused
/// `refused-no-care-relationship` at step 6.
#[tokio::test]
async fn past_the_grace_dr_jansen_is_refused_without_a_care_relationship() {
    let mut world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let (ward, recent, old_from, old_until) = (day(-2), day(-3), day(-40), day(-20));
    admit(
        &mut world,
        &[
            ("Cardiology", &old_from, Some(&recent)),
            ("Ward 3", &ward, None),
            ("Psychiatry", &ward, None),
        ],
    )
    .await;
    let answer = read(&world, "jansen", &world.encounter, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(&world, "within the grace", &answer, TREATMENT);

    admit(
        &mut world,
        &[
            ("Cardiology", &old_from, Some(&old_until)),
            ("Ward 3", &ward, None),
            ("Psychiatry", &ward, None),
        ],
    )
    .await;
    let answer = read(&world, "jansen", &world.encounter, Some("TREAT")).await;
    answered(
        &answer,
        StatusCode::FORBIDDEN,
        Some("refused-no-care-relationship"),
    );
    ledger.note(
        &world,
        "past the grace",
        &answer,
        Expect::refused("refused-no-care-relationship", 7),
    );
    let (rows, _) = queried(&world, "jansen", Some("TREAT")).await;
    assert!(rows.is_empty(), "the query leaves the record out: {rows:?}");
    ledger.verify(&world).await;
}

/// Nurse de Vries reads the vital signs and is refused the HIV result,
/// which the policy classifies restricted and her privileges do not clear.
#[tokio::test]
async fn nurse_de_vries_reads_vitals_but_not_the_hiv_result() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let answer = read(&world, "devries", &world.vitals, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(&world, "the vitals", &answer, TREATMENT);
    let answer = read(&world, "devries", &world.hiv, Some("TREAT")).await;
    answered(&answer, StatusCode::FORBIDDEN, Some("refused-sensitivity"));
    ledger.note(
        &world,
        "the HIV result",
        &answer,
        Expect::refused("refused-sensitivity", 6),
    );
    let (rows, _) = queried(&world, "devries", Some("TREAT")).await;
    assert!(
        !rows.contains(&world.hiv.vo),
        "the query leaves it out: {rows:?}"
    );
    ledger.verify(&world).await;
}

/// Eva's restriction refuses Gina everything as though the record did not
/// exist: each composition, the EHR, its settings and a query, each answer
/// the one an unknown EHR gets, each logged `refused-restricted` at step 2.
#[tokio::test]
async fn gina_is_refused_everything_and_never_sees_the_restriction() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    for doc in [&world.encounter, &world.vitals, &world.mental, &world.hiv] {
        let answer = read(&world, "gina", doc, Some("TREAT")).await;
        says_nothing(&answer);
        ledger.note(
            &world,
            format!("composition {}", doc.vo),
            &answer,
            Expect::refused("refused-restricted", 2),
        );
    }
    let answer = read_ehr(&world, "gina", &world.ehr, Some("TREAT")).await;
    says_nothing(&answer);
    ledger.note(
        &world,
        "the EHR",
        &answer,
        Expect::refused("refused-restricted", 2),
    );
    let unknown = read_ehr(
        &world,
        "gina",
        "00000000-0000-4000-8000-000000000000",
        Some("TREAT"),
    )
    .await;
    assert_eq!(
        unknown.status, answer.status,
        "an unknown EHR: {}",
        unknown.body
    );
    assert_eq!(unknown.json()["title"], answer.json()["title"]);
    let settings = call(
        &world.app,
        "gina",
        "GET",
        &format!("{EXT}/ehr/{}/ehr_access", world.ehr),
        Some("TREAT"),
        None,
    )
    .await;
    says_nothing(&settings);
    let query = |ehr: &str| {
        let world = &world;
        let ehr = ehr.to_owned();
        async move {
            let body = json!({ "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c" });
            ask(
                &world.app,
                "gina",
                ("POST", &format!("{BASE}/query/aql")),
                Ask {
                    purpose: Some("TREAT"),
                    body: Some(&body),
                    scope: Some(&ehr),
                },
            )
            .await
        }
    };
    let answer = query(&world.ehr).await;
    says_nothing(&answer);
    ledger.note(
        &world,
        "a query of the EHR",
        &answer,
        Expect::refused("refused-restricted", 2),
    );
    let unknown = query("00000000-0000-4000-8000-000000000000").await;
    assert_eq!(
        unknown.status, answer.status,
        "a query of an unknown EHR: {}",
        unknown.body
    );
    assert_eq!(unknown.json()["title"], answer.json()["title"]);
    ledger.verify(&world).await;
}

/// The mental-health restriction refuses Dr. Jansen the note, logged
/// `refused-restricted`, and its exception lets Dr. Smit read it. The policy
/// classes the note above Dr. Jansen's clearance, so the refusal told is that of
/// the classification, which stands without the restriction too
/// ([`a_note_refused_either_way_reads_alike_on_every_route`]).
#[tokio::test]
async fn the_mental_health_note_is_refused_to_dr_jansen_and_read_by_dr_smit() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let answer = read(&world, "jansen", &world.mental, Some("TREAT")).await;
    answered(&answer, StatusCode::FORBIDDEN, Some("refused-sensitivity"));
    ledger.note(
        &world,
        "Dr. Jansen",
        &answer,
        Expect::refused("refused-restricted", 2),
    );
    let answer = read(&world, "smit", &world.mental, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(&world, "Dr. Smit", &answer, TREATMENT);
    let (jansen, _) = queried(&world, "jansen", Some("TREAT")).await;
    let (smit, _) = queried(&world, "smit", Some("TREAT")).await;
    assert!(!jansen.contains(&world.mental.vo), "{jansen:?}");
    assert!(smit.contains(&world.mental.vo), "{smit:?}");
    ledger.verify(&world).await;
}

/// What `caller` is answered of the note `world.mental` on each route that
/// names it or could list it, by the route: the status, the headers and the
/// body, without the date, the request's id, the instance id that names it and
/// the time a query's answer was made.
async fn reaches(
    world: &World,
    caller: &str,
    contribution: &str,
) -> Vec<(String, StatusCode, Vec<String>, Value)> {
    let ehr = format!("{BASE}/ehr/{}", world.ehr);
    let (vo, version) = (&world.mental.vo, &world.mental.version);
    let mut answers = Vec::new();
    for route in [
        format!("{ehr}/composition/{vo}"),
        format!("{ehr}/composition/{version}"),
        format!("{ehr}/composition/{vo}?version_at_time=2100-01-01T00:00:00Z"),
        format!("{ehr}/composition/{vo}/tags"),
        format!("{ehr}/versioned_composition/{vo}"),
        format!("{ehr}/versioned_composition/{vo}/revision_history"),
        format!("{ehr}/versioned_composition/{vo}/version"),
        format!("{ehr}/versioned_composition/{vo}/version/{version}"),
        format!("{ehr}/contribution/{contribution}"),
        format!("{ehr}/tags"),
    ] {
        let answer = call(&world.app, caller, "GET", &route, Some("TREAT"), None).await;
        let mut body = answer.json();
        if let Some(members) = body.as_object_mut() {
            members.remove("instance");
        }
        answers.push((route, answer.status, lasting(&answer), body));
    }
    let (_, answer) = queried(world, caller, Some("TREAT")).await;
    let mut result = answer.json();
    let created = result["meta"]
        .as_object_mut()
        .and_then(|meta| meta.remove("_created"));
    assert!(created.is_some(), "the time of the answer: {}", answer.body);
    answers.push((
        "a query".to_owned(),
        answer.status,
        lasting(&answer),
        result,
    ));
    answers
}

/// The headers of `answer` that do not differ from one request to the next.
///
/// The `Content-Length` is held to the body it comes with and left out: the
/// time in a query's answer is written without its trailing zeros, so two
/// answers alike in all else can differ by a byte.
#[track_caller]
fn lasting(answer: &Answer) -> Vec<String> {
    if let Some(length) = common::header(&answer.headers, "content-length") {
        assert_eq!(length, answer.body.len().to_string(), "{}", answer.body);
    }
    let mut headers: Vec<String> = answer
        .headers
        .iter()
        .filter(|(name, _)| !["date", "x-request-id", "content-length"].contains(&name.as_str()))
        .map(|(name, value)| format!("{name}: {value:?}"))
        .collect();
    headers.sort_unstable();
    headers
}

/// A note Dr. Jansen is refused with and without Eva's restriction reads alike
/// in both on every route: by its id, its version and its history, in its
/// contribution, in the lists and in a query. An answer that differed on one of
/// them would show the restriction (EHDS Art. 8).
#[tokio::test]
async fn a_note_refused_either_way_reads_alike_on_every_route() {
    let mut world = Box::pin(world()).await;
    let ehr = format!("{BASE}/ehr/{}", world.ehr);
    let (vo, version) = (world.mental.vo.clone(), world.mental.version.clone());
    let tag = json!([{ "key": "topic", "value": "note" }]);
    let tagged = format!("{ehr}/composition/{vo}/tags");
    let answer = call(
        &world.app,
        "smit",
        "PUT",
        &tagged,
        Some("TREAT"),
        Some(&tag),
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let envelope = format!("{ehr}/versioned_composition/{vo}/version/{version}");
    let answer = call(&world.app, "smit", "GET", &envelope, Some("TREAT"), None).await;
    let contribution = answer.json()["contribution"]["id"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("a contribution: {}", answer.body))
        .to_owned();
    let seen = reaches(&world, "smit", &contribution).await;
    assert!(
        seen.iter().all(|(_, status, ..)| *status == StatusCode::OK),
        "Dr. Smit reads every route: {seen:?}"
    );

    let restricted = reaches(&world, "jansen", &contribution).await;
    let mut settings = eva_directives(&world, None, &[]);
    settings["directives"]
        .as_array_mut()
        .expect("directives")
        .retain(|directive| {
            directive["data"][0]["archetypes"][0]["value"] != crate::hospital::world::MENTAL_HEALTH
        });
    settle(&mut world, &settings).await;
    let ordinary = reaches(&world, "jansen", &contribution).await;
    for (with, without) in restricted.iter().zip(&ordinary) {
        assert_eq!(with, without, "with and without the restriction");
    }
    assert_eq!(
        ordinary[0].1,
        StatusCode::FORBIDDEN,
        "refused without it: {:?}",
        ordinary[0]
    );
}

/// Dr. Bakker, cleared for no sensitivity, is refused the HIV result under
/// an ordinary purpose at step 6, which comes before care (#5737); with the
/// emergency role
/// and the emergency purpose he reads the restricted HIV result and the
/// restricted mental-health note, each access marked an emergency with the
/// ground it rests on.
#[tokio::test]
async fn dr_bakker_breaks_the_glass_and_the_log_marks_the_emergency() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let answer = read(&world, "bakker", &world.hiv, Some("TREAT")).await;
    answered(&answer, StatusCode::FORBIDDEN, Some("refused-sensitivity"));
    ledger.note(
        &world,
        "an ordinary purpose",
        &answer,
        Expect::refused("refused-sensitivity", 6),
    );
    let answer = read(&world, "bakker", &world.hiv, Some("ETREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(
        &world,
        "the HIV result",
        &answer,
        Expect::granted(&["emergency"]).emergency(),
    );
    let answer = read(&world, "bakker", &world.mental, Some("ETREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(
        &world,
        "the mental-health note",
        &answer,
        Expect::granted(&["emergency"]).emergency(),
    );
    ledger.verify(&world).await;
}

/// Eva reads every composition of her own record, and her own token
/// reaches no other EHR: `refused-not-subject`.
#[tokio::test]
async fn eva_reads_her_whole_record_and_nobody_elses() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let eva = format!("eva:{}", world.ehr);
    for doc in [&world.encounter, &world.vitals, &world.mental, &world.hiv] {
        let answer = read(&world, &eva, doc, None).await;
        answered(&answer, StatusCode::OK, None);
        ledger.note(
            &world,
            format!("her {}", doc.vo),
            &answer,
            Expect::granted(&["subject of care"]),
        );
    }
    let answer = read_ehr(&world, &eva, &world.other_ehr, None).await;
    answered(&answer, StatusCode::FORBIDDEN, Some("refused-not-subject"));
    ledger.note(
        &world,
        "another EHR",
        &answer,
        Expect::refused("refused-not-subject", 0),
    );
    ledger.verify(&world).await;
}

/// A number of Eva that the patient index states for two others as well closes the record
/// to a caller who has the number alone. Dr. Jansen has a stored care relation, Dr. Bakker an
/// emergency, and Eva is the patient herself: each reads as before (#8857).
#[tokio::test]
async fn a_number_of_two_patients_leaves_care_an_emergency_and_the_patient_their_way_in() {
    let world = Box::pin(world()).await;
    let number = (crate::hospital::world::PATIENTS, "eva-login");
    crate::contact_point_http::stated_for(&world.pool, number, &["pix-a", "pix-b"]).await;
    let stated = ferroehr::service::ehr_index::types::SubjectRef::person(number.1, number.0);
    assert_eq!(
        world
            .svc
            .stated_patient(&stated)
            .await
            .expect("the store answers"),
        ferroehr::service::ehr_index::provider::StatedPatient::NumberOfMoreThanOne,
        "the number alone opens nothing"
    );

    let answer = read(&world, "jansen", &world.encounter, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    let (found, answer) = queried(&world, "jansen", Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    assert!(!found.is_empty(), "her query answers: {}", answer.body);
    let answer = read(&world, "bakker", &world.hiv, Some("ETREAT")).await;
    answered(&answer, StatusCode::OK, None);
    let eva = format!("eva:{}", world.ehr);
    let answer = read(&world, &eva, &world.encounter, None).await;
    answered(&answer, StatusCode::OK, None);
}

/// Frank, Eva's representative, reads her record under the delegation she
/// gave him, and reaches neither Gina's record nor any other.
#[tokio::test]
async fn frank_reads_evas_record_and_no_other() {
    let world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let frank = format!("frank:{}", world.ehr);
    for doc in [&world.encounter, &world.vitals, &world.hiv] {
        let answer = read(&world, &frank, doc, None).await;
        answered(&answer, StatusCode::OK, None);
        ledger.note(
            &world,
            format!("her {}", doc.vo),
            &answer,
            Expect::granted(&[]),
        );
    }
    // NOTE: SMART App Launch 2.2.0 §Launch context, the authorization server chooses the EHR a token names, so his token names Eva's.
    let answer = read_ehr(&world, &frank, &world.other_ehr, None).await;
    answered(
        &answer,
        StatusCode::FORBIDDEN,
        Some("refused-not-represented"),
    );
    ledger.note(
        &world,
        "Gina's record",
        &answer,
        Expect::refused("refused-not-represented", 0),
    );
    ledger.verify(&world).await;
}

/// While Eva restricts Gina, the regional exchange's clients read nothing of
/// her record (#7365): it reads as absent to the client of a member provider,
/// who would read it under her consent, and refuses the client of a provider
/// outside the region as it does without the restriction (EHDS Art. 8). Once she lifts it, the client
/// of a member provider reads under her consent; a client of a provider
/// outside the region is refused `refused-consent-required`; once the
/// consent's year has passed the member's client is refused too.
#[tokio::test]
async fn the_regional_exchange_reads_under_the_consent_until_it_lapses() {
    let mut world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    for (client, status, told) in [
        ("client:hie-member", StatusCode::NOT_FOUND, None),
        (
            "client:hie-outside",
            StatusCode::FORBIDDEN,
            Some("refused-consent-required"),
        ),
    ] {
        let answer = read(&world, client, &world.vitals, Some("TREAT")).await;
        answered(&answer, status, told);
        ledger.note(
            &world,
            format!("{client} under the restriction against Gina"),
            &answer,
            Expect::refused("refused-restricted", 2),
        );
    }
    let lifted = eva_lifted_directives(&world, None);
    settle(&mut world, &lifted).await;
    let answer = read(&world, "client:hie-member", &world.vitals, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(&world, "a member", &answer, Expect::granted(&["consent"]));
    let answer = read(&world, "client:hie-outside", &world.vitals, Some("TREAT")).await;
    answered(
        &answer,
        StatusCode::FORBIDDEN,
        Some("refused-consent-required"),
    );
    ledger.note(
        &world,
        "an outsider",
        &answer,
        Expect::refused("refused-consent-required", 8),
    );
    let lapsed = eva_lifted_directives(&world, Some((-400, -35)));
    settle(&mut world, &lapsed).await;
    let answer = read(&world, "client:hie-member", &world.vitals, Some("TREAT")).await;
    answered(
        &answer,
        StatusCode::FORBIDDEN,
        Some("refused-consent-required"),
    );
    ledger.note(
        &world,
        "a lapsed consent",
        &answer,
        Expect::refused("refused-consent-required", 8),
    );
    ledger.verify(&world).await;
}

/// Eva's opt-out from the access services hides her record from the access
/// service as absent, logged `refused-opt-out`, while her treating clinician
/// reads it; withdrawing it restores the access service's access.
#[tokio::test]
async fn the_opt_out_hides_the_record_from_the_access_services_until_withdrawn() {
    let mut world = Box::pin(world()).await;
    let mut ledger = Ledger::default();
    let opt_out = directive("opt_out", "deny", &json!({ "emergency_override": true }));
    let opted = eva_directives(&world, None, &[opt_out]);
    settle(&mut world, &opted).await;
    let answer = read(
        &world,
        "client:access-service",
        &world.vitals,
        Some("TREAT"),
    )
    .await;
    says_nothing(&answer);
    ledger.note(
        &world,
        "the access service",
        &answer,
        Expect::refused("refused-opt-out", 1),
    );
    let answer = read(&world, "jansen", &world.vitals, Some("TREAT")).await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(&world, "her clinician", &answer, TREATMENT);
    let withdrawn = eva_directives(&world, None, &[]);
    settle(&mut world, &withdrawn).await;
    let answer = read(
        &world,
        "client:access-service",
        &world.vitals,
        Some("TREAT"),
    )
    .await;
    answered(&answer, StatusCode::OK, None);
    ledger.note(
        &world,
        "after the withdrawal",
        &answer,
        Expect::granted(&["consent"]),
    );
    ledger.verify(&world).await;
}
