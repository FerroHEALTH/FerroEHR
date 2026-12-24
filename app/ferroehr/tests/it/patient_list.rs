// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient list (#7762): a page of EHRs with each subject's name, date
//! of birth and sex read from its `PERSON` at the default
//! `[authz.party_binding.patient]` paths, and a search by name and date of
//! birth. Every name and date is invented. No openEHR spec governs a
//! cross-EHR patient listing: our own design.

use serde_json::{Value, json};

use crate::fixtures::{
    composition, create_ehr, create_ehr_for_party, create_ehr_subject, set_not_queryable, uv,
};
use crate::patient_index::PATIENT;
use crate::policy_fixtures::{create, granting};
use ferroehr::error::ServiceError;
use ferroehr::error::refusal::Malformed;
use ferroehr::party_binding::BindingMapping;
use ferroehr::party_binding::card::PatientCard;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::patient_list::{PatientListRequest, PatientPage};
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::storage::patient_list::PatientFilter;

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A patient `PERSON` of the shipped template with its full name, date of
/// birth and sex (`at10` male, `at11` female).
pub(crate) fn patient(name: &str, birth_date: &str, sex: (&str, &str)) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.patient.v3";
    json!({
        "_type": "PERSON", "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "template_id": { "_type": "TEMPLATE_ID", "value": PATIENT } },
        "name": text(name),
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "name": text("Details"),
            "items": [
                { "_type": "ELEMENT", "archetype_node_id": "id4", "name": text("Date of birth"),
                  "value": { "_type": "DV_DATE", "value": birth_date } },
                { "_type": "ELEMENT", "archetype_node_id": "id5", "name": text("Sex"),
                  "value": { "_type": "DV_CODED_TEXT", "value": sex.1,
                      "defining_code": { "_type": "CODE_PHRASE",
                          "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                          "code_string": sex.0 } } }
            ] },
        "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6", "name": text("Legal name"),
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "name": text("Name structure"),
                "items": [{ "_type": "ELEMENT", "archetype_node_id": "id8", "name": text("Full name"),
                            "value": text(name) }] } }]
    })
}

pub(crate) const FEMALE: (&str, &str) = ("at11", "Female");
const MALE: (&str, &str) = ("at10", "Male");

/// A service with the default mapping over a fresh database.
pub(crate) async fn service() -> (testkit::TestDb, FerroEhrService) {
    let db = testkit::db().await.expect("testkit database");
    let svc = granting(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&db.pool()),
    ))
    .await;
    (db, svc)
}

/// An EHR whose subject is a new patient `PERSON` `body`.
pub(crate) async fn ehr_of(svc: &FerroEhrService, body: &Value) -> ferroehr::ids::EhrId {
    let (person, _) = create(svc, PartyKind::Person, body)
        .await
        .expect("the patient is created");
    create_ehr_for_party(svc, person).await
}

pub(crate) fn request(
    name: Option<&str>,
    birth_date: Option<&str>,
    limit: u16,
) -> PatientListRequest {
    PatientListRequest {
        name: name.map(str::to_owned),
        birth_date: birth_date.map(|date| date.parse().expect("a date")),
        subject_id: None,
        subject_namespace: None,
        ehr_id: None,
        filter: PatientFilter::default(),
        offset: 0,
        limit,
    }
}

pub(crate) async fn page(svc: &FerroEhrService, request: &PatientListRequest) -> PatientPage {
    svc.admin_patient_list(request)
        .await
        .expect("the patient list reads")
}

fn names(page: &PatientPage) -> Vec<Option<&str>> {
    page.entries
        .iter()
        .map(|entry| entry.card.name.as_deref())
        .collect()
}

/// The list shows each EHR, newest first, with its subject's card; an EHR
/// whose subject has no `PERSON` is listed with no card.
#[tokio::test]
async fn the_list_shows_each_subjects_name_birth_date_and_sex() {
    let (_db, svc) = service().await;
    let ada = ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    let bare = create_ehr(&svc).await;
    let elsewhere = create_ehr_subject(
        &svc,
        &SubjectRef::person(
            "PSEUDO-4471-XQ".to_owned(),
            "urn:example:clinical".to_owned(),
        ),
    )
    .await;
    let piet = ehr_of(&svc, &patient("Piet Proef", "1988-11-30", MALE)).await;

    let listed = page(&svc, &request(None, None, 25)).await;

    let ehrs: Vec<_> = listed.entries.iter().map(|entry| entry.ehr.id).collect();
    assert_eq!(ehrs, vec![piet, elsewhere, bare, ada], "newest first");
    let piet_entry = &listed.entries[0];
    assert_eq!(piet_entry.card.name.as_deref(), Some("Piet Proef"));
    assert_eq!(piet_entry.card.birth_date.as_deref(), Some("1988-11-30"));
    assert_eq!(piet_entry.card.sex.as_deref(), Some("Male"));
    assert!(piet_entry.person.is_some(), "the subject's PERSON is named");
    assert_eq!(
        piet_entry.ehr.compositions, 0,
        "a new EHR holds no composition"
    );
    assert!(piet_entry.ehr.last_committed.is_none());
    for entry in &listed.entries[1..=2] {
        assert!(entry.person.is_none(), "no PERSON for {:?}", entry.ehr.id);
        assert_eq!(
            entry.card,
            PatientCard::default(),
            "no card without a PERSON"
        );
    }
    assert_eq!(listed.total, 4, "the list holds four EHRs");
}

