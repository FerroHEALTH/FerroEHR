// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The admin existence check against a real `PostgreSQL` (#7367): an EHR the
//! store holds, a restricted one included, exists; one it physically deleted
//! is deleted, with the instant and the request id of the deletion; any other
//! id is unknown. No openEHR spec governs it: our own design.

use ferroehr::ids::EhrId;
use ferroehr::party_binding::policy_mark::TERMINOLOGY;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::system_log::access_context::{RequestOrigin, with_origin};
use serde_json::{Value, json};
use uuid::Uuid;

/// A term of the access control groups.
fn term(code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": TERMINOLOGY },
                "code_string": code } })
}

/// Open settings holding a restriction of the whole EHR.
fn restricted() -> Value {
    let mut deny = term("deny");
    deny["defining_code"]["terminology_id"]["value"] = json!(
        openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE
    );
    json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "default_access": term("open"),
            "directives": [{
                "_type": "ACCESS_DIRECTIVE",
                "name": { "_type": "DV_TEXT", "value": "Restriction" },
                "archetype_node_id": "at0001",
                "kind": term("restriction"),
                "effect": deny,
                "emergency_override": false
            }] })
}

#[tokio::test]
async fn the_check_tells_an_existing_a_deleted_and_an_unknown_ehr_apart() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let kept = crate::fixtures::create_ehr(&svc).await;
    let hidden = crate::fixtures::create_ehr(&svc).await;
    let gone = crate::fixtures::create_ehr(&svc).await;
    let current = svc
        .ehr_object_latest_meta(hidden, ferroehr::service::ehr::object::EhrObject::Access)
        .await
        .expect("the EHR_ACCESS reads")
        .expect("a current EHR_ACCESS version")
        .uid;
    svc.commit_ehr_access_settings(hidden, &current, restricted())
        .await
        .expect("the restriction is committed");
    let origin = RequestOrigin {
        request_id: Some("delete-request-1".to_owned()),
        client_address: None,
    };
    with_origin(origin, svc.admin_ehr_delete(gone))
        .await
        .expect("the EHR is deleted");
    let unknown = EhrId(Uuid::now_v7());

    let before = jiff::Timestamp::now();
    let answer = svc
        .admin_ehr_existence(&[unknown, gone, hidden, kept])
        .await
        .expect("the check");
    let ids: Vec<EhrId> = answer.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [unknown, gone, hidden, kept], "in the order asked");
    assert_eq!(answer[0].1, Existence::Unknown);
    match &answer[1].1 {
        Existence::Deleted {
            at,
            audit_reference,
        } => {
            assert!(*at <= before, "deleted before the check: {at}");
            assert_eq!(audit_reference.as_deref(), Some("delete-request-1"));
        }
        other => panic!("the deleted EHR reads {other:?}"),
    }
    assert_eq!(
        answer[2].1,
        Existence::Exists,
        "a restricted EHR exists, and the check names no restriction"
    );
    assert_eq!(answer[3].1, Existence::Exists);
}
