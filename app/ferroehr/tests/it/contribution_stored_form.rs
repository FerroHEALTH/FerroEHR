// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stored form of a CONTRIBUTION member (#6003): an unsigned member is
//! stored as its typed canonical rendering, the bytes the direct commit of the
//! same COMPOSITION stores, and a member its client signed keeps the bytes it
//! was received as, so that signature still covers them. No openEHR spec
//! governs the stored form beyond canonical JSON: our own design.

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use serde_json::{Value, json};

use crate::fixtures::{commit_audit, composition, first_version_uid, uv, vo_of};
use crate::whole_repository::WholeRepository as _;

/// `value` without the `_type` of every object whose slot declares one
/// concrete type, the members a client may leave out.
fn without_implied_types(value: &mut Value) {
    const IMPLIED: [&str; 4] = [
        "ARCHETYPED",
        "ARCHETYPE_ID",
        "CODE_PHRASE",
        "TERMINOLOGY_ID",
    ];
    match value {
        Value::Object(map) => {
            if map
                .get("_type")
                .and_then(Value::as_str)
                .is_some_and(|t| IMPLIED.contains(&t))
            {
                map.shift_remove("_type");
            }
            map.values_mut().for_each(without_implied_types);
        }
        Value::Array(items) => items.iter_mut().for_each(without_implied_types),
        _ => {}
    }
}

/// A CONTRIBUTION of one creation member carrying `data`, signed by its
/// client with `signature` when one is given.
fn contribution(data: &Value, signature: Option<&str>) -> Value {
    let mut member = json!({
        "data": data,
        "lifecycle_state": crate::fixtures::lifecycle("532"),
        "commit_audit": commit_audit("249", "creation", "T"),
    });
    if let Some(signature) = signature {
        member["signature"] = json!(signature);
    }
    json!({ "versions": [member], "audit": commit_audit("249", "creation", "T") })
}

/// The stored body of the COMPOSITION `vo` of `ehr_id` as the JSON read
/// serves it, without its version `uid`, in its stored member order.
async fn stored(svc: &FerroEhrService, ehr_id: EhrId, vo: &str) -> (String, Value) {
    let read = svc
        .read_composition_raw(
            ehr_id,
            ferroehr::ids::VoId(vo.parse().expect("a vo uuid")),
            None,
        )
        .await
        .expect("the composition reads");
    let mut body = read.body.into_value().expect("the stored body is JSON");
    body.as_object_mut().expect("an object").shift_remove("uid");
    (serde_json::to_string(&body).expect("serializes"), body)
}

/// An unsigned member that leaves out the `_type` its slots imply stores the
/// bytes the direct commit of the same COMPOSITION stores.
#[tokio::test]
async fn an_unsigned_member_stores_what_the_direct_commit_stores() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let mut sent = composition("obs");
    without_implied_types(&mut sent);
    let resp = svc
        .create_ehr_contribution(ehr_id, contribution(&sent, None))
        .await
        .expect("the contribution commits");
    let via_contribution = first_version_uid(&resp.body);
    let direct = svc
        .create_composition(ehr_id, uv(&composition("obs"), "249", None))
        .await
        .expect("the direct commit")
        .vo_id
        .0
        .to_string();
    let (contributed, _) = stored(&svc, ehr_id, vo_of(&via_contribution)).await;
    let (committed, _) = stored(&svc, ehr_id, &direct).await;
    assert_eq!(contributed, committed);
    assert!(
        contributed.contains(r#""_type":"CODE_PHRASE""#),
        "{contributed}"
    );
}

/// A member its client signed keeps the bytes it was received as, and its
/// signature is stored verbatim, so the signature still covers what is served.
#[tokio::test]
async fn a_signed_member_keeps_its_received_bytes() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let mut sent = composition("signed");
    without_implied_types(&mut sent);
    let resp = svc
        .create_ehr_contribution(ehr_id, contribution(&sent, Some("client-signature")))
        .await
        .expect("the contribution commits");
    let ovid = first_version_uid(&resp.body);
    let (_, body) = stored(&svc, ehr_id, vo_of(&ovid)).await;
    assert_eq!(body, sent);
    assert_eq!(
        serde_json::to_string(&body).unwrap(),
        serde_json::to_string(&sent).unwrap(),
        "the member order is the client's"
    );
    let envelope = svc
        .composition_version_envelope(ehr_id, ovid.parse().expect("ovid"))
        .await
        .expect("the version reads");
    assert_eq!(envelope.body["signature"], "client-signature");
    let mut data = envelope.body["data"].clone();
    data.as_object_mut().expect("an object").shift_remove("uid");
    assert_eq!(
        openehr_rm::v1_2::common::change_control::version_impl::canonical_form_of_json_with_data(
            &json!({}),
            &data
        )
        .unwrap(),
        openehr_rm::v1_2::common::change_control::version_impl::canonical_form_of_json_with_data(
            &json!({}),
            &sent
        )
        .unwrap(),
        "the signed content is the received content"
    );
}

