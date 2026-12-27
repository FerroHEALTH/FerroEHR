// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end cohort queries against a real PostgreSQL 19 (shared testkit
//! harness): seed parties in the demographic domain, each the subject of its
//! own EHR's `EHR_STATUS`, then select a population by a demographic
//! predicate and run AQL over exactly the EHRs it resolves to.
//!
//! **No openEHR spec governs the cohort surface — our own design/extension**
//! (`ferroehr::service::linkage::cohort`). What the suite pins is the property
//! the design exists for: the two statement families never cross the boundary,
//! the crossing runs on separated credentials, a small cell is withheld
//! rather than served, and every execution — suppressed ones included — leaves
//! one access record naming the cohort by digest and never by value.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use uuid::Uuid;

use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::linkage::cohort::config::{CohortConfig, PredicateBinding};
use ferroehr::service::linkage::cohort::{CohortError, CohortPredicate, CohortQueryRequest};
use ferroehr::storage::cohort_predicate::PredicateKind;

use crate::fixtures::{composition, uv};

/// The archetype of the `ADDRESS` under the party's `contacts`, which the
/// `city` predicate binds to. A demographic container is decomposed into its
/// own row like composition content (`ferroehr::storage::structure`), so an
/// archetyped ADDRESS is the nearest archetyped ancestor of the ELEMENTs in its
/// `details`.
const CONTACT_ADDRESS_ARCHETYPE: &str = "openEHR-DEMOGRAPHIC-ADDRESS.address.v1";
/// The address CLUSTER archetype the postcode predicate binds to: a CLUSTER
/// under the party's `details`, so its ELEMENT children's nearest archetyped
/// ancestor is the CLUSTER rather than the party root.
const ADDRESS_CLUSTER_ARCHETYPE: &str = "openEHR-DEMOGRAPHIC-CLUSTER.address.v1";
/// The person archetype the sex and age-band predicates bind to: those leaves
/// sit under a plain at-coded `details` `ITEM_TREE`, so their nearest archetyped
/// ancestor is the PERSON root itself. Exercising both shapes is the point —
/// the join is on the ancestor ROW, not on where the leaf happens to sit.
const PERSON_ARCHETYPE: &str = "openEHR-DEMOGRAPHIC-PERSON.person.v1";

/// The full five-key allow-list, as a deployment would bind it.
fn cohort_config(small_cell_threshold: u32) -> CohortConfig {
    let text = |archetype: &str, node: &str, kind: PredicateKind| PredicateBinding {
        archetype: archetype.to_owned(),
        node: node.to_owned(),
        kind,
    };
    CohortConfig {
        small_cell_threshold,
        max_cohort_size: 100_000,
        predicates: BTreeMap::from([
            (
                "city".to_owned(),
                text(CONTACT_ADDRESS_ARCHETYPE, "at0012", PredicateKind::Text),
            ),
            (
                "postcode_area".to_owned(),
                text(
                    ADDRESS_CLUSTER_ARCHETYPE,
                    "at0014",
                    PredicateKind::TextPrefix,
                ),
            ),
            (
                "sex".to_owned(),
                text(PERSON_ARCHETYPE, "at0017", PredicateKind::Coded),
            ),
            (
                "age_band".to_owned(),
                text(PERSON_ARCHETYPE, "at0010", PredicateKind::BirthDate),
            ),
        ]),
        subjects: false,
    }
}

