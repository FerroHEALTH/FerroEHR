// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `access_directives` scheme of `EHR_ACCESS` end to end against a real
//! `PostgreSQL` 18 (shared testkit harness): who commits a new `EHR_ACCESS`
//! version, who reads it through AQL, an EHR Extract and the CONTRIBUTION
//! read, and the strict check of every written body.
//!
//! `EHR_ACCESS` is a mandatory, versioned RM object and the access-decision
//! authority (RM `org.openehr.rm.ehr.ehr_access.adoc` §`EHR_ACCESS` Class).
//! BASE Architecture Overview §Security Policy, "Access control of access
//! settings", names the gate-keeper; EHDS Art. 8 keeps a restriction
//! invisible to a provider. The scheme and the rules are our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::BindingMapping;
use ferroehr::party_binding::policy_mark::TERMINOLOGY;
use ferroehr::service::ehr::access_projection::Rebuild;
use ferroehr::service::ehr::access_settings::EhrAccessSettings;
use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::service::{DEFAULT_SYSTEM_ID, FerroEhrService};
use ferroehr::versioning::committer::CommitterIdentity;
use ferroehr::versioning::committer::bound::{BoundDetails, PortalParty};
use openehr_rm::draft::access_control::terminology::Confidentiality;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use serde_json::{Value, json};

use crate::fixtures::change_type;

/// The `PERSON` of a representative no gate-keeper names.
const STRANGER: uuid::Uuid = uuid::Uuid::from_u128(0x0190_b3a2_5a3e_7c1d_9e2f_3b4c_5d6e_7f81);

/// Two subjects an `EHR_STATUS` names.
const SUBJECT: &str = "0190b3a2-5a3e-7c1d-9e2f-000000000001";
const OTHER_SUBJECT: &str = "0190b3a2-5a3e-7c1d-9e2f-000000000002";

/// A caller of the running request.
#[derive(Clone)]
pub(crate) struct Caller {
    identity: Option<CommitterIdentity>,
    roles: Vec<String>,
}

/// A caller authenticated as `login`, a professional bound to no party.
fn identity(login: &str) -> CommitterIdentity {
    CommitterIdentity {
        subject: login.to_owned(),
        id_type: "basic",
        issuer: None,
        local_issuer: DEFAULT_SYSTEM_ID.into(),
        client: None,
        person: false,
        party: None,
        representative: false,
        bound: None,
        system: false,
        agent: None,
        external: None,
    }
}

pub(crate) fn professional() -> Caller {
    Caller {
        identity: Some(identity("doctor")),
        roles: vec!["USER".to_owned()],
    }
}

pub(crate) fn administrator() -> Caller {
    Caller {
        identity: Some(identity("root")),
        roles: vec!["ADMIN".to_owned()],
    }
}

/// The record's person through a patient-context credential.
pub(crate) fn subject() -> Caller {
    Caller {
        identity: Some(CommitterIdentity {
            person: true,
            ..identity("patient")
        }),
        roles: Vec::new(),
    }
}

/// A representative the server bound to the `PERSON` `person`.
pub(crate) fn representative(person: uuid::Uuid) -> Caller {
    let login = format!("rep-{person}");
    Caller {
        identity: Some(CommitterIdentity {
            person: true,
            representative: true,
            bound: Some(BoundDetails {
                namespace: "demographic".to_owned(),
                portal: Some(PortalParty {
                    person,
                    relationship: Some("10".to_owned()),
                    login_issuer: DEFAULT_SYSTEM_ID.to_owned(),
                    login: login.clone(),
                }),
                ..BoundDetails::default()
            }),
            ..identity(&login)
        }),
        roles: Vec::new(),
    }
}

/// The server itself: no request caller.
fn server() -> Caller {
    Caller {
        identity: None,
        roles: Vec::new(),
    }
}

/// Runs `fut` as `caller`.
pub(crate) async fn as_caller<F: Future>(caller: &Caller, fut: F) -> F::Output {
    Box::pin(ferroehr::system_log::access_context::with_roles(
        caller.roles.clone(),
        ferroehr::versioning::committer::with_committer(caller.identity.clone(), Box::pin(fut)),
    ))
    .await
}

/// A term of the access control groups.
fn term(code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": TERMINOLOGY },
                "code_string": code } })
}

/// An `access effect`: a code of HL7 FHIR `HL7_ConsentProvisionType`.
fn provision(code: &str) -> Value {
    let mut value = term(code);
    value["defining_code"]["terminology_id"]["value"] = serde_json::json!(
        openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE
    );
    value
}

/// Restricted settings whose gate-keepers are the subject and the guardian,
/// the `PERSON` `guardian`.
pub(crate) fn kept(guardian: uuid::Uuid) -> Value {
    json!({
        "_type": "ACCESS_DIRECTIVE_SETTINGS",
        "default_access": term("restricted"),
        "gate_keepers": [
            { "_type": "PARTY_SELF" },
            { "_type": "PARTY_RELATED",
              "external_ref": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                                "id": { "_type": "HIER_OBJECT_ID", "value": guardian.to_string() } },
              "relationship": { "_type": "DV_CODED_TEXT", "value": "guardian",
                  "defining_code": { "_type": "CODE_PHRASE",
                      "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                      "code_string": "10" } } }
        ]
    })
}

/// A service whose administrator role is `ADMIN`, a fresh EHR, and the
/// `PERSON` of the subject's guardian, a gate-keeper, which the demographic
/// store holds as every party the settings name must be.
pub(crate) async fn setup() -> (testkit::TestDb, FerroEhrService, EhrId, uuid::Uuid) {
    let (db, svc) = crate::fixtures::service().await;
    let svc = svc.with_binding_mapping(BindingMapping::default().with_admin_role("ADMIN"));
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let guardian = crate::fixtures::create_party(
        &svc,
        crate::fixtures::uv(
            &crate::admin_fixture::person(
                "Guardian",
                &json!([{ "_type": "ELEMENT", "archetype_node_id": "at0003",
                    "name": { "_type": "DV_TEXT", "value": "family" },
                    "value": { "_type": "DV_TEXT", "value": "Guardian" } }]),
            ),
            "249",
            None,
        ),
    )
    .await
    .expect("the guardian is created")
    .0;
    (db, svc, ehr_id, guardian)
}

/// The placeholder committer naming `caller`'s login.
fn placeholder(caller: &Caller) -> Value {
    let login = caller
        .identity
        .as_ref()
        .map_or("system", |identity| identity.subject.as_str());
    json!({ "_type": "PARTY_IDENTIFIED",
            "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": DEFAULT_SYSTEM_ID, "id": login }] })
}

