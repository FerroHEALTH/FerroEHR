// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A query by a caller whose attested care role nobody could check: where the
//! answer depends on that role the query is refused, so no result is short
//! without a word of it (no openEHR spec governs a code nobody can check: our own
//! design). Driven through the service and the store against a real `PostgreSQL`.

use std::sync::Arc;

use openehr_rm::draft::access_control::terminology::{
    AccessDefault, CallerKind, ForeignCode, OperationClass,
};
use serde_json::{Value, json};

use crate::access_eval_examples::policy;
use crate::fixtures::{composition, create_ehr, uv};
use ferroehr::access_eval::condition::query::OptOuts;
use ferroehr::access_eval::condition::{Asking, InForce, RequestAccess, with_request_access};
use ferroehr::access_eval::procedure::Caller;
use ferroehr::access_eval::scope::CategoryIndex;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::grants::caller::attestation::{
    Attestation, AttestedRole, AttestingAgreement,
};
use ferroehr::party_binding::grants::caller::facts::CallerFacts;
use ferroehr::party_binding::policy_mark::TERMINOLOGY;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::access_rule::SettingsCaller;
use ferroehr::service::query::request::{AqlQueryRequest, QueryAccess};

/// The container of the agreement's `ROLE`.
const AGREEMENT: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f99";
/// The rows a query over every EHR reads.
const EVERY: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";

/// A coded value of `terminology`.
fn coded(terminology: &str, code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code } })
}

/// The request of a caller that attests the subject of `attested` in the role
/// `role`, under a policy that denies the care role `denied`.
fn request(
    svc: &FerroEhrService,
    attested: EhrId,
    role: AttestedRole,
    denied: &str,
) -> Arc<RequestAccess> {
    let effect = coded(
        openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE,
        "deny",
    );
    let policy = policy(&json!({
        "attested_care": [{ "_type": "DV_IDENTIFIER", "id": AGREEMENT }],
        "rules": [{ "_type": "ACCESS_DIRECTIVE",
            "name": { "_type": "DV_TEXT", "value": "rule" }, "archetype_node_id": "at0001",
            "kind": coded(TERMINOLOGY, "controller_rule"), "effect": effect,
            "emergency_override": false,
            "applies_to": [{ "relationship": coded(TERMINOLOGY, "care"),
                "care_roles": [coded("HL7_ParticipationType", denied)] }] }] }));
    let now: jiff::Timestamp = "2026-11-20T12:00:00Z".parse().expect("an instant");
    let attestation = Attestation {
        agreement: AttestingAgreement {
            role: AGREEMENT.parse().expect("a UUID"),
            issuer: "https://federation.example".to_owned(),
            name: "Regional exchange".to_owned(),
            version: "1".to_owned(),
        },
        assertion: "trc-1".to_owned(),
        assertion_issuer: None,
        not_before: None,
        not_on_or_after: "2026-11-21T00:00:00Z".parse().expect("an instant"),
        role,
        ehrs: vec![attested],
    };
    Arc::new(RequestAccess::new(
        Caller {
            kind: CallerKind::AccessService,
            party: None,
            own_ehrs: Vec::new(),
            patient_grants_only: false,
            acts_for: Vec::new(),
            facts: CallerFacts::default().with_attestation(Arc::new(attestation)),
            administrator: false,
            settings: SettingsCaller::new(false, false, None),
            lacks_consent_reference: false,
        },
        Asking {
            operation: OperationClass::Query,
            purpose: None,
            reason: None,
            opt_out_override: false,
            episodes: None,
        },
        InForce {
            policy: Some(Arc::new(policy)),
            categories: CategoryIndex::default(),
            server_default: AccessDefault::Open,
            now,
            grants: Some(Arc::clone(svc.grants())),
        },
    ))
}

/// The number of rows `aql` reads for `access`.
async fn rows(
    svc: &FerroEhrService,
    access: Arc<RequestAccess>,
    aql: &str,
) -> Result<usize, ServiceError> {
    let run = async {
        let request = AqlQueryRequest {
            ehr_access: QueryAccess::Given(svc.request_access_condition(OptOuts::Lifted).await?),
            ..AqlQueryRequest::default()
        };
        let read = Box::pin(svc.execute_aql(aql, None, &request)).await?;
        let read = read.result_set.to_value().expect("the result set");
        Ok(read["rows"].as_array().map_or(0, Vec::len))
    };
    Box::pin(with_request_access(access, run)).await
}

/// Two records of one composition each, the first the attested subject's. A
/// checked role, or none, is read in the statement; one nobody could check
/// refuses the query while the rule may turn on it, and only a query that may
/// read the attested record.
#[tokio::test]
async fn a_query_that_turns_on_an_unchecked_role_is_refused_and_never_short() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()));
    let (attested, other) = (create_ehr(&svc).await, create_ehr(&svc).await);
    for ehr in [attested, other] {
        svc.create_composition(ehr, uv(&composition("note"), "249", None))
            .await
            .expect("the composition commits");
    }
    let stated = || ForeignCode {
        terminology: "HL7_ParticipationType".to_owned(),
        code: "ATND".to_owned(),
    };
    let of_other =
        format!("SELECT c/uid/value FROM EHR e[ehr_id/value='{other}'] CONTAINS COMPOSITION c");
    for (case, role, denied, aql, expected) in [
        (
            "a checked role",
            AttestedRole::Named(stated()),
            "PART",
            EVERY,
            Some(2),
        ),
        ("no role", AttestedRole::Unnamed, "PART", EVERY, Some(1)),
        (
            "an unchecked role",
            AttestedRole::Unchecked(stated()),
            "PART",
            EVERY,
            None,
        ),
        (
            "an aggregate",
            AttestedRole::Unchecked(stated()),
            "PART",
            "SELECT count(c/uid/value) FROM EHR e CONTAINS COMPOSITION c",
            None,
        ),
        (
            "its deny",
            AttestedRole::Unchecked(stated()),
            "ATND",
            EVERY,
            None,
        ),
        (
            "another role's deny",
            AttestedRole::Unchecked(stated()),
            "RESP",
            EVERY,
            Some(2),
        ),
        (
            "another record",
            AttestedRole::Unchecked(stated()),
            "PART",
            &of_other,
            Some(1),
        ),
    ] {
        let read = rows(&svc, request(&svc, attested, role, denied), aql).await;
        match (read, expected) {
            (Ok(read), Some(expected)) => assert_eq!(read, expected, "{case}"),
            (Err(ServiceError::Overloaded(_)), None) => {}
            (read, expected) => panic!("{case}: {read:?}, not {expected:?}"),
        }
    }
}