/// A `DISTINCT` compares an object as it is stored, so the bytes a signature covers
/// count too: an OBSERVATION signed without the `_type` its slots imply is a value
/// beside the same one sent plainly, and one signed with them is not.
///
/// No openEHR text says when two objects are equal (QUERY master03 §DISTINCT): our own
/// design.
#[tokio::test]
async fn a_signed_object_without_its_implied_types_is_a_value_of_its_own() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let whole = crate::fixtures::observation_composition("signed", 120.0);
    let mut short = whole.clone();
    without_implied_types(&mut short);
    assert_ne!(short["content"], whole["content"]);

    for (sent, signature, values) in [
        (&whole, None, 1),
        (&whole, Some("client-signature"), 1),
        (&short, None, 1),
        (&short, Some("client-signature"), 2),
    ] {
        svc.create_ehr_contribution(ehr_id, contribution(sent, signature))
            .await
            .expect("the contribution commits");
        for (cells, expected) in [
            ("COUNT(DISTINCT o)", json!([[values]])),
            ("DISTINCT o", json!(values)),
        ] {
            let answered = svc
                .execute_aql(
                    &format!("SELECT {cells} FROM EHR e CONTAINS OBSERVATION o"),
                    None,
                    &ferroehr::service::query::request::AqlQueryRequest::default(),
                )
                .await
                .expect("the query answers")
                .result_set
                .to_value()
                .expect("the rows render")["rows"]
                .clone();
            let found = if cells == "DISTINCT o" {
                json!(answered.as_array().map(Vec::len))
            } else {
                answered
            };
            assert_eq!(found, expected, "{cells} after {signature:?}");
        }
    }
}

