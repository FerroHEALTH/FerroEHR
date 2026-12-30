// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end service tests for the EHR Extract **export** path (`export_ehrs`
//! / `export_ehr_extracts`) against a real `PostgreSQL` 18 (shared testkit
//! harness).

use crate::fixtures::{find_by_xtype, seed_extract_ehr};
use ferroehr::error::ServiceError;
use ferroehr::error::refusal::{Malformed, Missing};
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use serde_json::{Value, json};

use openehr_rm::v1_2::ehr_extract::common::extract_spec::ExtractSpec;

/// The content items of the (single) chapter of an extract.
fn items(extract: &Value) -> &Vec<Value> {
    extract["chapters"][0]["items"]
        .as_array()
        .expect("chapter items")
}

#[tokio::test]
async fn export_ehrs_carries_every_versioned_object_latest_only() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _status_vo) = seed_extract_ehr(&svc).await;

    let exported = svc.export_ehr(ehr, &Unscoped).await.expect("export_ehr");
    let extract = &exported;

    // EXTRACT envelope.
    assert_eq!(extract["_type"], json!("EXTRACT"));
    assert_eq!(extract["sequence_nr"], json!(1));
    assert_eq!(
        extract["chapters"][0]["_type"],
        json!("EXTRACT_ENTITY_CHAPTER"),
        "the EHR is one entity chapter (RM ehr_extract master04 §The Manifest)"
    );
    assert_eq!(
        extract["chapters"][0]["extract_id_key"],
        json!(ehr.to_string())
    );
    assert!(
        extract["system_id"]["value"].is_string(),
        "EXTRACT.system_id is a HIER_OBJECT_ID"
    );

    // All three versioned objects present as primary content items.
    for xtype in [
        "X_VERSIONED_EHR_STATUS",
        "X_VERSIONED_EHR_ACCESS",
        "X_VERSIONED_FOLDER",
    ] {
        let item =
            find_by_xtype(extract, xtype).unwrap_or_else(|| panic!("extract must contain {xtype}"));
        assert_eq!(item["_type"], json!("OPENEHR_CONTENT_ITEM"));
        assert_eq!(item["is_primary"], json!(true), "{xtype} is primary");
    }

    // EHR_STATUS: two stored versions, latest only in the extract.
    let status_x = &find_by_xtype(extract, "X_VERSIONED_EHR_STATUS").unwrap()["item"];
    assert_eq!(
        status_x["total_version_count"],
        json!(2),
        "create + update = two versions stored"
    );
    assert_eq!(
        status_x["extract_version_count"],
        json!(1),
        "latest-only default includes one version"
    );
    let versions = status_x["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["_type"], json!("ORIGINAL_VERSION"));

    // Canonical-JSON faithfulness: the exported version data is byte-equal to
    // the read surface's current EHR_STATUS — one shape since commit-time uid
    // stamping (#439).
    let current = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read");
    assert_eq!(
        versions[0]["data"], current,
        "exported EHR_STATUS data must match the stored canonical content"
    );
    assert_eq!(
        versions[0]["data"]["is_modifiable"],
        json!(false),
        "latest EHR_STATUS reflects the update (is_modifiable = false)"
    );
}

#[tokio::test]
async fn export_ehr_extracts_honours_item_list_and_all_versions() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, status_vo) = seed_extract_ehr(&svc).await;

    // Request only the EHR_STATUS version container, all versions, with revision
    // history.
    let spec: ExtractSpec = openehr_its::json::from_canonical_value(&json!({
        "_type": "EXTRACT_SPEC",
        "version_spec": {
            "_type": "EXTRACT_VERSION_SPEC",
            "include_all_versions": true,
            "include_revision_history": true,
            "include_data": true
        },
        "manifest": {
            "_type": "EXTRACT_MANIFEST",
            "entities": [ {
                "_type": "EXTRACT_ENTITY_MANIFEST",
                "extract_id_key": ehr.to_string(),
                "ehr_id": ehr.to_string(),
                "other_ids": [],
                "item_list": [ {
                    "_type": "OBJECT_REF",
                    "namespace": "local",
                    "type": "VERSIONED_EHR_STATUS",
                    "id": { "_type": "HIER_OBJECT_ID", "value": status_vo }
                } ]
            } ]
        },
        "extract_type": {
            "_type": "DV_CODED_TEXT",
            "value": "openehr-ehr",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "openehr-ehr"
            }
        },
        "include_multimedia": true,
        "priority": 0,
        "link_depth": 0,
        "criteria": []
    }))
    .expect("EXTRACT_SPEC");

    let exported = svc
        .export_ehr_extracts(spec, &Unscoped)
        .await
        .expect("export_ehr_extracts");
    let extract = &exported;

    // Only the requested EHR_STATUS container is in the extract.
    let its = items(extract);
    assert_eq!(its.len(), 1, "item_list restricts to one content item");
    let status_x =
        &find_by_xtype(extract, "X_VERSIONED_EHR_STATUS").expect("EHR_STATUS present")["item"];

    // All versions included, plus the full revision history.
    assert_eq!(status_x["total_version_count"], json!(2));
    assert_eq!(status_x["extract_version_count"], json!(2));
    let versions = status_x["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 2);
    assert_eq!(
        versions[0]["data"]["is_modifiable"],
        json!(true),
        "v1 is the original (modifiable)"
    );
    assert_eq!(
        versions[1]["data"]["is_modifiable"],
        json!(false),
        "v2 is the update (is_modifiable = false)"
    );

    let history = &status_x["revision_history"];
    assert_eq!(history["_type"], json!("REVISION_HISTORY"));
    assert_eq!(
        history["items"].as_array().expect("history items").len(),
        2,
        "revision history has one item per version"
    );
}