/// Commits, as `caller`, an `EHR_ACCESS` version carrying `settings` over the
/// current version `preceding`; the committed CONTRIBUTION's uid.
pub(crate) async fn write(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    caller: &Caller,
    preceding: u32,
    settings: &Value,
) -> Result<String, ServiceError> {
    let contribution = access_contribution(svc, ehr_id, caller, preceding, settings).await;
    let committed = as_caller(caller, svc.create_ehr_contribution(ehr_id, contribution)).await?;
    Ok(committed.body["uid"]["value"]
        .as_str()
        .expect("the contribution uid")
        .to_owned())
}

/// The CONTRIBUTION of an `EHR_ACCESS` version carrying `settings` over the
/// current version `preceding`, committed by `caller`.
pub(crate) async fn access_contribution(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    caller: &Caller,
    preceding: u32,
    settings: &Value,
) -> Value {
    let ehr = openehr_its::json::to_canonical_value(
        &svc.ehr_read(ehr_id).await.expect("ehr object").body,
    );
    let access_vo = ehr["ehr_access"]["id"]["value"]
        .as_str()
        .expect("EHR.ehr_access.id.value")
        .to_owned();
    let audit = json!({ "change_type": change_type("251", "modification"),
                        "committer": placeholder(caller) });
    let archetype = "openEHR-EHR-EHR_ACCESS.access_directives.v1";
    json!({
        "_type": "CONTRIBUTION",
        "versions": [ {
            "_type": "ORIGINAL_VERSION",
            "commit_audit": audit,
            "lifecycle_state": change_type("532", "complete"),
            "preceding_version_uid": {
                "value": format!("{access_vo}::{DEFAULT_SYSTEM_ID}::{preceding}")
            },
            "data": {
                "_type": "EHR_ACCESS",
                "archetype_node_id": archetype,
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
                    "rm_version": "1.2.0"
                },
                "name": { "_type": "DV_TEXT", "value": "EHR Access" },
                "settings": settings
            }
        } ],
        "audit": audit
    })
}

/// The CONTRIBUTION deleting the `EHR_ACCESS` version `preceding`, committed
/// by `caller`.
async fn deletion(svc: &FerroEhrService, ehr_id: EhrId, caller: &Caller, preceding: u32) -> Value {
    let mut contribution = access_contribution(svc, ehr_id, caller, preceding, &Value::Null).await;
    let member = &mut contribution["versions"][0];
    member["commit_audit"]["change_type"] = change_type("523", "deleted");
    member["lifecycle_state"] = change_type("523", "deleted");
    member.as_object_mut().expect("a member").remove("data");
    contribution
}

/// Asserts `outcome` is a `403`.
fn forbidden(outcome: &Result<String, ServiceError>, who: &str) {
    assert!(
        matches!(outcome, Err(ServiceError::Forbidden(_))),
        "{who} is refused 403: {outcome:?}"
    );
}

/// Every writer kind: the subject while no gate-keeper is named, the
/// administrator and each gate-keeper the current settings name commit; an
/// unnamed representative and a professional are refused `403`.
#[tokio::test]
async fn each_writer_kind_is_decided_by_the_gate_keepers() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    forbidden(
        &write(&svc, ehr_id, &professional(), 1, &kept(guardian)).await,
        "a professional",
    );
    write(&svc, ehr_id, &subject(), 1, &kept(guardian))
        .await
        .expect("the competent subject writes the first settings, naming their gate-keepers");
    write(&svc, ehr_id, &administrator(), 2, &kept(guardian))
        .await
        .expect("the administrator writes");
    write(&svc, ehr_id, &subject(), 3, &kept(guardian))
        .await
        .expect("the subject named PARTY_SELF writes");
    write(&svc, ehr_id, &representative(guardian), 4, &kept(guardian))
        .await
        .expect("the named guardian writes");
    forbidden(
        &write(&svc, ehr_id, &representative(STRANGER), 5, &kept(guardian)).await,
        "an unnamed representative",
    );
    forbidden(
        &write(&svc, ehr_id, &professional(), 5, &kept(guardian)).await,
        "a professional no gate-keeper names",
    );
    write(&svc, ehr_id, &server(), 5, &kept(guardian))
        .await
        .expect("the server's own write");
    let settings = svc
        .current_ehr_access_settings(ehr_id)
        .await
        .expect("the settings read");
    assert_eq!(
        (*settings).as_ref().map(|s| s.gate_keepers().len()),
        Some(2),
        "the committed settings are current"
    );
}