/// A page skips the EHRs its offset names, and every page counts the whole
/// list.
#[tokio::test]
async fn a_page_continues_where_the_previous_ended() {
    let (_db, svc) = service().await;
    for (name, born) in [
        ("Een Proef", "1950-01-01"),
        ("Twee Proef", "1960-02-02"),
        ("Drie Proef", "1970-03-03"),
    ] {
        ehr_of(&svc, &patient(name, born, FEMALE)).await;
    }

    let first = page(&svc, &request(None, None, 2)).await;
    assert_eq!(names(&first), vec![Some("Drie Proef"), Some("Twee Proef")]);
    assert_eq!(first.total, 3);
    let mut next = request(None, None, 2);
    next.offset = 2;
    let second = page(&svc, &next).await;
    assert_eq!(names(&second), vec![Some("Een Proef")]);
    assert_eq!(second.total, 3);
}

/// A search matches a part of the name in any case and the date of birth,
/// alone or together.
#[tokio::test]
async fn a_search_matches_part_of_the_name_and_the_date_of_birth() {
    let (_db, svc) = service().await;
    ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    ehr_of(&svc, &patient("Adriaan Voorbeeld", "1988-11-30", MALE)).await;
    ehr_of(&svc, &patient("Piet Proef", "1971-03-04", MALE)).await;

    let by_name = page(&svc, &request(Some("VOORB"), None, 25)).await;
    assert_eq!(
        names(&by_name),
        vec![Some("Adriaan Voorbeeld"), Some("Ada Voorbeeld")]
    );
    let by_date = page(&svc, &request(None, Some("1971-03-04"), 25)).await;
    assert_eq!(
        names(&by_date),
        vec![Some("Piet Proef"), Some("Ada Voorbeeld")]
    );
    let both = page(&svc, &request(Some("ada"), Some("1971-03-04"), 25)).await;
    assert_eq!(names(&both), vec![Some("Ada Voorbeeld")]);
    let none = page(&svc, &request(Some("Jansen"), None, 25)).await;
    assert!(none.entries.is_empty() && none.total == 0);
}

/// `body` as a `PERSON` of another archetype and of no template, with each
/// identity of `identities` a purpose and the texts of its structure.
pub(crate) fn elsewhere(identities: &[(&str, &[&str])]) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.example_person.v1";
    let identities: Vec<Value> = identities
        .iter()
        .map(|(purpose, texts)| {
            let items: Vec<Value> = texts
                .iter()
                .map(|value| {
                    json!({ "_type": "ELEMENT", "archetype_node_id": "at0003",
                        "name": text("Part"), "value": text(value) })
                })
                .collect();
            json!({ "_type": "PARTY_IDENTITY", "archetype_node_id": "at0001",
                "name": text(purpose),
                "details": { "_type": "ITEM_TREE", "archetype_node_id": "at0002",
                    "name": text("Name structure"), "items": items } })
        })
        .collect();
    json!({
        "_type": "PERSON", "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } },
        "name": text("Person"),
        "identities": identities
    })
}

/// RM demographic `PARTY.identities`: a `PERSON` of any template is listed by
/// the name its identities hold, and by none when they do not tell it.
#[tokio::test]
async fn a_person_of_another_template_is_listed_by_its_identities() {
    let (_db, svc) = service().await;
    ehr_of(
        &svc,
        &elsewhere(&[("nickname", &["Eef"]), ("alias", &["Eva"])]),
    )
    .await;
    let several: [(&str, &[&str]); 2] = [
        ("maiden name", &["Cor Proef"]),
        ("legal name", &["Cor Voorbeeld"]),
    ];
    ehr_of(&svc, &elsewhere(&several)).await;
    let parts: [(&str, &[&str]); 1] = [("Name", &["Bea", "Voorbeeld", "Bea Voorbeeld"])];
    ehr_of(&svc, &elsewhere(&parts)).await;

    let listed = page(&svc, &request(None, None, 25)).await;
    assert_eq!(
        names(&listed),
        vec![Some("Bea Voorbeeld"), Some("Cor Voorbeeld"), None]
    );
    assert!(
        listed.entries.iter().all(|entry| entry.person.is_some()),
        "a PERSON whose name is not told is still the subject's"
    );
}