/// A PERSON carrying the four selectable leaves.
fn person(name: &str, city: &str, postcode: &str, sex: &str, born: &str) -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": PERSON_ARCHETYPE,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": PERSON_ARCHETYPE },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": name },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0002",
            "name": { "_type": "DV_TEXT", "value": "legal name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0003",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0004",
                    "name": { "_type": "DV_TEXT", "value": "family" },
                    "value": { "_type": "DV_TEXT", "value": name }
                }]
            }
        }],
        "contacts": [{
            "_type": "CONTACT",
            "archetype_node_id": "at0005",
            "name": { "_type": "DV_TEXT", "value": "home" },
            "addresses": [{
                "_type": "ADDRESS",
                "archetype_node_id": CONTACT_ADDRESS_ARCHETYPE,
                "archetype_details": { "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": CONTACT_ADDRESS_ARCHETYPE },
                    "rm_version": "1.1.0" },
                "name": { "_type": "DV_TEXT", "value": "postal" },
                "details": {
                    "_type": "ITEM_TREE",
                    "archetype_node_id": "at0006",
                    "name": { "_type": "DV_TEXT", "value": "address" },
                    "items": [{
                        "_type": "ELEMENT",
                        "archetype_node_id": "at0012",
                        "name": { "_type": "DV_TEXT", "value": "city" },
                        "value": { "_type": "DV_TEXT", "value": city }
                    }]
                }
            }]
        }],
        "details": {
            "_type": "ITEM_TREE",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "structure" },
            "items": [
                {
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0017",
                    "name": { "_type": "DV_TEXT", "value": "sex" },
                    "value": {
                        "_type": "DV_CODED_TEXT", "value": sex,
                        "defining_code": {
                            "_type": "CODE_PHRASE",
                            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                            "code_string": sex
                        }
                    }
                },
                {
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0010",
                    "name": { "_type": "DV_TEXT", "value": "date of birth" },
                    "value": { "_type": "DV_DATE", "value": born }
                },
                {
                    "_type": "CLUSTER",
                    "archetype_node_id": ADDRESS_CLUSTER_ARCHETYPE,
                    "archetype_details": { "_type": "ARCHETYPED",
                        "archetype_id": { "_type": "ARCHETYPE_ID",
                            "value": ADDRESS_CLUSTER_ARCHETYPE },
                        "rm_version": "1.1.0" },
                    "name": { "_type": "DV_TEXT", "value": "address" },
                    "items": [
                        {
                            "_type": "ELEMENT",
                            "archetype_node_id": "at0014",
                            "name": { "_type": "DV_TEXT", "value": "postcode" },
                            "value": { "_type": "DV_TEXT", "value": postcode }
                        }
                    ]
                }
            ]
        }
    })
}

/// The access-log columns the recording case reads back.
#[derive(Debug, sqlx::FromRow)]
struct AccessRow {
    domain: String,
    resource_id: Option<String>,
    purpose: Option<String>,
    result_count: Option<i64>,
}

/// One seeded subject: the party, the EHR it is the subject of, and the
/// composition committed into that EHR.
struct Subject {
    party: VoId,
    ehr: EhrId,
    composition_uid: String,
}

/// Seed a party, the EHR whose subject it is, and one composition.
async fn seed(
    svc: &FerroEhrService,
    name: &str,
    city: &str,
    postcode: &str,
    sex: &str,
    born: &str,
) -> Subject {
    let party = crate::fixtures::create_party(
        svc,
        uv(&person(name, city, postcode, sex, born), "249", None),
    )
    .await
    .unwrap_or_else(|e| panic!("create_party ({name}): {e:?}"));
    let ehr = crate::fixtures::create_ehr_for_party(svc, party).await;
    let composition_uid = svc
        .create_composition(ehr, uv(&composition(name), "249", None))
        .await
        .unwrap_or_else(|e| panic!("create_composition ({name}): {e:?}"))
        .version_uid();
    Subject {
        party,
        ehr,
        composition_uid,
    }
}

/// The six-person corpus: three in Groningen, three in Assen, split by sex and
/// birth year so every predicate kind has something to select on.
async fn seed_corpus(svc: &FerroEhrService) -> Vec<Subject> {
    let people = [
        ("Ada", "Groningen", "9711AB", "F", "1980-03-01"),
        ("Bram", "Groningen", "9711CD", "M", "1955-07-14"),
        ("Cato", "Groningen", "9722EF", "F", "1990-11-30"),
        ("Daan", "Assen", "9401GH", "M", "1980-01-20"),
        ("Eva", "Assen", "9401IJ", "F", "1972-05-05"),
        ("Fons", "Assen", "9412KL", "M", "1965-09-09"),
    ];
    let mut seeded = Vec::with_capacity(people.len());
    for (name, city, postcode, sex, born) in people {
        seeded.push(seed(svc, name, city, postcode, sex, born).await);
    }
    seeded
}