/// Settings naming a guardian without `PARTY_SELF` take the subject's write
/// away: the guardian then decides, and the subject, who wrote the settings
/// while no gate-keeper was named, is refused `403` (BASE Architecture
/// Overview §Access Control, a gate-keeper other than the patient for a
/// subject who is not a competent adult).
#[tokio::test]
async fn a_guardian_named_without_the_subject_takes_the_subjects_write_away() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let mut guarded = kept(guardian);
    guarded["gate_keepers"]
        .as_array_mut()
        .expect("the gate-keepers")
        .remove(0);
    write(&svc, ehr_id, &subject(), 1, &guarded)
        .await
        .expect("the subject writes while no gate-keeper is named");
    forbidden(
        &write(&svc, ehr_id, &subject(), 2, &kept(guardian)).await,
        "the subject the guardian's settings do not name",
    );
    write(&svc, ehr_id, &representative(guardian), 2, &kept(guardian))
        .await
        .expect("the guardian writes, naming the subject again");
    write(&svc, ehr_id, &subject(), 3, &kept(guardian))
        .await
        .expect("the subject named PARTY_SELF writes again");
}

/// A body of the removed scheme is refused `400` and one breaking an
/// invariant `422` (RFC 9110 §15.5.21), each naming the defect, even to the
/// administrator.
#[tokio::test]
async fn a_body_of_the_old_scheme_or_breaking_an_invariant_is_refused() {
    let (_db, svc, ehr_id, _guardian) = setup().await;
    let old = json!({ "_type": "FERROEHR_ACCESS_CONTROL_V1", "default_access": "restricted" });
    let refused = write(&svc, ehr_id, &administrator(), 1, &old).await;
    assert!(
        matches!(&refused, Err(ServiceError::BadRequest(r))
            if r.message.contains("FERROEHR_ACCESS_CONTROL_V1")),
        "the old scheme is a 400: {refused:?}"
    );
    let broken = json!({ "_type": "ACCESS_DIRECTIVE_SETTINGS", "default_access": term("closed") });
    let refused = write(&svc, ehr_id, &administrator(), 1, &broken).await;
    assert!(
        matches!(&refused, Err(ServiceError::Unprocessable { violation, .. })
            if violation.to_string().contains("Default_access_valid")),
        "a broken invariant is a 422: {refused:?}"
    );
}

/// The controller's commit refuses with `422` a gate-keeper naming a party
/// the demographic store does not hold, which would lock the settings to
/// nobody, naming the gate-keeper and the party, and commits the same
/// settings kept by a stored party (#5517).
#[tokio::test]
async fn the_controllers_commit_refuses_a_gate_keeper_naming_nobody() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let nobody = STRANGER.to_string();
    let mut unknown = kept(guardian);
    unknown["gate_keepers"][1]["external_ref"]["id"]["value"] = json!(nobody);
    let versions = svc
        .ehr_access_versions(ehr_id)
        .await
        .expect("the EHR_ACCESS versions");
    let (current, _) = versions.first().expect("a current EHR_ACCESS version");
    let refused = svc
        .commit_ehr_access_settings(ehr_id, current, unknown)
        .await
        .expect_err("a gate-keeper naming nobody is refused");
    let detail = format!("{refused:?}");
    assert!(
        matches!(&refused, ServiceError::Unprocessable { .. }),
        "a 422: {refused:?}"
    );
    assert!(
        detail.contains("gate-keeper gate_keepers[1]") && detail.contains(&nobody),
        "the gate-keeper and the party are named: {detail}"
    );
    svc.commit_ehr_access_settings(ehr_id, current, kept(guardian))
        .await
        .expect("settings kept by a stored party commit");
}

/// How many `EHR_ACCESS` rows of `ehr_id` an AQL query answers `caller`.
async fn aql_rows(svc: &FerroEhrService, ehr_id: EhrId, caller: &Caller) -> usize {
    let aql =
        format!("SELECT a/uid/value FROM EHR e[ehr_id/value='{ehr_id}'] CONTAINS EHR_ACCESS a");
    let outcome = as_caller(
        caller,
        svc.execute_aql(&aql, None, &AqlQueryRequest::default()),
    )
    .await
    .expect("the query runs");
    outcome.result_set.to_value().unwrap()["rows"]
        .as_array()
        .map_or(0, Vec::len)
}

/// Whether an EHR Extract exported for `caller` carries the `EHR_ACCESS`.
async fn extract_carries(svc: &FerroEhrService, ehr_id: EhrId, caller: &Caller) -> bool {
    let exported = as_caller(caller, svc.export_ehr(ehr_id, &Unscoped))
        .await
        .expect("the export runs");
    exported.to_string().contains("X_VERSIONED_EHR_ACCESS")
}

/// Every reader kind: the administrator, the subject and a gate-keeper read
/// the settings through AQL, an EHR Extract and the CONTRIBUTION; for a
/// professional and an unnamed representative they are absent, and the
/// CONTRIBUTION is unknown.
#[tokio::test]
async fn each_reader_kind_reads_or_finds_nothing() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let contribution = write(&svc, ehr_id, &administrator(), 1, &kept(guardian))
        .await
        .expect("the administrator writes");
    let contribution: uuid::Uuid = contribution.parse().expect("a uuid");
    for (who, caller, reads) in [
        ("the administrator", administrator(), true),
        ("the subject", subject(), true),
        ("the named guardian", representative(guardian), true),
        ("a professional", professional(), false),
        ("an unnamed representative", representative(STRANGER), false),
    ] {
        assert_eq!(
            aql_rows(&svc, ehr_id, &caller).await,
            usize::from(reads),
            "{who}: AQL"
        );
        assert_eq!(
            extract_carries(&svc, ehr_id, &caller).await,
            reads,
            "{who}: extract"
        );
        let read = as_caller(&caller, svc.ehr_contribution(ehr_id, contribution, true)).await;
        if reads {
            read.expect("the contribution reads");
        } else {
            assert!(
                matches!(read, Err(ServiceError::NotFound(_))),
                "{who}: the contribution is unknown: {read:?}"
            );
        }
    }
}