/// The shipped patient template's earlier version is another template with the
/// same identity.
#[tokio::test]
async fn a_person_of_an_earlier_patient_template_is_listed_by_name() {
    let (_db, svc) = service().await;
    let mut earlier = patient("Ada Voorbeeld", "1971-03-04", FEMALE);
    let archetype = json!("openEHR-DEMOGRAPHIC-PERSON.patient.v2");
    earlier["archetype_details"]["archetype_id"]["value"] = archetype.clone();
    earlier["archetype_node_id"] = archetype;
    earlier["archetype_details"]["template_id"]["value"] =
        json!("openEHR-DEMOGRAPHIC-PERSON.patient.v2.0.0");
    ehr_of(&svc, &earlier).await;
    let listed = page(&svc, &request(None, None, 25)).await;
    assert_eq!(names(&listed), vec![Some("Ada Voorbeeld")]);
}

/// A search by name finds the patients the list names, whatever their
/// template; one by date of birth finds those whose template places it.
#[tokio::test]
async fn a_search_finds_a_person_of_another_template_by_name() {
    let (_db, svc) = service().await;
    ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    ehr_of(&svc, &elsewhere(&[("Name", &["Bea Voorbeeld"])])).await;
    ehr_of(&svc, &elsewhere(&[("Name", &["Cor Proef"])])).await;

    let by_name = page(&svc, &request(Some("VOORB"), None, 25)).await;
    assert_eq!(
        names(&by_name),
        vec![Some("Bea Voorbeeld"), Some("Ada Voorbeeld")]
    );
    let by_purpose = page(&svc, &request(Some("part"), None, 25)).await;
    assert_eq!(
        by_purpose.total, 0,
        "the name of a node is no name of a person"
    );
    let both = page(&svc, &request(Some("voorb"), Some("1971-03-04"), 25)).await;
    assert_eq!(names(&both), vec![Some("Ada Voorbeeld")]);
}

/// A search broader than the cap is refused, never answered in part.
#[tokio::test]
async fn a_search_broader_than_the_cap_is_refused() {
    let (_db, svc) = service().await;
    let cap = ferroehr::service::admin::patient_list::SEARCH_CAP;
    for n in 0..=cap {
        create(
            &svc,
            PartyKind::Person,
            &patient(&format!("Proef {n}"), "1990-05-05", FEMALE),
        )
        .await
        .expect("the patient is created");
    }

    let refused = svc
        .admin_patient_list(&request(Some("proef"), None, 25))
        .await
        .expect_err("a search over the cap is refused");
    assert!(
        matches!(refused, ServiceError::BadRequest(_)),
        "{refused:?}"
    );
}

/// A whole subject id narrows the page to the EHR whose status names it.
#[tokio::test]
async fn a_subject_id_finds_its_ehr() {
    let (_db, svc) = service().await;
    ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    let elsewhere = create_ehr_subject(
        &svc,
        &SubjectRef::person(
            "PSEUDO-4471-XQ".to_owned(),
            "urn:example:clinical".to_owned(),
        ),
    )
    .await;

    let mut by_subject = request(None, None, 25);
    by_subject.subject_id = Some("PSEUDO-4471-XQ".to_owned());
    let found = page(&svc, &by_subject).await;
    let ehrs: Vec<_> = found.entries.iter().map(|entry| entry.ehr.id).collect();
    assert_eq!(ehrs, vec![elsewhere]);
    by_subject.subject_id = Some("PSEUDO-4471".to_owned());
    assert!(
        page(&svc, &by_subject).await.entries.is_empty(),
        "the id is matched whole"
    );
}