#[tokio::test]
async fn export_ehrs_unknown_ehr_is_ehr_id_does_not_exist() {
    let (_db, svc) = crate::fixtures::service().await;
    let err = svc
        .export_ehr(ferroehr::ids::EhrId(uuid::Uuid::now_v7()), &Unscoped)
        .await
        .expect_err("unknown EHR must fail");
    assert!(matches!(&err, ServiceError::NotFound(r) if r.kind == Missing::Ehr));
}

/// A1 rm-ehr-extract: `EXTRACT_SPEC.extract_type` must come from the extract
/// content type group; `include_multimedia` = false strips inline `DV_MULTIMEDIA`
/// data from exported versions (master09 §Creation Semantics); an
/// `EXTRACT_CONTENT_ITEM` that is masked yet carries an item violates
/// `Item_validity` on import (`extract_content_item.adoc`).
#[tokio::test]
async fn extract_spec_flags_are_honoured() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _status_vo) = seed_extract_ehr(&svc).await;

    // Bad extract_type → precondition.
    let mut spec = json!({
        "_type": "EXTRACT_SPEC",
        "version_spec": { "_type": "EXTRACT_VERSION_SPEC",
            "include_all_versions": false, "include_revision_history": false,
            "include_data": true },
        "manifest": { "_type": "EXTRACT_MANIFEST", "entities": [ {
            "_type": "EXTRACT_ENTITY_MANIFEST",
            "extract_id_key": ehr.to_string(), "ehr_id": ehr.to_string(),
            "other_ids": [] } ] },
        "extract_type": { "_type": "DV_CODED_TEXT", "value": "bogus",
            "defining_code": { "_type": "CODE_PHRASE", "code_string": "bogus",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } },
        "include_multimedia": true, "priority": 0, "link_depth": 0
    });
    let err = svc
        .export_ehr_extracts(
            openehr_its::json::from_canonical_value(&spec).expect("spec"),
            &Unscoped,
        )
        .await
        .expect_err("an extract_type outside the group must be rejected");
    assert!(
        err.message().contains("extract content type"),
        "{}",
        err.message()
    );

    // …but the accepted set may not be NARROWER than the codes the RM itself
    // names: `master04-common_package.adoc` §Content Criteria Specification
    // lists `openehr-ehr`, `openehr-demographic`, `openehr-synchronisation`,
    // `openehr-generic` and `generic-emr` by example, so refusing one of them
    // would be refusing what must be accepted.
    for named in [
        "openehr-ehr",
        "openehr-demographic",
        "openehr-synchronisation",
        "openehr-generic",
        "generic-emr",
        "other",
    ] {
        spec["extract_type"]["defining_code"]["code_string"] = json!(named);
        svc.export_ehr_extracts(
            openehr_its::json::from_canonical_value(&spec).expect("spec"),
            &Unscoped,
        )
        .await
        .unwrap_or_else(|e| panic!("extract_type {named:?} must be accepted: {}", e.message()));
    }

    // TERM `SupportTerminology/master03-terminology.adoc` §Vocabularies binds
    // the attribute to the `extract_content_type` group (803 "openEHR EHR" …
    // 808 "other"), so every group member coded in the openEHR terminology
    // must be accepted too.
    for term_coded in ["803", "804", "805", "806", "807", "808"] {
        spec["extract_type"]["defining_code"]["code_string"] = json!(term_coded);
        svc.export_ehr_extracts(
            openehr_its::json::from_canonical_value(&spec).expect("spec"),
            &Unscoped,
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "TERM-coded extract_type {term_coded:?} must be accepted: {}",
                e.message()
            )
        });
    }

    // A TERM group code under a FOREIGN terminology id is not a group member:
    // the openEHR concept codes are meaningful only in the openehr
    // terminology, and "803" is no RM-named token either.
    spec["extract_type"]["defining_code"]["code_string"] = json!("803");
    spec["extract_type"]["defining_code"]["terminology_id"]["value"] = json!("SNOMED-CT");
    svc.export_ehr_extracts(
        openehr_its::json::from_canonical_value(&spec).expect("spec"),
        &Unscoped,
    )
    .await
    .expect_err("a foreign-terminology 803 must be rejected");
    spec["extract_type"]["defining_code"]["terminology_id"]["value"] = json!("openehr");

    // Valid type + include_multimedia = false → exported bodies carry no
    // inline DV_MULTIMEDIA data.
    spec["extract_type"]["defining_code"]["code_string"] = json!("openehr-ehr");
    spec["include_multimedia"] = json!(false);
    let exported = svc
        .export_ehr_extracts(
            openehr_its::json::from_canonical_value(&spec).expect("spec"),
            &Unscoped,
        )
        .await
        .expect("export");
    let wire = serde_json::to_string(&exported).unwrap();
    assert!(
        !wire.contains("\"data\":\"") || !wire.contains("DV_MULTIMEDIA"),
        "no inline multimedia data may remain when include_multimedia = false"
    );

    // Masked-with-item violates Item_validity on import.
    let mut extract = exported;
    extract["chapters"][0]["items"][0]["is_masked"] = json!(true);
    let err = svc
        .import_ehr(
            Some(ferroehr::ids::EhrId(uuid::Uuid::now_v7())),
            openehr_its::json::from_canonical_value::<openehr_rm::prelude::Extract>(&extract)
                .expect("extract"),
            &Unscoped,
        )
        .await
        .expect_err("masked item carrying content must be rejected");
    assert!(err.message().contains("Item_validity"), "{}", err.message());
}