/// The AQL every case runs: one row per composition in the scoped EHRs.
const COHORT_AQL: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";

/// A request over `predicates`, with the standard AQL and a declared purpose.
fn request(predicates: &[(&str, &str)]) -> CohortQueryRequest {
    CohortQueryRequest {
        aql: COHORT_AQL.to_owned(),
        predicates: predicates
            .iter()
            .map(|(name, value)| CohortPredicate {
                name: (*name).to_owned(),
                value: (*value).to_owned(),
            })
            .collect(),
        subjects: Vec::new(),
        purpose: Some("secondary-use".to_owned()),
        query: ferroehr::service::query::request::AqlQueryRequest::default(),
    }
}

/// The `uid/value` cells of a served `RESULT_SET`, sorted.
fn served_uids(result_set: &Value) -> Vec<String> {
    let mut uids: Vec<String> = result_set["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].as_str().expect("uid cell").to_owned())
        .collect();
    uids.sort();
    uids
}

/// A city predicate selects exactly the linked EHRs of the parties it matches
/// — never a party outside the cohort, and never a party the map does not link.
#[tokio::test]
async fn a_city_predicate_selects_only_the_linked_ehrs() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(0));
    let corpus = Box::pin(seed_corpus(&svc)).await;

    let outcome = svc
        .execute_cohort_query(request(&[("city", "Groningen")]))
        .await
        .expect("the cohort query runs");

    assert_eq!(outcome.cohort_size, 3, "three parties live in Groningen");
    assert_eq!(outcome.served_ehrs, 3, "each has exactly one EHR");
    assert!(!outcome.suppressed, "suppression is off at threshold 0");

    let mut expected: Vec<String> = corpus[..3]
        .iter()
        .map(|s| s.composition_uid.clone())
        .collect();
    expected.sort();
    assert_eq!(
        served_uids(&outcome.query.result_set.to_value().unwrap()),
        expected,
        "exactly the Groningen compositions are served"
    );

    let mut served: Vec<String> = outcome
        .query
        .served_ehrs
        .iter()
        .map(|(ehr, _rows)| ehr.clone())
        .collect();
    served.sort();
    let mut linked: Vec<String> = corpus[..3].iter().map(|s| s.ehr.to_string()).collect();
    linked.sort();
    assert_eq!(
        served, linked,
        "the served EHRs are exactly the ones the map linked those parties to"
    );

    let cohort = &outcome.query.result_set.to_value().unwrap()["meta"]["cohort"];
    assert_eq!(cohort["size"], json!(3));
    assert_eq!(cohort["served_ehrs"], json!(3));
    assert_eq!(cohort["suppressed"], json!(false));
    assert_eq!(
        cohort["definition"].as_str().map(str::len),
        Some(64),
        "the cohort is named by a hex SHA-256 digest: {cohort}"
    );
    assert!(
        !outcome
            .query
            .result_set
            .to_value()
            .unwrap()
            .to_string()
            .contains("Groningen"),
        "no predicate value reaches the served document"
    );
}