/// The default `EHR_ACCESS` definition of the scheme is stored at boot when
/// absent and kept at every later boot.
#[tokio::test]
async fn the_default_definition_is_stored_at_boot_only_when_absent() {
    use ferroehr::service::demographic::default_definitions::Seeded;
    let (_db, svc, _ehr_id, _guardian) = setup().await;
    let id = "openEHR-EHR-EHR_ACCESS.access_directives.v1.0.0";
    let first = svc
        .seed_default_definitions()
        .await
        .expect("the first boot seeds");
    let again = svc
        .seed_default_definitions()
        .await
        .expect("the next boot seeds");
    assert!(
        first.contains(&Seeded::Stored(id.to_owned())),
        "the definition is stored: {first:?}"
    );
    assert!(
        again.contains(&Seeded::Kept(format!("{id}.adls"))),
        "the stored definition is kept: {again:?}"
    );
}

/// The ADL 2 errors of the shipped definition against `rm`.
fn errors_against(rm: &dyn openehr_adl::validate::rm::RmModel) -> Vec<String> {
    use openehr_adl::validate::bindings::NoTerminologyResolver;
    use openehr_adl::validate::catalogue::Severity;
    let (_, text) = ferroehr::service::ehr::access_settings::DEFINITIONS[0];
    openehr_adl::validate::validate_source(text, None, rm, &NoTerminologyResolver)
        .expect("the definition parses")
        .into_iter()
        .filter(|issue| issue.severity == Severity::Error)
        .map(|issue| format!("{}: {}", issue.code.mnemonic(), issue.message))
        .collect()
}

/// The default definition constrains the settings to the draft class
/// `ACCESS_DIRECTIVE_SETTINGS` and its attributes, and validates against the
/// RM extended by the draft packages, where the class conforms to the RM's
/// `ACCESS_CONTROL_SETTINGS` (AOM2 `master11-rm_adaptation.adoc`).
#[test]
fn the_settings_definition_validates_against_the_rm_with_the_drafts() {
    let errors = errors_against(&ferroehr::draft_model::RM_WITH_DRAFTS);
    assert!(errors.is_empty(), "{errors:?}");
}

/// RM 1.2.0 alone has no `ACCESS_DIRECTIVE_SETTINGS`, so the validator
/// without the draft packages refuses the same definition by its draft
/// classes (`VCORM`, AOM2 `master04.3` §Reference Model Type Matching).
#[test]
fn the_settings_definition_is_refused_by_the_rm_without_the_drafts() {
    let errors = errors_against(&openehr_adl::validate::rm::ProductionRmModel);
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("VCORM") && e.contains("ACCESS_DIRECTIVE_SETTINGS")),
        "{errors:?}"
    );
}

/// Settings with one consent deny on professionals' reads and one
/// sensitivity label, kept by the subject and the guardian `guardian`.
fn with_a_directive(guardian: uuid::Uuid) -> Value {
    let mut settings = kept(guardian);
    settings["directives"] = json!([{
        "_type": "ACCESS_DIRECTIVE",
        "name": { "_type": "DV_TEXT", "value": "No professional reads" },
        "archetype_node_id": "at0001",
        "kind": term("consent"),
        "effect": provision("deny"),
        "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE", "caller_kind": term("professional") }],
        "operations": [term("read")],
        "emergency_override": true
    }]);
    settings["labels"] = json!([{
        "_type": "ACCESS_LABEL",
        "target": { "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_COMPOSITION",
                    "id": { "_type": "HIER_OBJECT_ID", "value": STRANGER.to_string() } },
        "sensitivities": [{ "_type": "DV_CODED_TEXT", "value": "HIV",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "HL7_ActCode" },
                "code_string": "HIV" } }]
    }]);
    settings
}

/// The projection of `ehr_id` as `(sys_version, default_access)` of its
/// settings row, `kind/effect` of each directive of its settings class, and
/// its facts.
async fn projected(
    pool: &sqlx::PgPool,
    ehr_id: EhrId,
) -> (Option<(i32, String)>, Vec<String>, Option<Value>) {
    let settings =
        sqlx::query_as("SELECT sys_version, default_access FROM access_settings WHERE ehr_id = $1")
            .bind(ehr_id)
            .fetch_optional(pool)
            .await
            .expect("the settings row reads");
    let directives = sqlx::query_scalar(
        "SELECT (d->'kind'->'defining_code'->>'code_string') || '/' || \
                (d->'effect'->'defining_code'->>'code_string') \
         FROM access_settings s JOIN access_class c ON c.id = s.class_id \
         CROSS JOIN LATERAL jsonb_array_elements(c.settings->'directives') WITH ORDINALITY AS t(d, n) \
         WHERE s.ehr_id = $1 ORDER BY n",
    )
    .bind(ehr_id)
    .fetch_all(pool)
    .await
    .expect("the class reads");
    let facts = sqlx::query_scalar("SELECT facts FROM access_settings WHERE ehr_id = $1")
        .bind(ehr_id)
        .fetch_optional(pool)
        .await
        .expect("the facts read")
        .flatten();
    (settings, directives, facts)
}