/// The `EXTRACT_SPEC` skeleton the criteria tests share: one entity, no
/// `item_list`, the given criteria list (RM `ehr_extract`
/// `master04-common_package.adoc` §`EXTRACT_SPEC` — criteria "defines in the
/// form of generic queries … which items are to be retrieved from each
/// entity's record").
fn criteria_spec(ehr: &str, criteria: &Value) -> ExtractSpec {
    openehr_its::json::from_canonical_value(&json!({
        "_type": "EXTRACT_SPEC",
        "version_spec": {
            "_type": "EXTRACT_VERSION_SPEC",
            "include_all_versions": false,
            "include_revision_history": false,
            "include_data": true
        },
        "manifest": {
            "_type": "EXTRACT_MANIFEST",
            "entities": [ {
                "_type": "EXTRACT_ENTITY_MANIFEST",
                "extract_id_key": ehr,
                "ehr_id": ehr,
                "other_ids": []
            } ]
        },
        "extract_type": {
            "_type": "DV_CODED_TEXT",
            "value": "openehr-ehr",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "openehr-ehr"
            }
        },
        "include_multimedia": true,
        "priority": 0,
        "link_depth": 0,
        "criteria": criteria
    }))
    .expect("EXTRACT_SPEC")
}

/// #1736 — `EXTRACT_SPEC.criteria` selects the primary set: an AQL criterion
/// whose rows identify the `EHR_STATUS` version container yields an extract
/// carrying exactly that container, not the whole EHR (master04
/// §`EXTRACT_SPEC`: criteria define "which items are to be retrieved";
/// "Query expressions use variables such as $ehr to mean the current EHR").
#[tokio::test]
async fn criteria_select_the_primary_set_ehr_bound() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _status_vo) = seed_extract_ehr(&svc).await;

    let spec = criteria_spec(
        &ehr.to_string(),
        &json!([{
            "_type": "DV_PARSABLE",
            "value": "SELECT s/uid/value FROM EHR e CONTAINS EHR_STATUS s",
            "formalism": "AQL"
        }]),
    );
    let exported = svc
        .export_ehr_extracts(spec, &Unscoped)
        .await
        .expect("criteria-driven export");
    let its = items(&exported);
    assert_eq!(
        its.len(),
        1,
        "the criterion selects exactly the EHR_STATUS container: {its:#?}"
    );
    assert!(
        find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS").is_some(),
        "the selected container is the EHR_STATUS"
    );
}