/// A predicate reaches a selected `PERSON`'s EHRs both ways: the EHR whose
/// `EHR_STATUS` names the party, and the EHR of each record subject it
/// declares, which the local provider resolves to the EHR naming it.
#[tokio::test]
async fn a_predicate_reaches_the_ehrs_of_a_persons_record_subjects() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_ehr_index(ferroehr::service::ehr_index::provider::EhrIndexProvider::Local)
        .with_cohort(cohort_config(0));
    let city = format!("Zwolle-{}", Uuid::now_v7());
    let record = ferroehr::service::ehr_index::types::SubjectRef::person(
        format!("mrn-{}", Uuid::now_v7()),
        "urn:oid:2.999.1.4115",
    );
    let mut body = person("Lotte", &city, "8011AB", "F", "1988-04-04");
    body["details"]["items"]
        .as_array_mut()
        .expect("details items")
        .push(json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0011",
            "name": { "_type": "DV_CODED_TEXT", "value": "record_subject",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                    "code_string": "record_subject" } },
            "value": { "_type": "DV_IDENTIFIER", "issuer": record.namespace,
                "id": record.id, "type": "MR" }
        }));
    let party = crate::fixtures::create_party(&svc, uv(&body, "249", None))
        .await
        .expect("the person is written");
    let by_party = crate::fixtures::create_ehr_for_party(&svc, party).await;
    let by_record = crate::fixtures::create_ehr_subject(&svc, &record).await;
    for ehr in [by_party, by_record] {
        svc.create_composition(ehr, uv(&composition("Lotte"), "249", None))
            .await
            .expect("a composition in each EHR");
    }

    let outcome = svc
        .execute_cohort_query(request(&[("city", city.as_str())]))
        .await
        .expect("the cohort query runs");

    assert_eq!(
        outcome.cohort_size, 2,
        "one EHR each way, each counted once"
    );
    let mut served: Vec<String> = outcome
        .query
        .served_ehrs
        .iter()
        .map(|(ehr, _rows)| ehr.clone())
        .collect();
    served.sort();
    let mut expected = vec![by_party.to_string(), by_record.to_string()];
    expected.sort();
    assert_eq!(served, expected);
    assert!(
        !outcome
            .query
            .result_set
            .to_value()
            .unwrap()
            .to_string()
            .contains(&record.id),
        "the record subject never reaches the served document"
    );
}

/// The ADL 2 patient archetype whose id-coded ELEMENT the id-code case binds.
const ADL2_PATIENT_ARCHETYPE: &str = "openEHR-DEMOGRAPHIC-PERSON.patient.v3";

/// A PERSON of an ADL 2 archetype, its nodes id-coded, whose `details` carry
/// its sex as the coded ELEMENT `id5`.
fn adl2_patient(name: &str, sex: &str) -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": ADL2_PATIENT_ARCHETYPE,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": ADL2_PATIENT_ARCHETYPE },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": name },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "id6",
            "name": { "_type": "DV_TEXT", "value": "Name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "id7",
                "name": { "_type": "DV_TEXT", "value": "Name details" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "id8",
                    "name": { "_type": "DV_TEXT", "value": "Full name" },
                    "value": { "_type": "DV_TEXT", "value": name }
                }]
            }
        }],
        "details": {
            "_type": "ITEM_TREE",
            "archetype_node_id": "id2",
            "name": { "_type": "DV_TEXT", "value": "Details" },
            "items": [{
                "_type": "ELEMENT",
                "archetype_node_id": "id5",
                "name": { "_type": "DV_TEXT", "value": "Sex" },
                "value": {
                    "_type": "DV_CODED_TEXT", "value": sex,
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                        "code_string": sex
                    }
                }
            }]
        }
    })
}

/// A predicate bound to an ADL 2 id-code selects the parties whose id-coded
/// ELEMENT holds the value, as an at-code binding does for ADL 1.4.
#[tokio::test]
async fn a_predicate_bound_to_an_adl2_id_code_selects_its_parties() {
    let db = testkit::db().await.expect("testkit database");
    let config = CohortConfig {
        small_cell_threshold: 0,
        max_cohort_size: 100_000,
        predicates: BTreeMap::from([(
            "sex".to_owned(),
            PredicateBinding {
                archetype: ADL2_PATIENT_ARCHETYPE.to_owned(),
                node: "id5".to_owned(),
                kind: PredicateKind::Coded,
            },
        )]),
        subjects: false,
    };
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(config);
    let mut selected = Vec::new();
    for (name, sex) in [("Ines", "at11"), ("Jaap", "at12"), ("Kim", "at11")] {
        let party = crate::fixtures::create_party(&svc, uv(&adl2_patient(name, sex), "249", None))
            .await
            .unwrap_or_else(|e| panic!("create_party ({name}): {e:?}"));
        let ehr = crate::fixtures::create_ehr_for_party(&svc, party).await;
        svc.create_composition(ehr, uv(&composition(name), "249", None))
            .await
            .unwrap_or_else(|e| panic!("create_composition ({name}): {e:?}"));
        if sex == "at11" {
            selected.push(ehr.to_string());
        }
    }

    let outcome = svc
        .execute_cohort_query(request(&[("sex", "at11")]))
        .await
        .expect("the cohort query runs");

    assert_eq!(outcome.cohort_size, 2, "two patients carry at11 in id5");
    let mut served: Vec<String> = outcome
        .query
        .served_ehrs
        .iter()
        .map(|(ehr, _rows)| ehr.clone())
        .collect();
    served.sort();
    selected.sort();
    assert_eq!(served, selected, "exactly their EHRs are in the cohort");
}

