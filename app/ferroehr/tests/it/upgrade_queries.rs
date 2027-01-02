// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The queries of the book's "Find the values a template no longer admits" (`upgrades.md`),
//! as the page prints them, over a record that its template refuses (#8776, #8778, #8779).

use serde_json::{Value, json};

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::webtemplate::builder::build_web_template;

use crate::fixtures::uv;

const TEMPLATE_ID: &str = "minimal_evaluation.en.v1";
/// An archetype with a coded text and no other type the ADL 2 query asks for.
const CODED: &str =
    "corpus/archetypes/adl2/ckm-2013-12-09/cluster/openEHR-EHR-CLUSTER.asa_status.v1.0.0.adls";

fn read(relative: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    std::fs::read_to_string(path).expect("the file is readable")
}

/// The fenced block after the `<!-- upgrade-query: name -->` marker of the page.
fn printed(name: &str) -> String {
    let page = read("website/book/src/upgrades.md");
    let marker = format!("<!-- upgrade-query: {name} -->\n```sql\n");
    let (_, after) = page.split_once(&marker).expect("the page marks the query");
    let (query, _) = after.split_once("```").expect("the block is closed");
    query.to_owned()
}

/// The `minimal_event` template with the units of its quantity as plain text.
fn template(list_open: bool) -> String {
    let source = read("corpus/templates/minimal_event.opt");
    let start = source
        .find("<children xsi:type=\"C_DV_QUANTITY\">")
        .expect("the template constrains a quantity");
    let (before, rest) = source.split_at(start);
    let (_, after) = rest
        .split_once("</children>")
        .expect("the object is closed");
    let once = "<lower_included>true</lower_included><upper_included>true</upper_included>\
                <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
                <lower>1</lower><upper>1</upper>";
    format!(
        "{before}<children xsi:type=\"C_COMPLEX_OBJECT\"><rm_type_name>DV_QUANTITY</rm_type_name>\
         <occurrences>{once}</occurrences><node_id />\
         <attributes xsi:type=\"C_SINGLE_ATTRIBUTE\"><rm_attribute_name>units</rm_attribute_name>\
         <existence>{once}</existence><children xsi:type=\"C_PRIMITIVE_OBJECT\">\
         <rm_type_name>STRING</rm_type_name><occurrences>{once}</occurrences><node_id />\
         <item xsi:type=\"C_STRING\"><list>kg</list><list_open>{list_open}</list_open></item>\
         </children></attributes></children>{after}"
    )
}

async fn commit(svc: &FerroEhrService, units: &str) -> String {
    let source = read("corpus/fixtures/composition/minimal_event.v1.json");
    assert!(source.contains("\"kg\""), "the record weighs in kg");
    let body: Value = serde_json::from_str(&source.replace("\"kg\"", &format!("\"{units}\"")))
        .expect("the composition is JSON");
    let ehr = crate::fixtures::create_ehr(svc).await;
    svc.create_composition(ehr, uv(&body, "249", None))
        .await
        .unwrap_or_else(|e| panic!("commit {units}: {e:?}"))
        .version_uid()
}

async fn rows(svc: &FerroEhrService, aql: &str) -> Vec<Value> {
    let outcome = svc
        .execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"));
    outcome.result_set.to_value().expect("the answer is JSON")["rows"]
        .as_array()
        .expect("rows array")
        .clone()
}

#[tokio::test]
async fn the_upgrade_queries_find_a_value_the_template_refuses() {
    let (db, svc) = crate::fixtures::service().await;
    // An open list takes the unit; the closed one is what the template of an old store says.
    svc.template_adl14_upload(&template(true))
        .await
        .expect("the template is accepted");
    let right = commit(&svc, "kg").await;
    let planted = commit(&svc, "stone").await;
    sqlx::query("UPDATE clinical.template_store SET content = $1 WHERE template_id = $2")
        .bind(template(false))
        .bind(TEMPLATE_ID)
        .execute(&db.pool())
        .await
        .expect("the template is closed");

    let adl14 = printed("adl14-templates");
    let named: Vec<(String, bool, bool, bool, bool)> = sqlx::query_as(sqlx::AssertSqlSafe(adl14))
        .fetch_all(&db.pool())
        .await
        .expect("the ADL 1.4 query runs");
    assert_eq!(named, [(TEMPLATE_ID.to_owned(), true, false, false, true)]);
    let source = read(CODED);
    let code = "defining_code matches {[ac1]}";
    assert!(source.contains(code), "the archetype constrains the code");
    for (hrid, constraint) in [
        ("the code alone", code.to_owned()),
        (
            "a list",
            format!("{code}\nvalue matches {{\"Normal\", \"Severe\"}}"),
        ),
        ("a regex", format!("value matches {{/Norm.*/}}\n{code}")),
    ] {
        sqlx::query(
            "INSERT INTO clinical.adl2_artefact (hrid, kind, adl) VALUES ($1, 'archetype', $2)",
        )
        .bind(hrid)
        .bind(source.replace(code, &constraint))
        .execute(&db.pool())
        .await
        .expect("the archetype is stored");
    }
    let adl2 = printed("adl2-templates");
    let named: Vec<(String,)> = sqlx::query_as(sqlx::AssertSqlSafe(adl2))
        .fetch_all(&db.pool())
        .await
        .expect("the ADL 2 query runs");
    assert_eq!(named, [("a list".to_owned(),), ("a regex".to_owned(),)]);

    let values = printed("values")
        .replace("your template id", TEMPLATE_ID)
        .replace("at0004", "at0002");
    let found = rows(&svc, &values).await;
    let units_of = |uid: &str| {
        let row = found.iter().find(|row| row[1] == json!(uid));
        row.map(|row| row[3].clone())
    };
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(units_of(&right), Some(json!("kg")));
    assert_eq!(units_of(&planted), Some(json!("stone")));

    let quantity = "n/value/magnitude, n/value/units, n/value/precision";
    assert!(values.contains(quantity), "the page selects a quantity");
    for select in [
        "n/value/value",
        "n/value/numerator, n/value/denominator, n/value/precision",
        "n/value/lower/magnitude, n/value/lower/units, n/value/upper/magnitude, \
         n/value/upper/units",
        "n/value/lower/value, n/value/upper/value",
    ] {
        let page = read("website/book/src/upgrades.md");
        assert!(
            page.contains(&format!("`{select}`")),
            "the page selects {select}"
        );
        let found = rows(&svc, &values.replace(quantity, select)).await;
        assert_eq!(found.len(), 2, "{select}: {found:?}");
    }
}

