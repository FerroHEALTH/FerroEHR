// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Release-1.0.2 ordinal shape at the OPT upload, by namespace and under
//! every profile: ITS-XML SPECPR-492 retyped `C_DV_ORDINAL.list` as `ORDINAL`
//! in the AM 1.4 v2-namespace schema on the pinned `specifications-ITS-XML`
//! master (`components/AM/Release-1.4/README.adoc` §Ordinal and scale
//! constraints, #5258).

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
        .expect_err("the pinned v2-namespace schema types the list entry as ORDINAL");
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

// NOTE: ITS-XML SPECPR-492 on the pinned master (#5258); the owner dropped the
// profile split of #6930, so the stable profile refuses the old shape as well.
#[tokio::test]
async fn stable_refuses_the_old_ordinal_shape_in_the_v2_namespace_only() {
    let (_db, svc) = crate::fixtures::service().await;
    let svc = svc.with_spec_profile(SpecProfile::Stable);
    let refused = svc
        .template_adl14_upload(&vital_signs(V2, true))
        .await
        .expect_err("the pinned v2-namespace schema types the list entry as ORDINAL");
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