/// A cohort narrower than the configured floor has its rows withheld, and the
/// response says so rather than looking like an empty cohort.
#[tokio::test]
async fn a_small_cell_is_suppressed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(5));
    Box::pin(seed_corpus(&svc)).await;

    let outcome = svc
        .execute_cohort_query(request(&[("city", "Groningen")]))
        .await
        .expect("the cohort query runs");

    assert!(
        outcome.suppressed,
        "three served EHRs is below the floor of 5"
    );
    assert_eq!(
        outcome.cohort_size, 3,
        "the cohort itself is still reported"
    );
    assert_eq!(outcome.served_ehrs, 0, "nothing was disclosed");
    assert!(
        served_uids(&outcome.query.result_set.to_value().unwrap()).is_empty(),
        "the rows are withheld"
    );
    assert_eq!(outcome.query.served_rows, 0);
    let cohort = &outcome.query.result_set.to_value().unwrap()["meta"]["cohort"];
    assert_eq!(cohort["suppressed"], json!(true));
    assert_eq!(cohort["served_ehrs"], json!(0));

    // The same corpus above the floor is served, so the assertion above is not
    // met by a suppressor that withholds everything.
    let wide = svc
        .execute_cohort_query(request(&[("postcode_area", "9")]))
        .await
        .expect("the wide cohort runs");
    assert!(!wide.suppressed, "six served EHRs clears the floor of 5");
    assert_eq!(wide.served_ehrs, 6);
}

/// A result that does not say how many EHRs it is about is withheld as a small one, and
/// served once the query names them.
#[tokio::test]
async fn a_result_that_does_not_name_its_ehrs_is_suppressed() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(5));
    Box::pin(seed_corpus(&svc)).await;

    for (select, withheld) in [
        ("c/name/value", true),
        ("e/ehr_id/value, c/name/value", false),
    ] {
        let query = CohortQueryRequest {
            aql: format!("SELECT DISTINCT {select} FROM EHR e CONTAINS COMPOSITION c"),
            ..request(&[("postcode_area", "9")])
        };
        let outcome = svc
            .execute_cohort_query(query)
            .await
            .expect("the cohort query runs");
        assert_eq!(outcome.suppressed, withheld, "{select}");
        assert_eq!(outcome.query.served_rows == 0, withheld, "{select}");
    }
}

/// Several predicates INTERSECT, and each kind selects on its own leaf.
#[tokio::test]
async fn predicates_intersect() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(0));
    let corpus = Box::pin(seed_corpus(&svc)).await;

    // city ∧ sex: Ada and Cato are the Groningen women.
    let intersected = svc
        .execute_cohort_query(request(&[("city", "Groningen"), ("sex", "F")]))
        .await
        .expect("the intersected cohort runs");
    assert_eq!(intersected.cohort_size, 2, "Ada and Cato");
    let mut expected = vec![
        corpus[0].composition_uid.clone(),
        corpus[2].composition_uid.clone(),
    ];
    expected.sort();
    assert_eq!(
        served_uids(&intersected.query.result_set.to_value().unwrap()),
        expected
    );

    // The prefix predicate: `9711` covers Ada and Bram, not Cato's `9722`.
    let prefix = svc
        .execute_cohort_query(request(&[("postcode_area", "9711")]))
        .await
        .expect("the prefix cohort runs");
    assert_eq!(prefix.cohort_size, 2, "Ada and Bram share the 9711 area");

    // A `%` in a prefix value is a literal, not a wildcard — the escape holds.
    let escaped = svc
        .execute_cohort_query(request(&[("postcode_area", "97%")]))
        .await
        .expect("the escaped cohort runs");
    assert_eq!(escaped.cohort_size, 0, "no postcode literally starts `97%`");

    // The age band: born 1980, so between 40 and 49 in 2020 and older since.
    // Anchored on the database's own clock rather than a fixed year, because
    // the statement compares against `current_date`.
    let this_year: i32 = sqlx::query_scalar("SELECT date_part('year', current_date)::int")
        .fetch_one(&db.pool())
        .await
        .expect("the database year");
    let band = format!("{}-{}", this_year - 1981, this_year - 1980);
    let aged = svc
        .execute_cohort_query(request(&[("age_band", band.as_str())]))
        .await
        .unwrap_or_else(|e| panic!("the age-band cohort runs ({band}): {e:?}"));
    assert_eq!(
        aged.cohort_size, 2,
        "Ada (1980-03-01) and Daan (1980-01-20) are the 1980 cohort, band {band}"
    );
}

