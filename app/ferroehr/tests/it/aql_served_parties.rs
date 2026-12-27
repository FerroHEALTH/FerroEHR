// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parties an AQL query over the demographic model served, which its
//! access records name one by one, over a real PostgreSQL 19: a page names
//! the parties of its rows whatever the rows show of them, an aggregate names
//! every party it read as a clinical one names its EHRs, a query joined to an
//! EHR names its subjects by their EHRs alone, and a party the caller may not
//! read is named nowhere.
//!
//! One record per subject follows IHE BALP 1.1.4 §1:52.4.1.6 and EHDS Art. 9
//! with Annex II 3.2 (`docs/law/eu/ehds/text.html`). No openEHR spec governs
//! AQL over a demographic repository: our own design.

use ferroehr::access_log::member::PartyClass;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::query::request::{AqlQueryRequest, QueryOutcome};
use serde_json::{Value, json};

use crate::policy_parties::{as_admin, as_clinician, body, create, mapped, plain, referred};

/// Creates a `PERSON` named `name`; its container.
async fn person(svc: &FerroEhrService, name: &str) -> VoId {
    let body = plain("PERSON", "openEHR-DEMOGRAPHIC-PERSON.person.v0", name);
    as_clinician(create(svc, PartyKind::Person, &body))
        .await
        .expect("an ordinary PERSON")
        .0
}

/// What `aql` answers a caller who is no administrator, under `request`.
async fn query(svc: &FerroEhrService, aql: &str, request: &AqlQueryRequest) -> QueryOutcome {
    Box::pin(as_clinician(svc.execute_aql(aql, None, request)))
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
}

/// The rows of `outcome`.
fn rows(outcome: &QueryOutcome) -> Vec<Value> {
    outcome.result_set.to_value().expect("a RESULT_SET")["rows"]
        .as_array()
        .expect("a rows array")
        .clone()
}

/// The parties `outcome` names as served, sorted; a repeat stays.
fn served(outcome: &QueryOutcome) -> Vec<String> {
    let mut parties: Vec<String> = outcome
        .served_parties
        .iter()
        .map(|(party, _)| party.to_string())
        .collect();
    parties.sort();
    parties
}