/// #1736, refusal twin (a): a criterion in a formalism this service does not
/// evaluate is a typed precondition refusal — never a silent skip or a silent
/// whole-EHR over-export.
#[tokio::test]
async fn criteria_in_a_foreign_formalism_are_refused() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _status_vo) = seed_extract_ehr(&svc).await;

    let spec = criteria_spec(
        &ehr.to_string(),
        &json!([{ "_type": "DV_PARSABLE", "value": "irrelevant", "formalism": "xquery" }]),
    );
    let err = svc
        .export_ehr_extracts(spec, &Unscoped)
        .await
        .expect_err("a non-AQL criteria formalism must be refused");
    assert!(matches!(&err, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    assert!(
        err.message().contains("formalism"),
        "the refusal names the formalism: {}",
        err.message()
    );
}

/// #1736, refusal twin (b): a criterion that does not parse as AQL is a typed
/// precondition refusal naming the criterion index.
#[tokio::test]
async fn criteria_that_do_not_parse_as_aql_are_refused() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _status_vo) = seed_extract_ehr(&svc).await;

    let spec = criteria_spec(
        &ehr.to_string(),
        &json!([{ "_type": "DV_PARSABLE", "value": "THIS IS NOT AQL", "formalism": "aql" }]),
    );
    let err = svc
        .export_ehr_extracts(spec, &Unscoped)
        .await
        .expect_err("an unparseable AQL criterion must be refused");
    assert!(matches!(&err, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition));
    assert!(
        err.message().contains("criteria[0]"),
        "the refusal names the criterion: {}",
        err.message()
    );
}

/// An EXTRACT's criteria run aimed at the one EHR the request names, which is
/// no population query, so an EHR whose `EHR_STATUS.is_queryable` is false
/// still yields its primary set (#4247; RM `org.openehr.rm.ehr.ehr_status.adoc`:
/// "True if this EHR should be included in population queries").
#[tokio::test]
async fn criteria_select_from_a_non_queryable_ehr() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, _status_vo) = seed_extract_ehr(&svc).await;
    crate::fixtures::set_not_queryable(&svc, ehr).await;

    let spec = criteria_spec(
        &ehr.to_string(),
        &json!([{
            "_type": "DV_PARSABLE",
            "value": "SELECT s/uid/value FROM EHR e CONTAINS EHR_STATUS s",
            "formalism": "AQL"
        }]),
    );
    let exported = svc
        .export_ehr_extracts(spec, &Unscoped)
        .await
        .expect("criteria-driven export");
    assert!(
        find_by_xtype(&exported, "X_VERSIONED_EHR_STATUS").is_some(),
        "the criterion still selects the EHR_STATUS container"
    );
}

/// An empty `item_list`, and empty `criteria` where no `item_list` stands, name
/// nothing to include and are refused; both left out export the whole record, and
/// beside an `item_list` the criteria decide nothing.
#[tokio::test]
async fn an_empty_list_of_what_to_include_is_refused() {
    let (_db, svc) = crate::fixtures::service().await;
    let (ehr, status_vo) = seed_extract_ehr(&svc).await;
    let mut plain =
        openehr_its::json::to_canonical_value(&criteria_spec(&ehr.to_string(), &json!([])));
    // The canonical form leaves an empty list out, and a sender may write one.
    plain["criteria"] = json!([]);
    let whole = |mut spec: Value| {
        spec.as_object_mut()
            .expect("an EXTRACT_SPEC")
            .remove("criteria");
        spec
    };
    let listing = |mut spec: Value, items: Value| {
        spec["manifest"]["entities"][0]["item_list"] = items;
        spec
    };
    let export = async |spec: Value| {
        let spec: ExtractSpec =
            openehr_its::json::from_canonical_value(&spec).expect("an EXTRACT_SPEC");
        svc.export_ehr_extracts(spec, &Unscoped).await
    };
    for (spec, attribute) in [
        (plain.clone(), "EXTRACT_SPEC.criteria"),
        (listing(whole(plain.clone()), json!([])), "item_list"),
        (listing(plain.clone(), json!([])), "item_list"),
    ] {
        let refused = export(spec).await.expect_err("an empty list is refused");
        assert!(
            matches!(&refused, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition)
                && refused.message().contains(attribute),
            "{attribute}: {}",
            refused.message()
        );
    }
    let all = export(whole(plain.clone()))
        .await
        .expect("the whole record");
    assert!(items(&all).len() > 1, "{all:#?}");
    let named = json!([{
        "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_EHR_STATUS",
        "id": { "_type": "HIER_OBJECT_ID", "value": status_vo }
    }]);
    let one = export(listing(plain, named))
        .await
        .expect("one container by its uid");
    assert_eq!(items(&one).len(), 1, "{one:#?}");
}