/// A commit of an `EHR_ACCESS` version projects its settings in its own
/// transaction, a refused one changes nothing, a version with no settings
/// leaves no row, and a refill rebuilds the rows from the stored versions.
#[tokio::test]
async fn a_commit_projects_the_settings_and_a_refill_rebuilds_them() {
    let (db, svc, ehr_id, guardian) = setup().await;
    let pool = db.pool();
    assert_eq!(projected(&pool, ehr_id).await, (None, vec![], None));
    write(
        &svc,
        ehr_id,
        &administrator(),
        1,
        &with_a_directive(guardian),
    )
    .await
    .expect("the administrator writes the settings");
    let expected = (
        Some((2, "restricted".to_owned())),
        vec!["consent/deny".to_owned()],
        Some(json!([guardian.to_string(), [STRANGER.to_string()]])),
    );
    assert_eq!(projected(&pool, ehr_id).await, expected);
    forbidden(
        &write(&svc, ehr_id, &professional(), 2, &kept(guardian)).await,
        "a professional",
    );
    assert_eq!(
        projected(&pool, ehr_id).await,
        expected,
        "a refused write projects nothing"
    );
    for table in ["access_settings", "access_class"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table}")))
            .execute(&pool)
            .await
            .expect("clear the projection");
    }
    svc.rebuild_ehr_access_projection(Rebuild::Refill)
        .await
        .expect("the refill");
    assert_eq!(
        projected(&pool, ehr_id).await,
        expected,
        "the refill rebuilds the rows"
    );
    write(&svc, ehr_id, &subject(), 2, &Value::Null)
        .await
        .expect("the subject withdraws the settings");
    assert_eq!(
        projected(&pool, ehr_id).await,
        (None, vec![], None),
        "a version with no settings leaves no row"
    );
}

/// Nobody deletes the `EHR_ACCESS`, which is 1..1 (RM ehr `ehr.adoc`): the
/// subject while no gate-keeper is named, a gate-keeper, the administrator and
/// the server are refused `409`, and the settings stand.
#[tokio::test]
async fn nobody_deletes_the_ehr_access() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let refused = async |caller: Caller, preceding: u32| {
        let contribution = deletion(&svc, ehr_id, &caller, preceding).await;
        let refused = as_caller(&caller, svc.create_ehr_contribution(ehr_id, contribution)).await;
        assert!(
            matches!(&refused, Err(ServiceError::Conflict(_))),
            "version {preceding}: {refused:?}"
        );
    };
    refused(subject(), 1).await;
    write(&svc, ehr_id, &administrator(), 1, &kept(guardian))
        .await
        .expect("the administrator writes the settings");
    for caller in [
        subject(),
        representative(guardian),
        administrator(),
        server(),
    ] {
        refused(caller, 2).await;
    }
    let settings = svc
        .current_ehr_access_settings(ehr_id)
        .await
        .expect("the settings read");
    assert!(settings.is_some(), "the settings stand");
}

/// An `EHR_ACCESS` an earlier release candidate let somebody delete is held
/// closed to every writer but the controller, who commits the next version:
/// what the deletion ended is not known to any other.
#[tokio::test]
async fn only_the_controller_writes_over_a_deleted_ehr_access() {
    let (db, svc, ehr_id, guardian) = setup().await;
    let pool = db.pool();
    for statement in [
        "UPDATE version SET body = NULL, lifecycle_state = '523' \
         WHERE ehr_id = $1 AND kind = 'EHR_ACCESS'",
        "UPDATE vo_head SET lifecycle_state = '523' WHERE ehr_id = $1 AND kind = 'EHR_ACCESS'",
    ] {
        sqlx::query(statement)
            .bind(ehr_id)
            .execute(&pool)
            .await
            .expect("the deleted EHR_ACCESS of an earlier candidate");
    }
    forbidden(
        &write(&svc, ehr_id, &subject(), 1, &kept(guardian)).await,
        "the subject",
    );
    write(&svc, ehr_id, &administrator(), 1, &kept(guardian))
        .await
        .expect("the controller restores it");
}

/// A writer is judged on the version it replaces: a subject's version queued
/// behind the controller's, and naming that one before it is there, carries the
/// exclusions the controller's sets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn a_version_queued_behind_the_controllers_carries_its_exclusions() {
    let (db, svc, ehr_id, guardian) = setup().await;
    let pool = db.pool();
    let versions = svc
        .ehr_access_versions(ehr_id)
        .await
        .expect("the versions read");
    let current = versions.first().expect("a current version").0.clone();
    let excluding = excluding(kept(guardian), guardian);

    let mut hold = pool.begin().await.expect("the hold");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(current.split("::").next())
        .execute(&mut *hold)
        .await
        .expect("hold the EHR_ACCESS");
    let controller = {
        let (svc, current) = (svc.clone(), current.clone());
        tokio::spawn(async move {
            svc.commit_ehr_access_settings(ehr_id, &current, excluding)
                .await
        })
    };
    testkit::lock_waits::queued(&pool, 1)
        .await
        .expect("the controller's version waits");
    let keeper = {
        let svc = svc.clone();
        tokio::spawn(async move { write(&svc, ehr_id, &subject(), 2, &kept(guardian)).await })
    };
    testkit::lock_waits::queued(&pool, 2)
        .await
        .expect("the subject's version waits behind it");
    hold.rollback().await.expect("release the hold");
    controller
        .await
        .expect("the controller's task")
        .expect("the controller's version commits");
    keeper
        .await
        .expect("the subject's task")
        .expect("the subject's version commits after it");

    let versions = svc
        .ehr_access_versions(ehr_id)
        .await
        .expect("the versions read");
    assert_eq!(versions.len(), 3, "both committed");
    assert!(
        versions[0].1["exclusions"].is_array(),
        "the exclusions are carried: {}",
        versions[0].1
    );
}