/// An archive carries every stored version, one whose interval lacks
/// `lower_unbounded` and `upper_unbounded` included, in both export formats: the
/// XML one types each version, and a refusal there would end the whole export.
#[tokio::test]
async fn a_stored_interval_without_its_flags_is_exported() {
    use ferroehr::service::admin::types::{ExportFormat, ExportSpec};
    let (_db, _pool, svc) = crate::admin_fixture::repository().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let mut sent = composition("interval");
    let phrase = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code })
    };
    let limit =
        |magnitude: f64| json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" });
    sent["content"] = json!([{
        "_type": "ADMIN_ENTRY",
        "name": { "_type": "DV_TEXT", "value": "Admin" },
        "archetype_node_id": "openEHR-EHR-ADMIN_ENTRY.admin.v1",
        "language": phrase("ISO_639-1", "en"),
        "encoding": phrase("IANA_character-sets", "UTF-8"),
        "subject": { "_type": "PARTY_SELF" },
        "data": { "_type": "ITEM_TREE",
            "name": { "_type": "DV_TEXT", "value": "Tree" },
            "archetype_node_id": "at0001",
            "items": [{ "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": "Range" },
                "archetype_node_id": "at0002",
                "value": { "_type": "DV_INTERVAL", "lower": limit(1.0), "upper": limit(2.0) } }] }
    }]);
    let mut incomplete = contribution(&sent, None);
    incomplete["versions"][0]["lifecycle_state"] = crate::fixtures::lifecycle("553");
    let resp = svc
        .create_ehr_contribution(ehr_id, incomplete)
        .await
        .expect("an incomplete member commits");
    let (_, body) = stored(&svc, ehr_id, vo_of(&first_version_uid(&resp.body))).await;
    assert_eq!(body, sent, "it is stored as it was sent");

    for logical_format in [None, Some(ExportFormat::OpenehrCanonicalXml)] {
        let dir = crate::admin_fixture::archive_dir();
        let spec = ExportSpec {
            logical_format,
            compression_format: None,
            segment_split_size: 1024,
        };
        let reports = svc.export_ehrs(dir.clone(), spec).await.expect("export");
        assert!(reports.is_empty(), "{reports:?}");
        let (_target_db, _target_pool, target) = crate::admin_fixture::repository().await;
        let reports = target.load_ehrs(dir.clone()).await.expect("load");
        assert!(reports.is_empty(), "{reports:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A draft that lacks a value the XML schema demands has no XML form (RM common
/// master06 §Incomplete Content), so the XML archive holds its canonical JSON,
/// and is written and loaded whole.
#[tokio::test]
async fn a_draft_without_its_composer_is_exported_as_xml_and_loaded() {
    let (_db, _pool, svc) = crate::admin_fixture::repository().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let mut sent = composition("half filled");
    sent.as_object_mut().expect("an object").remove("composer");
    let mut draft = contribution(&sent, None);
    draft["versions"][0]["lifecycle_state"] = crate::fixtures::lifecycle("553");
    let resp = svc
        .create_ehr_contribution(ehr_id, draft)
        .await
        .expect("a draft may lack its composer");
    let uid = first_version_uid(&resp.body);
    let dir = exported_as_xml(&svc).await;
    let (_target_db, _target_pool, target) = crate::admin_fixture::repository().await;
    let reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert!(reports.is_empty(), "{reports:?}");
    let _ = std::fs::remove_dir_all(&dir);
    let (_, body) = stored(&target, ehr_id, vo_of(&uid)).await;
    assert_eq!(body, sent, "the draft is loaded as it was");
}

/// The location of an archive of the whole repository of `svc` as canonical XML.
async fn exported_as_xml(svc: &FerroEhrService) -> String {
    use ferroehr::service::admin::types::{ExportFormat, ExportSpec};
    let dir = crate::admin_fixture::archive_dir();
    let spec = ExportSpec {
        logical_format: Some(ExportFormat::OpenehrCanonicalXml),
        compression_format: None,
        segment_split_size: 1024,
    };
    let reports = svc.export_ehrs(dir.clone(), spec).await.expect("export");
    assert!(reports.is_empty(), "{reports:?}");
    dir
}

/// v6.0.0-rc17 stored a draft whose `EVENT.data` names no class and one that
/// holds a wrong value beside a missing one, which are refused now. Neither
/// ends the XML archive of the repository, and both are loaded from it.
#[tokio::test]
async fn a_draft_an_earlier_candidate_stored_does_not_end_the_xml_archive() {
    let (_db, pool, svc) = crate::admin_fixture::repository().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let mut unnamed = composition("half filled");
    unnamed["content"] = json!([{ "_type": "OBSERVATION", "archetype_node_id": "at0001",
        "data": { "_type": "HISTORY", "archetype_node_id": "at0002", "events": [
            { "_type": "POINT_EVENT", "archetype_node_id": "at0003",
                "data": { "archetype_node_id": "at0004" } }] } }]);
    let mut wrong = composition("half filled");
    wrong["content"] = json!([{ "_type": "EVALUATION", "archetype_node_id": "at0001",
        "data": { "_type": "ITEM_TREE", "archetype_node_id": "at0002", "items": [
            { "_type": "ELEMENT", "archetype_node_id": "at0003",
                "value": { "_type": "DV_QUANTITY", "magnitude": 5.0,
                    "magnitude_status": "bogus" } }] } }]);
    let mut held = Vec::new();
    for old in [unnamed, wrong] {
        let mut draft = contribution(&composition("half filled"), None);
        draft["versions"][0]["lifecycle_state"] = crate::fixtures::lifecycle("553");
        let resp = svc
            .create_ehr_contribution(ehr_id, draft.clone())
            .await
            .expect("a draft");
        let uid = first_version_uid(&resp.body);
        draft["versions"][0]["data"] = old.clone();
        assert!(
            svc.create_ehr_contribution(ehr_id, draft).await.is_err(),
            "{old} is refused now"
        );
        let vo: uuid::Uuid = vo_of(&uid).parse().expect("a vo uuid");
        let replaced = sqlx::query("UPDATE version SET body = $1 WHERE vo_id = $2")
            .bind(ferroehr::storage::gzip::deflate(old.to_string().as_bytes()))
            .bind(vo)
            .execute(&pool)
            .await
            .expect("the stored body is replaced");
        assert_eq!(replaced.rows_affected(), 1);
        held.push((uid, old));
    }
    let dir = exported_as_xml(&svc).await;
    let (_target_db, _target_pool, target) = crate::admin_fixture::repository().await;
    let reports = target.load_ehrs(dir.clone()).await.expect("load");
    assert!(reports.is_empty(), "{reports:?}");
    let _ = std::fs::remove_dir_all(&dir);
    for (uid, old) in held {
        let (_, body) = stored(&target, ehr_id, vo_of(&uid)).await;
        assert_eq!(body, old, "the draft is loaded as it was");
    }
}