/// A predicate the deployment did not bind, and a deployment that bound none,
/// are refused with their own typed errors rather than an empty cohort.
#[tokio::test]
async fn an_unknown_predicate_and_an_unbound_deployment_are_refused() {
    let (db, unbound) = crate::fixtures::service().await;
    assert!(!unbound.cohort_enabled(), "no predicate is bound");
    assert!(
        matches!(
            unbound
                .execute_cohort_query(request(&[("city", "Assen")]))
                .await,
            Err(CohortError::NotConfigured)
        ),
        "an unbound deployment refuses NotConfigured"
    );

    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(0));
    assert!(svc.cohort_enabled());
    match svc
        .execute_cohort_query(request(&[("passport_number", "x")]))
        .await
    {
        Err(CohortError::UnknownPredicate(name)) => assert_eq!(name, "passport_number"),
        other => panic!("an unbound predicate name must be refused, got {other:?}"),
    }
    assert!(
        matches!(
            svc.execute_cohort_query(request(&[])).await,
            Err(CohortError::NoPredicates)
        ),
        "a cohort query names at least one predicate"
    );
    match svc
        .execute_cohort_query(request(&[("age_band", "forty to fifty")]))
        .await
    {
        Err(CohortError::InvalidValue { name, .. }) => assert_eq!(name, "age_band"),
        other => panic!("a malformed age band must be refused, got {other:?}"),
    }
    let mut prescoped = request(&[("city", "Assen")]);
    prescoped.query.ehr_ids = vec![EhrId(Uuid::now_v7())];
    assert!(
        matches!(
            svc.execute_cohort_query(prescoped).await,
            Err(CohortError::ScopeNotAllowed)
        ),
        "the cohort is the scope; a request may not supply its own"
    );
}