/// Two namespaces may issue one id: with its namespace the id finds that EHR
/// alone, on a page of one row too, and without it both.
#[tokio::test]
async fn a_subject_id_with_its_namespace_finds_the_ehr_of_that_namespace() {
    let (_db, svc) = service().await;
    let mut held = Vec::new();
    for namespace in ["urn:example:north", "urn:example:south"] {
        let subject = SubjectRef::person("SYN-12345".to_owned(), namespace.to_owned());
        held.push((namespace, create_ehr_subject(&svc, &subject).await));
    }

    let mut asked = request(None, None, 1);
    asked.subject_id = Some("SYN-12345".to_owned());
    assert_eq!(
        page(&svc, &asked).await.total,
        2,
        "the id alone names the EHR of either namespace"
    );
    for (namespace, ehr) in held {
        asked.subject_namespace = Some(namespace.to_owned());
        let found = page(&svc, &asked).await;
        assert_eq!(ehrs(&found), vec![ehr], "{namespace}");
        assert_eq!(found.total, 1, "{namespace}");
    }
    asked.subject_namespace = Some("urn:example:west".to_owned());
    let none = page(&svc, &asked).await;
    assert!(none.entries.is_empty() && none.total == 0);
}

/// The EHR ids of `page`, in its order.
fn ehrs(page: &PatientPage) -> Vec<ferroehr::ids::EhrId> {
    page.entries.iter().map(|entry| entry.ehr.id).collect()
}

/// Commits `count` compositions to `ehr`.
async fn commit(svc: &FerroEhrService, ehr: ferroehr::ids::EhrId, count: usize) {
    for _ in 0..count {
        svc.create_composition(ehr, uv(&composition("synthetic note"), "249", None))
            .await
            .expect("the composition commits");
    }
}

#[tokio::test]
async fn needs_attention_keeps_the_ehrs_whose_status_is_not_queryable_or_not_modifiable() {
    let (_db, svc) = service().await;
    let quiet = create_ehr(&svc).await;
    let hidden = create_ehr(&svc).await;
    set_not_queryable(&svc, hidden).await;

    let mut filtered = request(None, None, 25);
    filtered.filter.needs_attention = true;
    let found = page(&svc, &filtered).await;
    assert_eq!(ehrs(&found), vec![hidden]);
    assert_eq!(found.total, 1);
    let all = page(&svc, &request(None, None, 25)).await;
    assert!(ehrs(&all).contains(&quiet) && all.total == 2);
}

#[tokio::test]
async fn compositions_over_keeps_the_ehrs_holding_more() {
    let (_db, svc) = service().await;
    let large = create_ehr(&svc).await;
    let small = create_ehr(&svc).await;
    commit(&svc, large, 2).await;
    commit(&svc, small, 1).await;

    let mut filtered = request(None, None, 25);
    filtered.filter.compositions_over = Some(1);
    let found = page(&svc, &filtered).await;
    assert_eq!(ehrs(&found), vec![large]);
    assert_eq!(found.total, 1);
    filtered.filter.compositions_over = Some(2);
    let none = page(&svc, &filtered).await;
    assert!(
        none.entries.is_empty() && none.total == 0,
        "more than, not at least"
    );
}

#[tokio::test]
async fn committed_since_keeps_the_ehrs_with_a_commit_at_or_after_the_instant() {
    let (_db, svc) = service().await;
    let before = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(1);
    let active = create_ehr(&svc).await;
    let idle = create_ehr(&svc).await;
    commit(&svc, active, 1).await;

    let mut filtered = request(None, None, 25);
    filtered.filter.committed_since = Some(before);
    let found = page(&svc, &filtered).await;
    assert_eq!(ehrs(&found), vec![active]);
    assert_eq!(found.total, 1);
    assert!(!ehrs(&found).contains(&idle));
    filtered.filter.committed_since =
        Some(jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1));
    let none = page(&svc, &filtered).await;
    assert!(none.entries.is_empty() && none.total == 0);
}

/// A mapping that names no path for a date of birth refuses a search by it: an
/// empty page would read as "no such patient". A name needs no path, since the
/// identities of a `PERSON` hold it.
#[tokio::test]
async fn a_search_the_mapping_has_no_path_for_is_refused() {
    let (_db, svc) = service().await;
    ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    let unmapped = svc.with_binding_mapping(BindingMapping::default());
    for asked in [
        request(None, Some("1971-03-04"), 25),
        request(Some("ada"), Some("1971-03-04"), 25),
    ] {
        let refused = unmapped
            .admin_patient_list(&asked)
            .await
            .expect_err("the search has no path");
        assert!(
            matches!(&refused, ServiceError::BadRequest(refusal) if refusal.kind == Malformed::SearchUnmapped),
            "{refused:?}"
        );
    }
    assert_eq!(page(&unmapped, &request(None, None, 25)).await.total, 1);
    let by_name = page(&unmapped, &request(Some("ada"), None, 25)).await;
    assert_eq!(by_name.total, 1, "the name is in the identities");
}
