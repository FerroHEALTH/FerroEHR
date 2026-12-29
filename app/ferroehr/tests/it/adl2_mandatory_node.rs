// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A medication order without its medicine is refused at the commit, over a
//! real PostgreSQL 19 (shared testkit harness).
//!
//! The CKM `medication_order` states no occurrences for `ELEMENT[at0070]`,
//! "Medication item", which ADL 1.4 reads as `{1..1}` (`ADL1.4/master05-cadl.adoc`
//! §Occurrences). The bound holds whether the template stands on the server's
//! own conversion of the archetype or is an operational template that a client
//! built over the archetype as published.

use std::path::Path;

use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_adl::print::print;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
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

#[tokio::test]
async fn an_order_without_its_medicine_is_refused_over_the_servers_conversion() {
    let (_db, svc) = crate::fixtures::service().await;
    for name in SOURCES {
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
    svc.template_adl2_upload(TEMPLATE)
        .await
        .expect("the template stores");
    refuses_an_order_without_its_medicine(&svc).await;
}

#[tokio::test]
async fn an_order_without_its_medicine_is_refused_over_a_template_built_from_published_archetypes()
{
    let mut repo = ArchetypeRepository::default();
    for name in SOURCES {
        repo.insert(parse_artefact(&ckm(name), Dialect::Adl14).expect("the source parses as 1.4"));
    }
    let template = parse_artefact(TEMPLATE, Dialect::Adl2).expect("the template parses");
    let opt = create_opt(&template, &repo).expect("the operational template builds");
    let printed = print(&Archetype::AuthoredArchetype(Box::new(
        AuthoredArchetype::OperationalTemplate(Box::new(opt.template)),
    )))
    .expect("the operational template prints");

    let (_db, svc) = crate::fixtures::service().await;
    svc.template_adl2_upload(&printed)
        .await
        .expect("the operational template stores");
    refuses_an_order_without_its_medicine(&svc).await;
}
