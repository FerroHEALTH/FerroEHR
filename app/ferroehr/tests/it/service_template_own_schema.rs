// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An OPT 1.4 document is judged by the schema of its own namespace at the
//! upload, and a stored one is read back whatever that schema says today.
//!
//! The case is a `C_PRIMITIVE_OBJECT` without its `item`: optional in the v1
//! `Archetype.xsd` and in every released v2 one, mandatory on ITS-XML
//! `master` (SPECPR-432).

use ferroehr::config::profile::SpecProfile;
use ferroehr::error::ServiceError;

const V1: &str = "xmlns=\"http://schemas.openehr.org/v1\"";
const V2: &str = "xmlns=\"http://schemas.openehr.org/v2\"";
const TEMPLATE_ID: &str = "Vital Signs Encounter (Composition)";

/// The vendored vital-signs OPT in `namespace`, its first `C_PRIMITIVE_OBJECT`
/// without the `item`.
fn itemless(namespace: &str) -> String {
    let path = format!(
        "{}/../../corpus/fixtures/service/knowledge/{TEMPLATE_ID}.opt",
        env!("CARGO_MANIFEST_DIR")
    );
    let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    assert!(xml.contains(V1), "the fixture is a v1-namespace OPT");
    let xml = xml.replacen(V1, namespace, 1);
    let object = xml
        .find("xsi:type=\"C_PRIMITIVE_OBJECT\"")
        .expect("the fixture constrains a primitive");
    let (head, tail) = xml.split_at(object);
    let (before, rest) = tail.split_once("<item ").expect("the object has an item");
    let (_, after) = rest.split_once("</item>").expect("the item closes");
    format!("{head}{before}{after}")
}

#[tokio::test]
async fn development_refuses_a_missing_item_in_the_v2_namespace_only() {
    let (_db, svc) = crate::fixtures::service().await;
    let svc = svc.with_spec_profile(SpecProfile::Development);
    let refused = svc
        .template_adl14_upload(&itemless(V2))
        .await
        .expect_err("the development v2 schema requires the item");
    let ServiceError::Unprocessable { violation, .. } = &refused else {
        panic!("the missing item is a content refusal, got {refused:?}");
    };
    assert!(
        violation.path().unwrap_or_default().ends_with("/children"),
        "the refusal names the object, got {violation:?}"
    );
    svc.template_adl14_upload(&itemless(V1))
        .await
        .expect("the v1 schema makes the item optional");
}

#[tokio::test]
async fn stable_accepts_a_missing_item_in_the_v2_namespace() {
    let (_db, svc) = crate::fixtures::service().await;
    svc.with_spec_profile(SpecProfile::Stable)
        .template_adl14_upload(&itemless(V2))
        .await
        .expect("no ITS-XML release carries SPECPR-432 yet");
}

#[tokio::test]
async fn a_stored_template_the_upload_refuses_today_still_builds_its_web_template() {
    let (db, svc) = crate::fixtures::service().await;
    let svc = svc.with_spec_profile(SpecProfile::Development);
    let xml = itemless(V2);
    svc.template_adl14_upload(&xml)
        .await
        .expect_err("the upload refuses the document");
    sqlx::query("INSERT INTO template_store (template_id, content) VALUES ($1, $2)")
        .bind(TEMPLATE_ID)
        .bind(&xml)
        .execute(&db.pool())
        .await
        .expect("the template an earlier release stored");
    let web_template = svc
        .web_template(TEMPLATE_ID)
        .await
        .expect("a stored template reads whatever the upload refuses today");
    assert_eq!(web_template.template_id, TEMPLATE_ID);
}