/// `settings` with an exclusion of the `PERSON` `person`, set by the
/// controller.
pub(crate) fn excluding(mut settings: Value, person: uuid::Uuid) -> Value {
    settings["exclusions"] = json!([{
        "_type": "ACCESS_DIRECTIVE",
        "name": { "_type": "DV_TEXT", "value": "exclusion" },
        "archetype_node_id": "at0001",
        "kind": term("exclusion"),
        "effect": provision("deny"),
        "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE",
            "party": { "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": person.to_string() } } }],
        "emergency_override": false
    }]);
    settings
}

/// The EHR Extract of `ehr_id` holding its `EHR_ACCESS` alone, its latest
/// version made the next one, `trunk`, with `settings`.
async fn next_access_extract(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    trunk: u32,
    settings: &Value,
) -> Extract {
    next_extract(svc, ehr_id, ("X_VERSIONED_EHR_ACCESS", trunk), |data| {
        data["settings"] = settings.clone();
    })
    .await
}

/// The EHR Extract of `ehr_id` holding its one object of the kind `wrapper`
/// alone, its latest version made the next one, `trunk`, as `edit` changes it.
async fn next_extract(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    (wrapper, trunk): (&str, u32),
    edit: impl FnOnce(&mut Value),
) -> Extract {
    let mut extract = svc.export_ehr(ehr_id, &Unscoped).await.expect("the export");
    let items = extract["chapters"][0]["items"]
        .as_array_mut()
        .expect("chapter items");
    items.retain(|item| item["item"]["_type"] == wrapper);
    let versions = items[0]["item"]["versions"]
        .as_array_mut()
        .expect("the versions");
    let mut next = versions.pop().expect("the latest version");
    let uid = next["uid"]["value"].as_str().expect("a uid").to_owned();
    let (object, held) = uid.rsplit_once("::").expect("a version tree id");
    assert_eq!(
        held.parse::<u32>().expect("a trunk version") + 1,
        trunk,
        "the extract carries the version before"
    );
    next["uid"]["value"] = json!(format!("{object}::{trunk}"));
    next["preceding_version_uid"] = json!({ "_type": "OBJECT_VERSION_ID", "value": uid });
    edit(&mut next["data"]);
    next.as_object_mut().expect("a version").remove("signature");
    *versions = vec![next];
    openehr_its::json::from_canonical_value::<Extract>(&extract).expect("the EXTRACT")
}

/// An imported extract changes the exclusions and the marking of an EHR that
/// holds them only for the controller, and the other settings only for who may
/// write them (draft access control, Exchange): anyone else's is refused `403`
/// and lands nothing, and one that carries them unchanged imports.
#[tokio::test]
async fn an_extract_changes_the_controllers_settings_for_the_controller_alone() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let import = async |caller: Caller, trunk: u32, settings: &Value| {
        let extract = next_access_extract(&svc, ehr_id, trunk, settings).await;
        as_caller(&caller, svc.import_ehr_extract(ehr_id, extract, &Unscoped)).await
    };
    let open = kept(guardian);
    let held = marked(excluding(open.clone(), guardian), "R");
    let refused = import(professional(), 2, &open).await;
    assert!(
        matches!(&refused, Err(ServiceError::Forbidden(_))),
        "a first gate-keeper is named by who may write the settings: {refused:?}"
    );
    import(subject(), 2, &open)
        .await
        .expect("the subject's extract, while no gate-keeper is named");
    import(professional(), 3, &held)
        .await
        .expect("and one that brings them");
    let mut weaker = held.clone();
    weaker["exclusions"][0]["emergency_override"] = json!(true);
    for (case, settings) in [
        ("no controller's settings", open.clone()),
        ("no exclusions", marked(open.clone(), "R")),
        ("a weaker exclusion", weaker),
        ("no marking", excluding(open.clone(), guardian)),
        (
            "another marking",
            marked(excluding(open.clone(), guardian), "V"),
        ),
    ] {
        for caller in [professional(), subject()] {
            let refused = import(caller, 4, &settings).await;
            assert!(
                matches!(&refused, Err(ServiceError::Forbidden(_))),
                "{case}: {refused:?}"
            );
        }
        let versions = svc
            .ehr_access_versions(ehr_id)
            .await
            .expect("the versions read");
        assert_eq!(versions.len(), 3, "{case}: nothing landed");
    }
    import(professional(), 4, &held)
        .await
        .expect("an extract that carries them unchanged imports");
    let mut opened = held.clone();
    opened["default_access"] = term("open");
    let mut taken = held.clone();
    taken["gate_keepers"] = json!([{ "_type": "PARTY_SELF" }]);
    for (case, settings) in [("the default", &opened), ("the gate-keepers", &taken)] {
        for caller in [professional(), representative(STRANGER)] {
            let refused = import(caller, 5, settings).await;
            assert!(
                matches!(&refused, Err(ServiceError::Forbidden(_))),
                "{case}: {refused:?}"
            );
        }
    }
    import(representative(guardian), 5, &opened)
        .await
        .expect("a gate-keeper imports the settings it may write");
    import(administrator(), 6, &open)
        .await
        .expect("the controller imports any");
}

/// The current `EHR_STATUS` of `ehr_id` naming the subject `id`, and the uid
/// of the version it is read from.
async fn status_naming(svc: &FerroEhrService, ehr_id: EhrId, id: &str) -> (Value, String) {
    let mut status = svc
        .ehr_object(ehr_id, EhrObject::Status, None)
        .await
        .expect("the EHR_STATUS reads")
        .body;
    let uid = crate::fixtures::uid(&status).to_owned();
    status.as_object_mut().expect("an EHR_STATUS").remove("uid");
    status["subject"] = crate::fixtures::status_for_subject(id)["subject"].clone();
    (status, uid)
}

