// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A medication order without its medicine is refused at the commit, over a
//! real PostgreSQL 19 (shared testkit harness).
//!
//! The CKM `medication_order` states no occurrences for `ELEMENT[at0070]`,
//! "Medication item", which ADL 1.4 reads as `{1..1}` (`ADL1.4/master05-cadl.adoc`
//! §Occurrences). The template stands on the server's own conversion of the
//! archetype, which writes that bound out.

use std::path::Path;

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use serde_json::Value;

use crate::adl2_content_commit::{creation, new_ehr};

const SOURCES: [&str; 2] = [
    "openEHR-EHR-COMPOSITION.encounter.v1.adl",
    "openEHR-EHR-INSTRUCTION.medication_order.v3.adl",
];

const TEMPLATE_ID: &str = "openEHR-EHR-COMPOSITION.t_order.v1.0.0";

/// An encounter that holds one medication order.
const TEMPLATE: &str = "\
template (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.t_order.v1.0.0

specialize
    openEHR-EHR-COMPOSITION.encounter.v1

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    COMPOSITION[at0000.1] matches {
        content matches {
            use_archetype INSTRUCTION[at0000.2, openEHR-EHR-INSTRUCTION.medication_order.v3]
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Medication\">
                description = <\"A medication encounter\">
            >
            [\"at0000.2\"] = <
                text = <\"Medication order\">
                description = <\"The order\">
            >
        >
    >
";

fn ckm(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/archetypes/ckm/adl14")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Takes every `at0070` out of the containers of `value`, and returns how many.
fn take_medicines(value: &mut Value) -> usize {
    match value {
        Value::Array(members) => {
            let before = members.len();
            members
                .retain(|m| m.get("archetype_node_id").and_then(Value::as_str) != Some("at0070"));
            before - members.len() + members.iter_mut().map(take_medicines).sum::<usize>()
        }
        Value::Object(members) => members.values_mut().map(take_medicines).sum(),
        _ => 0,
    }
}

/// Commits the example of the stored template with its medicine, which is
/// taken, and without it, which is refused at the medicine's path.
async fn refuses_an_order_without_its_medicine(svc: &FerroEhrService) {
    let wt = svc
        .web_template(TEMPLATE_ID)
        .await
        .expect("the Web Template resolves");
    let mut order = example_composition(&wt, DetailLevel::Complete).expect("the example builds");
    let ehr = new_ehr(svc).await;
    svc.create_composition(ehr, creation(&order))
        .await
        .expect("an order with its medicine is stored");
    assert!(
        take_medicines(&mut order) > 0,
        "the example names a medicine"
    );
    match svc.create_composition(ehr, creation(&order)).await {
        Err(ServiceError::ValidationFailed(violations)) => assert!(
            violations
                .iter()
                .any(|v| format!("{v:?}").contains("[at0070]")),
            "the refusal names the medicine: {violations:?}"
        ),
        outcome => panic!("an order without its medicine was answered {outcome:?}"),
    }
}

/// Uploads each CKM archetype of `names` and stores the server's conversion.
async fn store_conversions(svc: &FerroEhrService, names: &[&str]) {
    for name in names {
        let id = svc
            .upload_archetype(ckm(name), &Unscoped)
            .await
            .unwrap_or_else(|e| panic!("upload {name}: {e:?}"));
        let conversion = svc.adl14_convert_to_adl2(id).await.expect("it converts");
        let root = conversion.roots.first().expect("one converted root");
        svc.template_adl2_upload(&root.adl2)
            .await
            .unwrap_or_else(|e| panic!("store the conversion of {name}: {e:?}"));
    }
}

#[tokio::test]
async fn an_order_without_its_medicine_is_refused_over_the_servers_conversion() {
    let (_db, svc) = crate::fixtures::service().await;
    store_conversions(&svc, &SOURCES).await;
    svc.template_adl2_upload(TEMPLATE)
        .await
        .expect("the template stores");
    refuses_an_order_without_its_medicine(&svc).await;
}

/// The archetypes an order needs to state its daily times.
const TIMING_SOURCES: [&str; 3] = [
    "openEHR-EHR-CLUSTER.therapeutic_direction.v1.adl",
    "openEHR-EHR-CLUSTER.dosage.v2.adl",
    "openEHR-EHR-CLUSTER.timing_daily.v1.adl",
];

const TIMED_ID: &str = "openEHR-EHR-COMPOSITION.t_timed_order.v1.0.0";

/// One definition block of [`timed_template`]: a `kind` of `id` that specialises
/// `parent`, with its definition `body` and a term for each of `codes`.
fn block(kind: &str, id: &str, parent: &str, body: &str, codes: &[&str]) -> String {
    let terms: String = codes
        .iter()
        .map(|code| {
            format!("            [\"{code}\"] = <\n                text = <\"{code}\">\n                description = <\"{code}\">\n            >\n")
        })
        .collect();
    format!(
        "{kind}\n    {id}\n\nspecialize\n    {parent}\n\nlanguage\n    original_language = <[ISO_639-1::en]>\n\ndescription\n    lifecycle_state = <\"unmanaged\">\n    original_author = <\n        [\"name\"] = <\"FerroEHR\">\n    >\n\ndefinition\n    {body}\n\nterminology\n    term_definitions = <\n        [\"en\"] = <\n{terms}        >\n    >\n"
    )
}

/// An encounter with an order whose directions hold a dosage with daily times.
fn timed_template() -> String {
    let rule = format!("\n{}\n", "-".repeat(72));
    [
        block(
            "template (adl_version=2.4.0; rm_release=1.1.0)",
            TIMED_ID,
            "openEHR-EHR-COMPOSITION.encounter.v1",
            "COMPOSITION[at0000.1] matches { content matches { use_archetype INSTRUCTION[at0000.2, openEHR-EHR-INSTRUCTION.medication_order-timed.v1] } }",
            &["at0000.1", "at0000.2"],
        ),
        block(
            "template_overlay",
            "openEHR-EHR-INSTRUCTION.medication_order-timed.v1.0.0",
            "openEHR-EHR-INSTRUCTION.medication_order.v3",
            "INSTRUCTION[at0000.1] matches { /activities[at0001]/description[at0002]/items matches { use_archetype CLUSTER[at0177.1, openEHR-EHR-CLUSTER.therapeutic_direction-timed.v1] } }",
            &["at0000.1", "at0177.1"],
        ),
        block(
            "template_overlay",
            "openEHR-EHR-CLUSTER.therapeutic_direction-timed.v1.0.0",
            "openEHR-EHR-CLUSTER.therapeutic_direction.v1",
            "CLUSTER[at0000.1] matches { items matches { use_archetype CLUSTER[at0176.1, openEHR-EHR-CLUSTER.dosage-timed.v1] } }",
            &["at0000.1", "at0176.1"],
        ),
        block(
            "template_overlay",
            "openEHR-EHR-CLUSTER.dosage-timed.v1.0.0",
            "openEHR-EHR-CLUSTER.dosage.v2",
            "CLUSTER[at0000.1] matches { items matches { use_archetype CLUSTER[at0037.1, openEHR-EHR-CLUSTER.timing_daily.v1] } }",
            &["at0000.1", "at0037.1"],
        ),
    ]
    .join(&rule)
}

/// Doubles the first daily time below `value`, and says whether it found one.
fn double_a_daily_time(value: &mut Value) -> bool {
    match value {
        Value::Object(members) => {
            let timing = members.get("archetype_node_id").and_then(Value::as_str)
                == Some("openEHR-EHR-CLUSTER.timing_daily.v1");
            if timing
                && let Some(items) = members.get_mut("items").and_then(Value::as_array_mut)
                && let Some(at) = items.iter().position(|item| {
                    item.get("archetype_node_id").and_then(Value::as_str) == Some("at0004")
                })
                && let Some(time) = items.get(at).cloned()
            {
                items.insert(at, time);
                return true;
            }
            members.values_mut().any(double_a_daily_time)
        }
        Value::Array(members) => members.iter_mut().any(double_a_daily_time),
        _ => false,
    }
}

/// CKM `timing_daily.v1` states `{0..*}` for "Specific time", which the ADL 2 form
/// leaves to its inference (AOM2 `master04.5` §Occurrences inferencing rules).
#[tokio::test]
async fn an_order_with_two_daily_times_is_stored() {
    let (_db, svc) = crate::fixtures::service().await;
    store_conversions(&svc, &SOURCES).await;
    store_conversions(&svc, &TIMING_SOURCES).await;
    svc.template_adl2_upload(&timed_template())
        .await
        .unwrap_or_else(|e| panic!("the template stores: {e:?}"));
    let wt = svc
        .web_template(TIMED_ID)
        .await
        .expect("the Web Template resolves");
    let mut order = example_composition(&wt, DetailLevel::Complete).expect("the example builds");
    let ehr = new_ehr(&svc).await;
    svc.create_composition(ehr, creation(&order))
        .await
        .unwrap_or_else(|e| panic!("an order with one daily time: {e:?}"));
    assert!(double_a_daily_time(&mut order), "a daily time: {order}");
    svc.create_composition(ehr, creation(&order))
        .await
        .unwrap_or_else(|e| panic!("an order with two daily times: {e:?}"));
}
