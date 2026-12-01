// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Release-1.0.2 ordinal shape at the OPT upload, per profile and
//! namespace: ITS-XML SPECPR-492 retyped `C_DV_ORDINAL.list` as `ORDINAL` in
//! the development AM 1.4 v2-namespace schema (`specifications-ITS-XML`
//! `components/AM/Release-1.4/README.adoc` §Ordinal and scale constraints),
//! which no ITS-XML release carries yet.

use ferroehr::config::profile::SpecProfile;
use ferroehr::error::ServiceError;

const V1: &str = "xmlns=\"http://schemas.openehr.org/v1\"";
const V2: &str = "xmlns=\"http://schemas.openehr.org/v2\"";

/// The vendored vital-signs OPT in `namespace`, its first ordinal list entry
/// typed `xsi:type="DV_ORDINAL"` when `old` holds.
fn vital_signs(namespace: &str, old: bool) -> String {
    let path = format!(
        "{}/../../corpus/fixtures/service/knowledge/Vital Signs Encounter (Composition).opt",
        env!("CARGO_MANIFEST_DIR")
    );
    let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    assert!(xml.contains(V1), "the fixture is a v1-namespace OPT");
    let xml = xml.replacen(V1, namespace, 1);
    if !old {
        return xml;
    }
    let ordinal = xml
        .find("xsi:type=\"C_DV_ORDINAL\"")
        .expect("the fixture constrains an ordinal");
    let (head, tail) = xml.split_at(ordinal);
    format!(
        "{head}{}",
        tail.replacen("<list>", "<list xsi:type=\"DV_ORDINAL\">", 1)
    )
}

#[tokio::test]
async fn development_refuses_the_old_ordinal_shape_in_the_v2_namespace_only() {
    let (_db, svc) = crate::fixtures::service().await;
    let svc = svc.with_spec_profile(SpecProfile::Development);
    let refused = svc
        .template_adl14_upload(&vital_signs(V2, true))
        .await
        .expect_err("the development schema types the list entry as ORDINAL");
    let ServiceError::Unprocessable { violation, .. } = &refused else {
        panic!("the old shape is a content refusal, got {refused:?}");
    };
    assert!(
        violation.path().unwrap_or_default().ends_with("/list"),
        "the refusal names the list element, got {violation:?}"
    );
    svc.template_adl14_upload(&vital_signs(V1, true))
        .await
        .expect("the v1 namespace keeps the Release-1.0.2 schema");
}

#[tokio::test]
async fn development_accepts_the_new_ordinal_shape_in_the_v2_namespace() {
    let (_db, svc) = crate::fixtures::service().await;
    svc.with_spec_profile(SpecProfile::Development)
        .template_adl14_upload(&vital_signs(V2, false))
        .await
        .expect("a list entry with no xsi:type is an ORDINAL");
}

#[tokio::test]
async fn stable_accepts_the_old_ordinal_shape_in_the_v2_namespace() {
    let (_db, svc) = crate::fixtures::service().await;
    svc.with_spec_profile(SpecProfile::Stable)
        .template_adl14_upload(&vital_signs(V2, true))
        .await
        .expect("no ITS-XML release carries SPECPR-492 yet");
}