/// Every execution — the suppressed one included — leaves one linkage-domain
/// access record naming the cohort by digest and carrying no predicate value.
#[tokio::test]
async fn every_execution_is_recorded_as_a_linkage_access() {
    use ferroehr::system_log::config::{AuditConfig, StoreConfig};
    use ferroehr::system_log::sender::{AuditHandle, start};

    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let audit_config = AuditConfig {
        enabled: true,
        store: StoreConfig {
            verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            full_verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            max_verify_lag: ferrohealth_config::units::Duration::from_secs(0),
            ..StoreConfig::default()
        },
        ..AuditConfig::default()
    };
    let (sender, _handle): (_, AuditHandle) = start(audit_config, None, pool.clone())
        .await
        .expect("the audit sender");
    // The floor is above the corpus, so this execution is the suppressed one —
    // the case a record could most plausibly be skipped on.
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_cohort(cohort_config(5))
        .with_audit(sender);
    Box::pin(seed_corpus(&svc)).await;

    let outcome = svc
        .execute_cohort_query(request(&[("city", "Groningen")]))
        .await
        .expect("the cohort query runs");
    assert!(outcome.suppressed);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let record = loop {
        let found: Option<AccessRow> = sqlx::query_as(
            "SELECT domain, resource_id, purpose, result_count FROM audit.access_trail \
             WHERE domain = 'linkage' AND resource_id LIKE 'cohort:%' \
             ORDER BY recorded_at DESC LIMIT 1",
        )
        .fetch_optional(&pool)
        .await
        .expect("read the access log");
        if let Some(row) = found {
            break row;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the cohort execution was not recorded within the drain window"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };

    assert_eq!(
        record.domain, "linkage",
        "a cohort query is a linkage access"
    );
    assert_eq!(
        record.resource_id.as_deref(),
        Some(format!("cohort:{}", outcome.definition_hash).as_str()),
        "the record names the cohort by its definition digest"
    );
    assert_eq!(
        record.purpose.as_deref(),
        Some("secondary-use"),
        "and the purpose the caller declared"
    );
    assert_eq!(
        record.result_count,
        Some(0),
        "a suppressed execution disclosed nothing, and says so"
    );

    for event in crate::audit_text::audit_texts(&pool).await {
        assert!(
            !event.contains("Groningen"),
            "no access record may carry the value the cohort was selected on: {event}"
        );
    }
}

/// Neither statement family names the other domain, and the clinical one binds
/// its EHR scope as ONE uuid array rather than one parameter per id.
#[test]
fn the_two_statements_never_cross_the_boundary() {
    use std::sync::Arc;

    use ferroehr::aql::ir::Params;
    use ferroehr::aql::lineage::ArchetypeLineage;
    use ferroehr::aql::sql::SqlCtx;

    // The demographic half: four constant statements, none of which can reach
    // a clinical archetype or another domain's schema.
    for kind in [
        PredicateKind::Text,
        PredicateKind::TextPrefix,
        PredicateKind::Coded,
        PredicateKind::BirthDate,
    ] {
        let sql = ferroehr::storage::cohort_predicate::predicate_sql(kind);
        for forbidden in [
            "openehr-ehr-",
            "/",
            "clinical.",
            "party.",
            "demographic.",
            "linkage.",
            "subject_ehr",
        ] {
            assert!(
                !sql.contains(forbidden),
                "the {} predicate must not name `{forbidden}`: {sql}",
                kind.as_str()
            );
        }
    }

    // The clinical half: the cohort's EHR ids arrive as one array bind.
    let ehr_ids: Vec<EhrId> = (0..3).map(|_| EhrId(Uuid::now_v7())).collect();
    let ctx = SqlCtx {
        system_id: "sys.example.com".to_owned(),
        ehr_ids: ehr_ids.clone(),
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit: None,
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: ferroehr::aql::sql::readers::PolicyParties::Served,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    };
    let ast = openehr_query::parser::parse_str(COHORT_AQL).expect("the AQL parses");
    let params = Params::default();
    let ir = ferroehr::aql::plan(
        &ast,
        &params,
        ferroehr::config::profile::SpecProfile::default(),
    )
    .expect("the AQL plans");
    let prepared = ferroehr::aql::sql::build(&ir, &params, &ctx).expect("the AQL lowers");

    assert!(
        prepared.sql.contains("= ANY("),
        "the EHR scope binds as an array: {}",
        prepared.sql
    );
    for forbidden in ["city", "postcode", "party", "subject_ehr", "ELEMENT"] {
        assert!(
            !prepared.sql.contains(forbidden),
            "the clinical statement must not name `{forbidden}`: {}",
            prepared.sql
        );
    }
    let uuid_binds = prepared
        .values
        .0
        .0
        .iter()
        .filter(|value| matches!(value, sea_query::Value::Uuid(_)))
        .count();
    assert_eq!(
        uuid_binds, 0,
        "three EHR ids must ride ONE array bind, not one parameter each: {:?}",
        prepared.values.0.0
    );
}

/// The whole crossing runs with each domain on its OWN login role, none of
/// which can reach another's schema.
#[tokio::test]
async fn the_crossing_runs_on_separated_credentials() {
    use ferroehr::db::DbConfig;
    use ferrohealth_secret::secret_url::SecretUrl;

    let db = testkit::db().await.expect("testkit database");
    let settings = DbConfig {
        url: SecretUrl::new(crate::fixtures::dsn_as(&db, "cohclin", "ferroehr_clinical").await),
        ..DbConfig::default()
    };
    let storage = DbConfig {
        party: ferroehr::db::domain::DomainDsn {
            url: Some(SecretUrl::new(
                crate::fixtures::dsn_as(&db, "cohdemo", "ferroehr_party").await,
            )),
            ..Default::default()
        },
        ..settings.clone()
    };
    assert!(
        storage.is_separated(ferroehr::db::domain::Domain::Party),
        "the fixture must actually separate the credentials, or this measures \
         the shared-credential path again"
    );

    let pools = ferroehr::db::connect_domains(&storage)
        .await
        .expect("each pool connects on its own credential");

    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &pools.clinical,
    ))
    .with_demographic_pool(pools.party.clone())
    .with_cohort(cohort_config(0));
    let corpus = Box::pin(seed_corpus(&svc)).await;

    let outcome = svc
        .execute_cohort_query(request(&[("city", "Groningen")]))
        .await
        .expect("the crossing runs on separated credentials");
    assert_eq!(outcome.cohort_size, 3);
    let mut expected: Vec<String> = corpus[..3]
        .iter()
        .map(|s| s.composition_uid.clone())
        .collect();
    expected.sort();
    assert_eq!(
        served_uids(&outcome.query.result_set.to_value().unwrap()),
        expected
    );

    // Neither credential can read the other's domain, which is the property
    // the separation buys.
    assert!(
        sqlx::query("SELECT count(*) FROM clinical.node")
            .fetch_one(&pools.party)
            .await
            .is_err(),
        "the demographic credential must not be able to read the clinical domain"
    );
    assert!(
        sqlx::query("SELECT count(*) FROM party.node")
            .fetch_one(&pools.clinical)
            .await
            .is_err(),
        "nor the clinical credential the demographic one"
    );
}