/// Replaces, as `caller`, the `EHR_STATUS` of `ehr_id` by one that names the
/// subject `id`, queryable or not.
async fn put_status(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    caller: &Caller,
    (id, queryable): (&str, bool),
) -> Result<String, ServiceError> {
    let (mut status, uid) = status_naming(svc, ehr_id, id).await;
    status["is_queryable"] = json!(queryable);
    let mut request = WriteRequest::new(
        openehr_its::json::from_canonical_value(&status).expect("an EHR_STATUS decodes"),
    );
    request.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
    let written = as_caller(caller, svc.replace_ehr_status(ehr_id, request)).await?;
    Ok(written.uid)
}

/// The CONTRIBUTION, committed by `caller`, of an `EHR_STATUS` version that
/// names the subject `id`.
async fn contribute_status(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    caller: &Caller,
    id: &str,
) -> Result<String, ServiceError> {
    let (status, uid) = status_naming(svc, ehr_id, id).await;
    let mut contribution = access_contribution(svc, ehr_id, caller, 1, &Value::Null).await;
    contribution["versions"][0]["preceding_version_uid"]["value"] = json!(uid);
    contribution["versions"][0]["data"] = status;
    let committed = as_caller(caller, svc.create_ehr_contribution(ehr_id, contribution)).await?;
    Ok(committed.body["uid"]["value"].to_string())
}

/// An exclusion never binds the subject, so while an EHR holds exclusions or a
/// marking only the controller names another subject in its `EHR_STATUS` (draft
/// access control, Reading and Writing the Settings, item 2): anyone else's
/// status, CONTRIBUTION and EHR Extract are refused `403` and land nothing,
/// and a status that names the same subject commits.
#[tokio::test]
async fn only_the_controller_changes_the_subject_of_an_ehr_that_holds_its_settings() {
    for marks in [true, false] {
        let (_db, svc, ehr_id, guardian) = setup().await;
        let held = if marks {
            marked(kept(guardian), "R")
        } else {
            excluding(kept(guardian), guardian)
        };
        put_status(&svc, ehr_id, &professional(), (SUBJECT, true))
            .await
            .expect("an EHR that holds neither takes its first subject from anyone");
        write(&svc, ehr_id, &administrator(), 1, &held)
            .await
            .expect("the controller writes its settings");
        for caller in [professional(), subject(), representative(guardian)] {
            let put = put_status(&svc, ehr_id, &caller, (OTHER_SUBJECT, true)).await;
            forbidden(&put, "a status of another subject");
            let contributed = contribute_status(&svc, ehr_id, &caller, OTHER_SUBJECT).await;
            forbidden(&contributed, "a CONTRIBUTION of another subject");
            let extract = next_extract(&svc, ehr_id, ("X_VERSIONED_EHR_STATUS", 3), |data| {
                data["subject"] =
                    crate::fixtures::status_for_subject(OTHER_SUBJECT)["subject"].clone();
            })
            .await;
            let imported =
                as_caller(&caller, svc.import_ehr_extract(ehr_id, extract, &Unscoped)).await;
            assert!(
                matches!(&imported, Err(ServiceError::Forbidden(_))),
                "an extract of another subject: {imported:?}"
            );
        }
        let (_, current) = status_naming(&svc, ehr_id, SUBJECT).await;
        assert!(current.ends_with("::2"), "nothing landed: {current}");
        put_status(&svc, ehr_id, &professional(), (SUBJECT, false))
            .await
            .expect("a status that names the same subject commits");
        contribute_status(&svc, ehr_id, &professional(), SUBJECT)
            .await
            .expect("and so does a CONTRIBUTION of one");
        put_status(&svc, ehr_id, &administrator(), (OTHER_SUBJECT, true))
            .await
            .expect("the controller changes the subject");
    }
}

/// A first subject is a change too while the EHR holds exclusions, and a
/// marking the controller reset to `N` holds nobody back.
#[tokio::test]
async fn a_first_subject_waits_for_the_controller_and_a_reset_marking_does_not() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    let held = excluding(kept(guardian), guardian);
    write(&svc, ehr_id, &administrator(), 1, &held)
        .await
        .expect("the controller excludes");
    let first = put_status(&svc, ehr_id, &professional(), (SUBJECT, true)).await;
    forbidden(&first, "a first subject");
    write(
        &svc,
        ehr_id,
        &administrator(),
        2,
        &marked(kept(guardian), "N"),
    )
    .await
    .expect("the controller ends the exclusion and resets the marking");
    put_status(&svc, ehr_id, &professional(), (SUBJECT, true))
        .await
        .expect("nothing of the controller's holds");
}

/// `settings` carrying a marking of `level`, set by the controller.
pub(crate) fn marked(mut settings: Value, level: &str) -> Value {
    settings["marking"] = json!({ "_type": "CONFIDENTIALITY_MARKING",
        "confidentiality": { "_type": "DV_CODED_TEXT", "value": level,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "HL7_Confidentiality" },
                "code_string": level } },
        "set_by": { "_type": "PARTY_IDENTIFIED", "name": "privacy officer" },
        "set_at": { "_type": "DV_DATE_TIME", "value": "2026-11-19T10:00:00Z" },
        "reason": { "_type": "DV_TEXT", "value": "public figure" } });
    settings
}

