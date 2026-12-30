// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The settings of a marked record as each reader is served them, against a
//! real `PostgreSQL` 18 (#6165): the subject and the controller read the
//! `EHR_ACCESS` whole, a representative named a gate-keeper reads it without
//! the marking and with no signature on a version, in the object reads, the
//! versioned reads, the CONTRIBUTION, the EHR Extract and AQL (draft access
//! control, The Decision Procedure, Reading and Writing the Settings,
//! item 3).

use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};

use crate::service_ehr_access::{
    Caller, administrator, as_caller, excluding, kept, marked, representative, setup, subject,
    write,
};

/// A record whose settings name the subject and the guardian gate-keepers
/// and whose marking the controller set to `R`, with the CONTRIBUTION that
/// set it.
async fn marked_record() -> (
    testkit::TestDb,
    FerroEhrService,
    EhrId,
    uuid::Uuid,
    uuid::Uuid,
) {
    let (db, svc, ehr_id, guardian) = setup().await;
    let contribution = write(
        &svc,
        ehr_id,
        &administrator(),
        1,
        &marked(kept(guardian), "R"),
    )
    .await
    .expect("the controller marks the record");
    let contribution = contribution.parse().expect("a uuid");
    (db, svc, ehr_id, guardian, contribution)
}

/// The readers: who they are, the caller, and whether they read the
/// settings whole.
fn readers(guardian: uuid::Uuid) -> [(&'static str, Caller, bool); 3] {
    [
        ("the controller", administrator(), true),
        ("the subject", subject(), true),
        ("the guardian", representative(guardian), false),
    ]
}

/// Whether `settings` carry the marking, asserting they still name their
/// gate-keepers.
fn carries_marking(settings: &Value, at: &str) -> bool {
    assert!(
        settings.get("gate_keepers").is_some(),
        "{at}: the gate-keepers are served: {settings}"
    );
    settings.get("marking").is_some()
}

/// The object reads and the versioned reads: whole to the subject and the
/// controller, and to the guardian without the marking, with no signature on
/// a version and the response marked redacted.
#[tokio::test]
async fn a_representative_reads_the_settings_without_the_marking() {
    let (_db, svc, ehr_id, guardian, _) = marked_record().await;
    for (who, caller, whole) in readers(guardian) {
        let current = as_caller(&caller, svc.ehr_object(ehr_id, EhrObject::Access, None))
            .await
            .expect("the EHR_ACCESS reads");
        assert_eq!(
            carries_marking(&current.body["settings"], who),
            whole,
            "{who}: the current object"
        );
        let meta = current.meta.expect("the version metadata");
        assert_eq!(
            meta.redacted, !whole,
            "{who}: the object is marked redacted"
        );
        let (vo, version) = meta.uid.split_once("::").expect("an OBJECT_VERSION_ID");
        let vo = VoId(vo.parse().expect("a uuid"));
        let tree = version.rsplit("::").next().expect("a version tree id");
        let at_version = as_caller(
            &caller,
            svc.ehr_object_at_version(ehr_id, EhrObject::Access, vo, tree),
        )
        .await
        .expect("the version reads");
        assert_eq!(
            carries_marking(&at_version.body["settings"], who),
            whole,
            "{who}: the object at its version"
        );
        for envelope in [
            as_caller(
                &caller,
                svc.ehr_object_version_at_time(ehr_id, EhrObject::Access, None),
            )
            .await
            .expect("the latest VERSION reads"),
            as_caller(
                &caller,
                svc.ehr_object_version_envelope(ehr_id, EhrObject::Access, vo, tree),
            )
            .await
            .expect("the VERSION reads"),
        ] {
            assert_eq!(
                carries_marking(&envelope.body["data"]["settings"], who),
                whole,
                "{who}: the VERSION"
            );
            assert_eq!(
                envelope.body.get("signature").is_some(),
                whole,
                "{who}: the VERSION's signature: {}",
                envelope.body
            );
            assert_eq!(
                envelope.meta.as_ref().is_some_and(|meta| meta.redacted),
                !whole,
                "{who}: the VERSION is marked redacted"
            );
        }
    }
}

/// The resolved CONTRIBUTION that set the marking and the EHR Extract serve
/// the guardian the version without its marking and signature.
#[tokio::test]
async fn a_representative_reads_the_contribution_and_the_extract_without_the_marking() {
    let (_db, svc, ehr_id, guardian, contribution) = marked_record().await;
    for (who, caller, whole) in readers(guardian) {
        let read = as_caller(&caller, svc.ehr_contribution(ehr_id, contribution, true))
            .await
            .expect("the CONTRIBUTION reads");
        let version = &read.body["versions"][0];
        assert_eq!(
            carries_marking(&version["data"]["settings"], who),
            whole,
            "{who}: the CONTRIBUTION"
        );
        assert_eq!(
            version.get("signature").is_some(),
            whole,
            "{who}: signature"
        );
        assert_eq!(read.redacted, !whole, "{who}: the CONTRIBUTION is redacted");

        let exported = as_caller(&caller, svc.export_ehr(ehr_id, &Unscoped))
            .await
            .expect("the export runs");
        let access = exported["chapters"][0]["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["item"]["_type"] == "X_VERSIONED_EHR_ACCESS")
            .expect("the extract carries the EHR_ACCESS")
            .clone();
        let version = &access["item"]["versions"][0];
        assert_eq!(
            carries_marking(&version["data"]["settings"], who),
            whole,
            "{who}: the extract"
        );
        assert_eq!(
            version.get("signature").is_some(),
            whole,
            "{who}: signature"
        );
        assert_eq!(
            as_caller(&caller, svc.extract_redacts(ehr_id))
                .await
                .expect("the view reads"),
            !whole,
            "{who}: the extract is redacted"
        );
    }
}

/// The outcome of `aql` for `caller`: its rows, or the refusal.
async fn rows(
    svc: &FerroEhrService,
    caller: &Caller,
    aql: &str,
) -> Result<Vec<Value>, ServiceError> {
    let outcome = as_caller(
        caller,
        svc.execute_aql(aql, None, &AqlQueryRequest::default()),
    )
    .await?;
    Ok(
        outcome.result_set.to_value().expect("the RESULT_SET")["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
    )
}

/// In AQL, pinned to the EHR or across the store, the guardian is served
/// the whole object and its settings without the marking, `DISTINCT`
/// included, and the controller and the subject with it. No path below
/// `settings` resolves, for any reader alike, so no predicate, projection,
/// aggregate or order reads the marking itself.
#[tokio::test]
async fn a_representatives_query_reads_the_settings_without_the_marking() {
    let (_db, svc, ehr_id, guardian, _) = marked_record().await;
    let level = "a/settings/marking/confidentiality/defining_code/code_string";
    let below = "settings/marking/confidentiality/defining_code/code_string";
    for from in [
        format!("FROM EHR e[ehr_id/value='{ehr_id}'] CONTAINS EHR_ACCESS a"),
        "FROM EHR e CONTAINS EHR_ACCESS a".to_owned(),
    ] {
        for (who, caller, whole) in readers(guardian) {
            let at = format!("{who}, {from}");
            for (select, settings) in [
                ("a", "/settings"),
                ("a/settings", ""),
                ("DISTINCT a/settings", ""),
            ] {
                let served = rows(&svc, &caller, &format!("SELECT {select} {from}"))
                    .await
                    .unwrap_or_else(|error| panic!("{at}: SELECT {select}: {error:?}"));
                assert_eq!(served.len(), 1, "{at}: SELECT {select}: one row");
                let settings = served[0][0].pointer(settings).cloned().unwrap_or_default();
                assert_eq!(
                    carries_marking(&settings, &at),
                    whole,
                    "{at}: SELECT {select}"
                );
            }
            for aql in [
                format!("SELECT {level} {from}"),
                format!("SELECT a/uid/value {from} WHERE {level} = 'R'"),
                format!("SELECT a/uid/value {from} WHERE EXISTS a/settings/marking"),
                format!("SELECT COUNT({level}) {from}"),
                format!("SELECT a/uid/value {from} ORDER BY {level}"),
                format!("SELECT a/uid/value {from}[{below} = 'R']"),
                format!("SELECT a/uid/value {from}[uid/value = {below}]"),
            ] {
                assert!(
                    matches!(
                        rows(&svc, &caller, &aql).await,
                        Err(ServiceError::BadRequest(_))
                    ),
                    "{at}: no path below settings resolves: {aql}"
                );
            }
        }
    }
}

/// Exclusions the controller has ended stay the controller's to read: a query
/// over every version serves the version that held them without them.
#[tokio::test]
async fn a_query_over_every_version_serves_ended_exclusions_to_the_controller_alone() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    for (preceding, settings) in [
        (1, excluding(kept(guardian), guardian)),
        (2, kept(guardian)),
    ] {
        write(&svc, ehr_id, &administrator(), preceding, &settings)
            .await
            .expect("the controller writes the settings");
    }
    for from in [
        format!("FROM EHR e[ehr_id/value='{ehr_id}'] "),
        "FROM EHR e ".to_owned(),
    ] {
        for (who, caller, _) in readers(guardian) {
            for select in ["a", "a/settings", "DISTINCT a/settings"] {
                for contained in [
                    "VERSION v[ALL_VERSIONS] CONTAINS EHR_ACCESS a",
                    "((VERSION v[ALL_VERSIONS] CONTAINS EHR_ACCESS a) OR FOLDER f)",
                    "VERSION v[ALL_VERSIONS] CONTAINS (EHR_ACCESS a OR FOLDER f)",
                ] {
                    let aql = format!("SELECT {select} {from}CONTAINS {contained}");
                    let served = Value::Array(
                        rows(&svc, &caller, &aql)
                            .await
                            .unwrap_or_else(|error| panic!("{who}: {aql}: {error:?}")),
                    )
                    .to_string();
                    assert!(served.contains("gate_keepers"), "{who}: {aql}: {served}");
                    assert_eq!(
                        served.contains("exclusions"),
                        who == "the controller",
                        "{who}: {aql}: {served}"
                    );
                }
            }
        }
    }
}

/// The `EHR_ACCESS` versions of `ehr_id` a query shows `caller` under `scope`.
async fn versions_shown(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    caller: &Caller,
    scope: &AqlQueryRequest,
) -> usize {
    let aql = format!(
        "SELECT a FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS EHR_ACCESS a \
         WHERE e/ehr_id/value = '{ehr_id}'"
    );
    let outcome = as_caller(caller, svc.execute_aql(&aql, None, scope))
        .await
        .expect("the query runs");
    outcome.result_set.to_value().expect("the RESULT_SET")["rows"]
        .as_array()
        .map_or(0, Vec::len)
}

/// While an exclusion stands the subject finds no version by a query, reads
/// the current one without the exclusion, and withdraws over it what they gave
/// (GDPR Art. 7(3)); the exclusion stays in force (draft access control,
/// Reading and Writing the Settings).
#[tokio::test]
async fn a_consent_is_withdrawn_while_an_exclusion_stands() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let mut given = excluding(kept(guardian), guardian);
    let mut consent = given["exclusions"][0].clone();
    consent["name"]["value"] = json!("an invented consent");
    consent["kind"]["value"] = json!("consent");
    consent["kind"]["defining_code"]["code_string"] = json!("consent");
    consent["effect"]["value"] = json!("permit");
    consent["effect"]["defining_code"]["code_string"] = json!("permit");
    given["directives"] = json!([consent]);
    write(&svc, ehr_id, &administrator(), 1, &given)
        .await
        .expect("the controller excludes beside the consent");

    let person = subject();
    let one = AqlQueryRequest {
        ehr_ids: vec![ehr_id],
        ..AqlQueryRequest::default()
    };
    assert_eq!(versions_shown(&svc, ehr_id, &person, &one).await, 0);
    let read = as_caller(&person, svc.ehr_object(ehr_id, EhrObject::Access, None))
        .await
        .expect("the EHR_ACCESS reads");
    let uid = read.body["uid"]["value"].as_str().expect("a version id");
    assert!(uid.ends_with("::2"), "the current version: {uid}");
    let mut settings = read.body["settings"].clone();
    assert!(settings.get("exclusions").is_none(), "{settings}");
    assert!(settings["directives"].is_array(), "{settings}");

    settings
        .as_object_mut()
        .expect("the settings")
        .remove("directives");
    write(&svc, ehr_id, &person, 2, &settings)
        .await
        .expect("the person withdraws the consent");
    let versions = svc
        .ehr_access_versions(ehr_id)
        .await
        .expect("the versions read");
    let current = &versions[0].1;
    assert!(current.get("directives").is_none(), "withdrawn: {current}");
    assert!(current["exclusions"].is_array(), "carried: {current}");
}

/// `EHR_STATUS.is_queryable` keeps an EHR out of population queries (RM ehr,
/// `EHR_STATUS`), so a query that names the EHR in `ehr_id` shows the versions
/// of its settings all the same.
#[tokio::test]
async fn a_query_that_names_the_ehr_shows_the_settings_of_one_not_queryable() {
    let (_db, svc, ehr_id, _guardian) = setup().await;
    crate::fixtures::set_not_queryable(&svc, ehr_id).await;
    let one = AqlQueryRequest {
        ehr_ids: vec![ehr_id],
        ..AqlQueryRequest::default()
    };
    for (who, caller) in [
        ("the controller", administrator()),
        ("the subject", subject()),
    ] {
        assert_eq!(
            versions_shown(&svc, ehr_id, &caller, &one).await,
            1,
            "{who} names the EHR"
        );
        let population = AqlQueryRequest::default();
        assert_eq!(
            versions_shown(&svc, ehr_id, &caller, &population).await,
            0,
            "{who} asks every EHR"
        );
    }
}