/// The linked party is never disclosed: the served document carries the AQL's
/// own projection and the cohort digest, and nothing that identifies a person.
#[tokio::test]
async fn the_result_carries_no_party_identifier() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(0));
    let corpus = Box::pin(seed_corpus(&svc)).await;

    let outcome = svc
        .execute_cohort_query(request(&[("city", "Groningen")]))
        .await
        .expect("the cohort query runs");
    let rendered = outcome.query.result_set.to_value().unwrap().to_string();
    for subject in &corpus {
        assert!(
            !rendered.contains(&subject.party.to_string()),
            "a party id must never reach the caller: {rendered}"
        );
    }
}

/// The predicate form leaves out what the population gate leaves out (#4247):
/// of the three Groningen EHRs, the one whose `EHR_STATUS.is_queryable` is
/// false (RM `org.openehr.rm.ehr.ehr_status.adoc`: "True if this EHR should
/// be included in population queries") and the one under a research
/// objection answer no rows, though the predicate selects their parties.
#[tokio::test]
async fn a_predicate_cohort_leaves_out_a_non_queryable_and_an_objecting_ehr() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_cohort(cohort_config(0));
    let corpus = Box::pin(seed_corpus(&svc)).await;
    let [ada, bram, cato, ..] = corpus.as_slice() else {
        panic!("the corpus seeds six subjects");
    };
    crate::fixtures::set_not_queryable(&svc, ada.ehr).await;
    svc.set_research_objection(bram.ehr, true, None)
        .await
        .expect("record the research objection");

    let outcome = svc
        .execute_cohort_query(request(&[("city", "Groningen")]))
        .await
        .expect("the cohort query runs");

    assert_eq!(
        outcome.cohort_size, 3,
        "the predicate selects three parties"
    );
    assert_eq!(
        outcome.served_ehrs, 1,
        "one of their EHRs is in the population"
    );
    assert_eq!(
        served_uids(&outcome.query.result_set.to_value().unwrap()),
        vec![cato.composition_uid.clone()],
        "only the queryable, unobjecting EHR's composition is served"
    );
}