/// The marking of the current settings of `ehr_id`.
async fn current_marking(svc: &FerroEhrService, ehr_id: EhrId) -> Option<Confidentiality> {
    let settings = svc
        .current_ehr_access_settings(ehr_id)
        .await
        .expect("the settings read");
    (*settings).as_ref().map(EhrAccessSettings::marking)
}

/// Only the controller sets, changes or clears the marking. The draft access
/// control, The Decision Procedure, Reading and Writing the Settings, item 2:
/// "A version committed by anyone else MUST carry them unchanged, and a
/// version that changes them otherwise is refused whole." A version from
/// anyone else that sets, changes or clears the marking is refused `403`, and
/// one that carries it, or sends none and has it carried, commits with it
/// (#7894). The controller clears it with an explicit `N`, "a deliberate
/// reset with its reason", or with a void marking, which "also reads as `N`"
/// (draft access control, Access Control Package).
#[tokio::test]
async fn only_the_controller_sets_or_clears_the_marking() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    forbidden(
        &write(&svc, ehr_id, &subject(), 1, &marked(kept(guardian), "R")).await,
        "the subject setting a marking",
    );
    write(
        &svc,
        ehr_id,
        &administrator(),
        1,
        &marked(kept(guardian), "R"),
    )
    .await
    .expect("the controller sets the marking");
    write(&svc, ehr_id, &subject(), 2, &kept(guardian))
        .await
        .expect("the subject's version without the marking commits");
    assert_eq!(
        current_marking(&svc, ehr_id).await,
        Some(Confidentiality::Restricted),
        "a version without the marking carries it, so the subject clears nothing"
    );
    forbidden(
        &write(&svc, ehr_id, &subject(), 3, &marked(kept(guardian), "N")).await,
        "the subject clearing the marking with an explicit N",
    );
    forbidden(
        &write(
            &svc,
            ehr_id,
            &representative(guardian),
            3,
            &marked(kept(guardian), "V"),
        )
        .await,
        "a gate-keeper raising the marking",
    );
    forbidden(
        &write(
            &svc,
            ehr_id,
            &representative(guardian),
            3,
            &marked(kept(guardian), "N"),
        )
        .await,
        "a gate-keeper clearing the marking with an explicit N",
    );
    write(&svc, ehr_id, &subject(), 3, &marked(kept(guardian), "R"))
        .await
        .expect("the subject carries the marking unchanged");
    write(&svc, ehr_id, &representative(guardian), 4, &kept(guardian))
        .await
        .expect("a gate-keeper who reads no marking commits the next version");
    assert_eq!(
        current_marking(&svc, ehr_id).await,
        Some(Confidentiality::Restricted),
        "the gate-keeper's version carries the marking it was not shown"
    );
    write(
        &svc,
        ehr_id,
        &administrator(),
        5,
        &marked(kept(guardian), "N"),
    )
    .await
    .expect("the controller clears the marking with an explicit N");
    assert_eq!(
        current_marking(&svc, ehr_id).await,
        Some(Confidentiality::Normal),
        "the explicit reset is current"
    );
    write(
        &svc,
        ehr_id,
        &administrator(),
        6,
        &marked(kept(guardian), "R"),
    )
    .await
    .expect("the controller sets the marking again");
    write(&svc, ehr_id, &administrator(), 7, &kept(guardian))
        .await
        .expect("the controller clears the marking with a void one");
    assert_eq!(
        current_marking(&svc, ehr_id).await,
        Some(Confidentiality::Normal),
        "a void marking from the controller reads as N"
    );
}

/// Replaces, as `caller`, the whole `EHR_ACCESS` with one carrying
/// `settings` over the current version `preceding`, through the PUT write.
async fn put(
    svc: &FerroEhrService,
    ehr_id: EhrId,
    caller: &Caller,
    preceding: u32,
    settings: &Value,
) -> Result<String, ServiceError> {
    let contribution = access_contribution(svc, ehr_id, caller, preceding, settings).await;
    let version = &contribution["versions"][0];
    let mut request = WriteRequest::new(
        serde_json::from_value(version["data"].clone()).expect("the EHR_ACCESS body decodes"),
    );
    request.preceding = Some(
        serde_json::from_value(version["preceding_version_uid"].clone())
            .expect("the preceding version uid decodes"),
    );
    let committer = serde_json::from_value(placeholder(caller)).expect("the committer decodes");
    let meta = as_caller(caller, svc.replace_ehr_access(ehr_id, request, committer)).await?;
    Ok(meta.uid)
}

/// The PUT write carries the marking as the contribution path does. The
/// draft access control, The Decision Procedure, Reading and Writing the
/// Settings, item 2: a version from anyone but the controller "MUST carry
/// them unchanged", so a subject's PUT that sends no marking keeps the
/// stored one, and one that clears it is refused `403` (#7894).
#[tokio::test]
async fn a_put_without_the_marking_keeps_the_stored_marking() {
    let (_db, svc, ehr_id, guardian) = setup().await;
    write(
        &svc,
        ehr_id,
        &administrator(),
        1,
        &marked(kept(guardian), "R"),
    )
    .await
    .expect("the controller sets the marking");
    Box::pin(put(&svc, ehr_id, &subject(), 2, &kept(guardian)))
        .await
        .expect("the subject's PUT without the marking commits");
    assert_eq!(
        current_marking(&svc, ehr_id).await,
        Some(Confidentiality::Restricted),
        "a PUT without the marking carries the stored one"
    );
    forbidden(
        &Box::pin(put(
            &svc,
            ehr_id,
            &subject(),
            3,
            &marked(kept(guardian), "N"),
        ))
        .await,
        "the subject clearing the marking through the PUT",
    );
}