/// The container ids of `parties`, sorted.
fn ids(parties: &[VoId]) -> Vec<String> {
    let mut ids: Vec<String> = parties.iter().map(|party| party.0.to_string()).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn a_page_names_the_persons_of_its_rows_and_no_other() {
    let (_db, svc) = mapped().await;
    let mut persons = Vec::new();
    for n in 0..5 {
        persons.push(person(&svc, &format!("Person {n}")).await);
    }
    let every = ids(&persons);
    let aql = "SELECT p/uid/value FROM PERSON p ORDER BY p/uid/value";
    for (offset, expected) in [(0, &every[0..2]), (2, &every[2..4]), (4, &every[4..5])] {
        let page = AqlQueryRequest {
            offset: Some(offset),
            fetch: Some(2),
            ..AqlQueryRequest::default()
        };
        let outcome = query(&svc, aql, &page).await;
        assert_eq!(served(&outcome), expected, "the page at {offset}");
        assert!(outcome.served_ehrs.is_empty(), "a PERSON is in no EHR");
    }
}

/// A row that shows a part of a person still served that person, once
/// however many rows or paths came from it.
#[tokio::test]
async fn a_row_names_its_person_whatever_it_shows() {
    let (_db, svc) = mapped().await;
    let jane = person(&svc, "Jane").await;
    person(&svc, "Bram").await;
    for aql in [
        "SELECT p FROM PERSON p WHERE p/name/value = 'Jane'",
        "SELECT p/name/value FROM PERSON p WHERE p/name/value = 'Jane'",
        "SELECT p/name/value FROM PARTY p WHERE p/name/value = 'Jane'",
        "SELECT i/name/value FROM PERSON p CONTAINS PARTY_IDENTITY i \
         WHERE p/name/value = 'Jane'",
        "SELECT p/name/value FROM VERSION v[ALL_VERSIONS] CONTAINS PERSON p \
         WHERE p/name/value = 'Jane'",
    ] {
        let outcome = query(&svc, aql, &AqlQueryRequest::default()).await;
        assert_eq!(rows(&outcome).len(), 1, "{aql}");
        assert_eq!(served(&outcome), ids(&[jane]), "{aql}");
    }
}

/// Each party is named with its class, which decides whose access it is:
/// known from the class a root admits, and read with the row or in the
/// aggregate's array where it admits several.
#[tokio::test]
async fn each_party_is_named_with_its_class() {
    let (_db, svc) = mapped().await;
    let jane = person(&svc, "Jane").await;
    let ward = plain(
        "ORGANISATION",
        "openEHR-DEMOGRAPHIC-ORGANISATION.organisation.v0",
        "Ward",
    );
    let (ward, _) = as_clinician(create(&svc, PartyKind::Organisation, &ward))
        .await
        .expect("an ordinary ORGANISATION");
    let (jane, ward) = (
        (jane.0, PartyClass::Person),
        (ward.0, PartyClass::Organisation),
    );
    for (aql, expected) in [
        ("SELECT p/uid/value FROM PERSON p", vec![jane]),
        ("SELECT COUNT(p/uid/value) FROM PERSON p", vec![jane]),
        ("SELECT p/uid/value FROM PARTY p", vec![jane, ward]),
        ("SELECT COUNT(p/uid/value) FROM PARTY p", vec![jane, ward]),
        (
            "SELECT i/name/value FROM PARTY p CONTAINS PARTY_IDENTITY i",
            vec![jane, ward],
        ),
    ] {
        let outcome = query(&svc, aql, &AqlQueryRequest::default()).await;
        let mut served = outcome.served_parties;
        served.sort_by_key(|(id, _)| *id);
        let mut expected = expected;
        expected.sort_by_key(|(id, _)| *id);
        assert_eq!(served, expected, "{aql}");
    }
}

/// An aggregate names each party it read, and one that read none names none;
/// a `SELECT DISTINCT` names those whose `uid` it selects.
#[tokio::test]
async fn an_aggregate_names_every_person_it_read() {
    let (_db, svc) = mapped().await;
    let jane = person(&svc, "Jane").await;
    let bram = person(&svc, "Bram").await;
    for (aql, expected) in [
        ("SELECT COUNT(p) FROM PERSON p", vec![jane, bram]),
        ("SELECT COUNT(p/uid/value) FROM PERSON p", vec![jane, bram]),
        ("SELECT MAX(p/name/value) FROM PERSON p", vec![jane, bram]),
        (
            "SELECT COUNT(p/uid/value) FROM PERSON p WHERE p/name/value = 'Jane'",
            vec![jane],
        ),
        (
            "SELECT COUNT(p/uid/value) FROM PERSON p WHERE p/name/value = 'Nobody'",
            Vec::new(),
        ),
        ("SELECT DISTINCT p/name/value FROM PERSON p", Vec::new()),
        (
            "SELECT DISTINCT p/name/value, p/uid/value FROM PERSON p",
            vec![jane, bram],
        ),
        (
            "SELECT DISTINCT v/uid/value FROM VERSION v CONTAINS PERSON p",
            vec![jane, bram],
        ),
    ] {
        let outcome = query(&svc, aql, &AqlQueryRequest::default()).await;
        assert_eq!(served(&outcome), ids(&expected), "{aql}");
    }
}

#[tokio::test]
async fn a_query_that_found_nobody_names_nobody() {
    let (_db, svc) = mapped().await;
    person(&svc, "Jane").await;
    let outcome = query(
        &svc,
        "SELECT p FROM PERSON p WHERE p/name/value = 'Nobody'",
        &AqlQueryRequest::default(),
    )
    .await;
    assert_eq!(rows(&outcome), Vec::<Value>::new());
    assert!(outcome.served_parties.is_empty() && outcome.served_ehrs.is_empty());
}

/// Two persons, one with an EHR here: the plain query names each once, by
/// the person, and the query joined to the EHR names the one it served once,
/// by the EHR.
#[tokio::test]
async fn a_person_with_an_ehr_is_named_once_and_so_is_one_without() {
    let (_db, svc) = mapped().await;
    let jane = person(&svc, "Jane").await;
    let bram = person(&svc, "Bram").await;
    let ehr = Box::pin(as_admin(crate::fixtures::create_ehr_for_party(&svc, jane))).await;

    let outcome = query(&svc, "SELECT p FROM PERSON p", &AqlQueryRequest::default()).await;
    assert_eq!(served(&outcome), ids(&[jane, bram]));
    assert!(outcome.served_ehrs.is_empty(), "no EHR was read");

    let joined = svc
        .execute_aql(
            "SELECT p/name/value, e/ehr_id/value FROM PERSON p CONTAINS EHR e",
            None,
            &AqlQueryRequest::default(),
        )
        .await
        .expect("the join");
    assert_eq!(rows(&joined).len(), 1, "one PERSON has an EHR");
    assert_eq!(joined.served_ehrs, vec![(ehr.0.to_string(), 1)]);
    assert!(
        joined.served_parties.is_empty(),
        "the EHR's record names the subject, and there is no second one"
    );
}

/// Every class of party is named as a read of it by id names it, and a
/// policy party is left out of the names as it is out of the rows and the
/// count.
#[tokio::test]
async fn a_party_the_caller_may_not_read_is_named_nowhere() {
    let (_db, svc) = mapped().await;
    let [(provider, _), (partner, _), (professional, _)] = referred(&svc).await;
    let (hidden, _) = as_admin(create(&svc, PartyKind::Agent, &body("agent", &[])))
        .await
        .expect("an administrator creates the system's AGENT");
    let shown = ids(&[provider, partner, professional]);
    for aql in [
        "SELECT p/uid/value FROM PARTY p",
        "SELECT COUNT(p/uid/value) FROM PARTY p",
    ] {
        let outcome = query(&svc, aql, &AqlQueryRequest::default()).await;
        assert_eq!(served(&outcome), shown, "{aql}: a caller without the role");
        let every = Box::pin(as_admin(svc.execute_aql(
            aql,
            None,
            &AqlQueryRequest::default(),
        )))
        .await
        .expect("the administrator's query");
        assert_eq!(
            served(&every),
            ids(&[provider, partner, professional, hidden]),
            "{aql}: an administrator"
        );
    }
}

/// A `PERSON` or `ORGANISATION` of an archetype the site wrote itself; with
/// `alias`, one of two identities.
async fn of_the_site(svc: &FerroEhrService, kind: PartyKind, name: &str, alias: bool) -> VoId {
    let (class, archetype) = match kind {
        PartyKind::Organisation => (
            "ORGANISATION",
            "openEHR-DEMOGRAPHIC-ORGANISATION.site_ward.v2",
        ),
        _ => ("PERSON", "openEHR-DEMOGRAPHIC-PERSON.site_visitor.v3"),
    };
    let mut body = plain(class, archetype, name);
    if alias {
        let mut second = body["identities"][0].clone();
        second["archetype_node_id"] = json!("at0009");
        second["name"]["value"] = json!("alias");
        body["identities"]
            .as_array_mut()
            .expect("the identities")
            .push(second);
    }
    as_clinician(create(svc, kind, &body))
        .await
        .expect("a party of the site's own archetype")
        .0
}

/// Naming whom a query served changes nothing of its answer: whatever a query
/// selects, orders, limits, binds or counts, over parties of archetypes the
/// site wrote itself, it answers the rows and columns it asked for, and a
/// query that cannot say whom it served is answered too and says so.
#[tokio::test]
async fn naming_the_served_parties_changes_no_answer() {
    let (_db, svc) = mapped().await;
    let ada = of_the_site(&svc, PartyKind::Person, "Ada", false).await;
    let bram = of_the_site(&svc, PartyKind::Person, "Bram", false).await;
    let cleo = of_the_site(&svc, PartyKind::Person, "Cleo", true).await;
    let ward = of_the_site(&svc, PartyKind::Organisation, "Ward", false).await;
    let everyone = [ada, bram, cleo];
    let last_two = [ward, cleo];
    let identities = "SELECT p/name/value AS who, i/name/value AS kind FROM PERSON p \
                      CONTAINS PARTY_IDENTITY i ORDER BY p/name/value, i/name/value";
    let cases: Vec<(String, Value, &[VoId], bool)> = vec![
        (
            "SELECT p/identities[at0001]/details[at0002]/items[at0003]/value/value AS n \
             FROM PERSON p[openEHR-DEMOGRAPHIC-PERSON.site_visitor.v3] ORDER BY p/name/value"
                .to_owned(),
            json!([["Ada"], ["Bram"], ["Cleo"]]),
            &everyone,
            false,
        ),
        (
            identities.to_owned(),
            json!([
                ["Ada", "name"],
                ["Bram", "name"],
                ["Cleo", "alias"],
                ["Cleo", "name"]
            ]),
            &everyone,
            false,
        ),
        (
            format!("{identities} LIMIT 2 OFFSET 1"),
            json!([["Bram", "name"], ["Cleo", "alias"]]),
            &everyone[1..],
            false,
        ),
        (
            "SELECT p/name/value FROM PARTY p ORDER BY p/name/value DESC LIMIT 2".to_owned(),
            json!([["Ward"], ["Cleo"]]),
            &last_two,
            false,
        ),
        (
            "SELECT p/name/value FROM PERSON p WHERE p/name/value = $who".to_owned(),
            json!([["Bram"]]),
            &everyone[1..2],
            false,
        ),
        (
            "SELECT COUNT(p/name/value) AS n, MIN(p/name/value) AS first, \
             MAX(p/name/value) AS last FROM PERSON p"
                .to_owned(),
            json!([[3, "Ada", "Cleo"]]),
            &everyone,
            false,
        ),
        (
            "SELECT DISTINCT i/name/value FROM PERSON p CONTAINS PARTY_IDENTITY i \
             ORDER BY i/name/value"
                .to_owned(),
            json!([["alias"], ["name"]]),
            &[],
            true,
        ),
        (
            "SELECT DISTINCT p/name/value FROM PERSON p WHERE p/name/value = 'Nobody'".to_owned(),
            json!([]),
            &[],
            false,
        ),
    ];
    for (aql, expected, parties, unnamed) in cases {
        let mut request = AqlQueryRequest::default();
        if aql.contains("$who") {
            request.parameters.insert("who".to_owned(), json!("Bram"));
        }
        let outcome = query(&svc, &aql, &request).await;
        let answered = Value::Array(rows(&outcome));
        assert_eq!(answered, expected, "{aql}");
        let columns = outcome.result_set.to_value().expect("a RESULT_SET")["columns"]
            .as_array()
            .map(Vec::len);
        if let Some(row) = expected[0].as_array() {
            assert_eq!(columns, Some(row.len()), "{aql}: only what it selects");
        }
        assert_eq!(served(&outcome), ids(parties), "{aql}");
        assert_eq!(outcome.served_unnamed, unnamed, "{aql}");
    }
}

/// An aggregate is answered in every form AQL gives it, with a parameter, a
/// `LIMIT`, an `OFFSET` past its one row, a `DISTINCT` inside or no row to
/// read, and names each party it read once; a paged `SELECT DISTINCT` says it
/// names none.
#[tokio::test]
async fn every_form_of_an_aggregate_is_answered_and_names_whom_it_read() {
    let (_db, svc) = mapped().await;
    let ada = of_the_site(&svc, PartyKind::Person, "Ada", false).await;
    let bram = of_the_site(&svc, PartyKind::Person, "Bram", false).await;
    let cleo = of_the_site(&svc, PartyKind::Person, "Cleo", true).await;
    let ward = of_the_site(&svc, PartyKind::Organisation, "Ward", false).await;
    let everyone = [bram, ada, cleo, ward];
    let persons = &everyone[..3];
    let identities = "FROM PERSON p CONTAINS PARTY_IDENTITY i";
    let cases: Vec<(String, Value, &[VoId], bool)> = vec![
        (
            "SELECT COUNT(p) AS n FROM PERSON p WHERE p/name/value = $who".to_owned(),
            json!([[1]]),
            &everyone[..1],
            false,
        ),
        (
            "SELECT COUNT(p/uid/value) AS n FROM PARTY p WHERE p/name/value = $who".to_owned(),
            json!([[1]]),
            &everyone[..1],
            false,
        ),
        (
            "SELECT COUNT(p) AS n FROM PARTY p LIMIT 1".to_owned(),
            json!([[4]]),
            &everyone,
            false,
        ),
        (
            "SELECT COUNT(p) AS n FROM PERSON p LIMIT 1 OFFSET 1".to_owned(),
            json!([]),
            &[],
            false,
        ),
        (
            format!("SELECT COUNT(*) AS n {identities}"),
            json!([[4]]),
            persons,
            false,
        ),
        (
            format!("SELECT COUNT(DISTINCT i/name/value) AS n {identities}"),
            json!([[2]]),
            persons,
            false,
        ),
        (
            "SELECT COUNT(p/uid/value) AS n FROM VERSION v[ALL_VERSIONS] CONTAINS PERSON p"
                .to_owned(),
            json!([[3]]),
            persons,
            false,
        ),
        (
            "SELECT MIN(p/name/value) AS n FROM PERSON p WHERE p/name/value = 'Nobody'".to_owned(),
            json!([[null]]),
            &[],
            false,
        ),
        (
            format!("SELECT DISTINCT i/name/value {identities} ORDER BY i/name/value LIMIT 1"),
            json!([["alias"]]),
            &[],
            true,
        ),
    ];
    for (aql, expected, parties, unnamed) in cases {
        let mut request = AqlQueryRequest::default();
        if aql.contains("$who") {
            request.parameters.insert("who".to_owned(), json!("Bram"));
        }
        let outcome = query(&svc, &aql, &request).await;
        assert_eq!(Value::Array(rows(&outcome)), expected, "{aql}");
        assert_eq!(served(&outcome), ids(parties), "{aql}");
        assert_eq!(outcome.served_unnamed, unnamed, "{aql}");
    }
}

/// Every node of `plan` below its root, each with whether it belongs to the
/// subquery that names the parties.
fn nodes(plan: &Value) -> Vec<(bool, &Value)> {
    let mut out = Vec::new();
    let mut open = vec![(false, &plan[0]["Plan"])];
    while let Some((naming, node)) = open.pop() {
        let naming = naming || node["Parent Relationship"] == json!("InitPlan");
        out.push((naming, node));
        for child in node["Plans"].as_array().into_iter().flatten() {
            open.push((naming, child));
        }
    }
    out
}

/// How often the subquery that names the parties of the aggregate `aql` ran
/// its `Limit`, which every such plan has, while the aggregate beside it
/// limits none of its rows.
async fn naming_runs(db: &testkit::TestDb, aql: &str) -> Value {
    use ferroehr::aql::sql::readers::PolicyParties;

    let plan = crate::policy_parties_aql::plan_of(db, aql, PolicyParties::Hidden).await;
    let nodes = nodes(&plan);
    let of = |naming: bool, kind: &str| {
        nodes
            .iter()
            .filter(|(named, node)| *named == naming && node["Node Type"] == json!(kind))
            .map(|(_, node)| node["Actual Loops"].clone())
            .collect::<Vec<_>>()
    };
    assert!(of(false, "Limit").is_empty(), "{aql}: a Limit in {plan}");
    let limits = of(true, "Limit");
    assert_eq!(limits.len(), 1, "{aql}: one bounded subquery in {plan}");
    limits[0].clone()
}

/// The parties of an aggregate are read by a subquery that stops at the
/// bound, and an aggregate that read more rows than it never runs that
/// subquery: it is answered and its record says that it names none.
#[tokio::test]
async fn naming_the_parties_of_an_aggregate_is_bounded() {
    let (db, svc) = mapped().await;
    let mut body = plain(
        "PERSON",
        "openEHR-DEMOGRAPHIC-PERSON.site_visitor.v3",
        "Ada",
    );
    let identity = body["identities"][0].clone();
    let identities = (0..101).map(|n| {
        let mut identity = identity.clone();
        identity["name"]["value"] = json!(format!("alias {n}"));
        identity
    });
    body["identities"] = identities.collect();
    let (ada, _) = as_clinician(create(&svc, PartyKind::Person, &body))
        .await
        .expect("a PERSON of 101 identities");

    let few = "SELECT COUNT(p) AS n FROM PERSON p";
    let outcome = query(&svc, few, &AqlQueryRequest::default()).await;
    assert_eq!(rows(&outcome), vec![json!([1])]);
    assert_eq!(served(&outcome), ids(&[ada]));
    assert!(!outcome.served_unnamed, "one row is in the bound");
    assert_eq!(naming_runs(&db, few).await, json!(1), "read once");

    let many = "SELECT COUNT(*) AS n FROM PERSON p \
                CONTAINS (PARTY_IDENTITY i AND PARTY_IDENTITY j)";
    let outcome = query(&svc, many, &AqlQueryRequest::default()).await;
    assert_eq!(rows(&outcome), vec![json!([101 * 101])]);
    assert_eq!(served(&outcome), Vec::<String>::new());
    assert!(outcome.served_unnamed, "10,201 rows are past the bound");
    assert_eq!(naming_runs(&db, many).await, json!(0), "never read");
}