/// A time without a zone is stored under an open pattern, the template then asks for a zone: the
/// page finds the template, the version stays readable and its next one has to have the zone
/// (AM `ADL1.4/master05-cadl.adoc`, the timezone table; #8787).
#[tokio::test]
async fn a_stored_time_stays_readable_and_its_next_version_meets_the_zone() {
    let (db, svc) = crate::fixtures::service().await;
    let open = read("corpus/templates/dt_time_c_time.opt");
    assert!(
        open.contains(">HH:MM:??<"),
        "the template has an open pattern"
    );
    let template_id = "cnf.tpl.dv_time_c_time";
    svc.template_adl14_upload(&open)
        .await
        .expect("the template is accepted");
    let opt = openehr_its::opt14::from_xml(&open).expect("the template reads");
    let wt = build_web_template(&opt).expect("the web template builds");
    let example = example_composition(&wt, DetailLevel::Complete).expect("the example builds");
    let with = |time: &str| -> Value {
        let source = example.to_string();
        assert!(source.contains("\"04:05:06Z\""), "the example has a time");
        serde_json::from_str(&source.replace("\"04:05:06Z\"", &format!("\"{time}\"")))
            .expect("the composition is JSON")
    };
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let stored = svc
        .create_composition(ehr, uv(&with("103000"), "249", None))
        .await
        .expect("a time without a zone is stored");
    let first = stored.version_uid();

    let query = printed("adl14-temporal-patterns");
    let named = async || -> Vec<(String,)> {
        sqlx::query_as(sqlx::AssertSqlSafe(query.clone()))
            .fetch_all(&db.pool())
            .await
            .expect("the ADL 1.4 query runs")
    };
    assert_eq!(named().await, [], "an open pattern is not named");
    for (pattern, is_named) in [
        ("1995-??-XX", true),
        ("yyyy-mm-ddT08:mm:ss", true),
        ("HH:30:??", true),
        ("HH:MM:SSZ", true),
        ("yyyy-mm-ddTHH:MM:SS", false),
        ("yyyy-??-??T??:??:??", false),
        ("HH:MM:??±HH:MM", true),
    ] {
        sqlx::query("UPDATE clinical.template_store SET content = $1 WHERE template_id = $2")
            .bind(open.replace(">HH:MM:??<", &format!(">{pattern}<")))
            .bind(template_id)
            .execute(&db.pool())
            .await
            .expect("the template changes");
        assert_eq!(named().await.len(), usize::from(is_named), "{pattern}");
    }

    let svc = crate::fixtures::service_on(&db);
    svc.composition_at_version(ehr, first.parse().expect("an OBJECT_VERSION_ID"))
        .await
        .expect("the stored version reads");
    match svc
        .update_composition(ehr, stored.vo_id, uv(&with("103000"), "251", Some(&first)))
        .await
    {
        Err(ServiceError::ValidationFailed(violations)) => {
            let told = format!("{violations:?}");
            assert!(
                told.contains("HH:MM:??±HH:MM") && told.contains("[at0004]"),
                "the pattern and the place: {told}"
            );
            assert!(!told.contains("103000"), "not the value: {told}");
        }
        outcome => panic!("a time without the zone was answered {outcome:?}"),
    }
    svc.update_composition(
        ehr,
        stored.vo_id,
        uv(&with("103000-0500"), "251", Some(&first)),
    )
    .await
    .expect("a compact time with the zone is accepted");
}

/// The page finds an ADL 2 template or archetype by the zone or the number in its pattern, and
/// none by a date or a range.
#[tokio::test]
async fn the_page_finds_an_adl2_pattern_with_a_zone_or_a_number() {
    let (db, _svc) = crate::fixtures::service().await;
    for (hrid, constraint) in [
        ("a date", "value matches {1995-05-01}"),
        ("a number", "value matches {1995-??-XX}"),
        ("a pattern", "value matches {yyyy-mm-ddThh:mm:??}"),
        ("a range", "value matches {|>= 09:30:00|}"),
        ("a zone", "value matches { hh:mm:ss±hh; 09:30:00+02 }"),
    ] {
        sqlx::query(
            "INSERT INTO clinical.adl2_artefact (hrid, kind, adl) VALUES ($1, 'archetype', $2)",
        )
        .bind(hrid)
        .bind(constraint)
        .execute(&db.pool())
        .await
        .expect("the archetype is stored");
    }
    let named: Vec<(String,)> =
        sqlx::query_as(sqlx::AssertSqlSafe(printed("adl2-temporal-patterns")))
            .fetch_all(&db.pool())
            .await
            .expect("the ADL 2 query runs");
    assert_eq!(named, [("a number".to_owned(),), ("a zone".to_owned(),)]);
}
