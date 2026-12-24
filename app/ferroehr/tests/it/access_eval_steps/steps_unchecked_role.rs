// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An attested care role nobody could check: it is the role the credential
//! states or `PART`, so the decision is taken under both, and where the two
//! differ the request is answered `503` and decides nothing (draft decision
//! procedure, Holding a Care Relationship, `attested`; no openEHR spec governs
//! a code nobody can check: our own design).

use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use ferroehr::access_eval::condition::care::CareUnsettled;
use ferroehr::access_eval::condition::{Asking, EhrEntry, InForce, RequestAccess};
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::grants::caller::attestation::{
    Attestation, AttestedRole, AttestingAgreement,
};
use ferroehr::storage::access_projection::Revision;

/// The EHR whose subject the credential attests.
const EHR: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7fb1";
/// The refusal of a rule of the policy.
const RULED_OUT: Outcome = Outcome::Refused(Refusal::PolicyDenied);

/// A care role of `HL7_ParticipationType`.
fn care_role(role: &str) -> Value {
    coded("HL7_ParticipationType", role)
}

/// The members of a directive that applies to the care role `role`.
fn to_role(role: &str) -> Value {
    json!({ "applies_to": [{ "relationship": term("care"), "care_roles": [care_role(role)] }] })
}

/// `members` with `emergency_override`.
fn lifted_in_emergency(mut members: Value) -> Value {
    members["emergency_override"] = json!(true);
    members
}

/// A deny of every access service, less the care role `role`.
fn only(role: &str) -> Value {
    rule(
        "deny",
        &json!({ "applies_to": [{ "caller_kind": term("access_service") }],
                 "exceptions": [rule("permit", &to_role(role))] }),
    )
}

/// The verdict on the EHR of the subject a caller attests in the role `role`,
/// under a policy of `rules` and the EHR's `directives`; `None` when it is
/// undecided.
async fn judged(
    role: AttestedRole,
    rules: &[Value],
    directives: &[Value],
    asked: Asked<'_>,
) -> Option<Arc<Verdict>> {
    let ehr = EhrId(uuid(EHR));
    let mut who = caller(CallerKind::AccessService, NURSE);
    who.facts = CallerFacts::default().with_attestation(Arc::new(Attestation {
        agreement: AttestingAgreement {
            role: uuid(REGION),
            issuer: "https://federation.example".to_owned(),
            name: "Regional exchange".to_owned(),
            version: "1".to_owned(),
        },
        assertion: "trc-1".to_owned(),
        assertion_issuer: None,
        not_before: None,
        not_on_or_after: "2026-11-14T00:00:00Z".parse().expect("an instant"),
        role,
        ehrs: vec![ehr],
    }));
    let mut members = json!({ "attested_care": [{ "_type": "DV_IDENTIFIER", "id": REGION }] });
    if !rules.is_empty() {
        members["rules"] = json!(rules);
    }
    let access = RequestAccess::new(
        who,
        Asking {
            operation: asked.operation,
            purpose: asked.purpose.map(str::to_owned),
            reason: reason_of(asked),
            opt_out_override: asked.opt_out_override,
            episodes: None,
        },
        InForce {
            policy: in_force(Some(&policy(&members)), asked).map(Arc::new),
            categories: categories(),
            server_default: AccessDefault::Open,
            now: now(),
            grants: None,
        },
    );
    let entry = Arc::new(EhrEntry {
        settings: Arc::new(
            (!directives.is_empty()).then(|| settings("open", directives, &[], &[])),
        ),
        subject: None,
        version: None,
        revision: Revision::default(),
    });
    match access.judge_ehr(ehr, &entry).await {
        Ok(verdict) => Some(verdict),
        Err(error @ CareUnsettled::Undecided) => {
            assert!(
                matches!(ServiceError::from(error), ServiceError::Overloaded(_)),
                "an undecided access is a 503"
            );
            None
        }
        Err(other) => panic!("the caller's care reads: {other}"),
    }
}

/// The answer of [`judged`], and the role the access log names.
async fn answer(
    role: AttestedRole,
    rules: &[Value],
    directives: &[Value],
    asked: Asked<'_>,
) -> (Option<Outcome>, Option<ForeignCode>) {
    let verdict = judged(role, rules, directives, asked).await;
    let named = verdict
        .as_ref()
        .and_then(|verdict| verdict.grounds.granting.as_ref())
        .map(|tie| tie.role.clone());
    (verdict.map(|verdict| verdict.outcome(&Item::Ehr)), named)
}

/// One row of the table: what it shows, the policy's rules, the EHR's own
/// directives, and the answer of an ordinary read and of an emergency; `None` is
/// undecided.
type Row = (
    &'static str,
    Vec<Value>,
    Vec<Value>,
    Option<Outcome>,
    Option<Outcome>,
);

/// The rows the policy's rules decide; the credential states `ATND`.
fn ruled_by_the_policy() -> Vec<Row> {
    let everyone = json!({ "applies_to": [{ "caller_kind": term("access_service") }] });
    let attested = json!({ "applies_to": [{ "relationship": term("care"),
                                            "care_path": term("attested") }] });
    let admit = Some(Outcome::Admit);
    vec![
        ("no rule", vec![], vec![], admit, admit),
        (
            "a deny of PART",
            vec![rule("deny", &to_role("PART"))],
            vec![],
            None,
            None,
        ),
        (
            "a deny of the stated role",
            vec![rule("deny", &to_role("ATND"))],
            vec![],
            None,
            None,
        ),
        (
            "a deny of the stated role an emergency lifts",
            vec![rule("deny", &lifted_in_emergency(to_role("ATND")))],
            vec![],
            None,
            admit,
        ),
        (
            "a permit of PART alone",
            vec![only("PART")],
            vec![],
            None,
            None,
        ),
        (
            "a permit of the stated role alone",
            vec![only("ATND")],
            vec![],
            None,
            None,
        ),
        (
            "a permit of the stated role beside no deny",
            vec![rule("permit", &to_role("ATND"))],
            vec![],
            admit,
            admit,
        ),
        (
            "a deny of a role that is neither",
            vec![rule("deny", &to_role("RESP"))],
            vec![],
            admit,
            admit,
        ),
        (
            "a permit of a role that is neither",
            vec![only("RESP")],
            vec![],
            Some(RULED_OUT),
            Some(RULED_OUT),
        ),
        (
            "a deny of every caller beside a deny of the stated role",
            vec![rule("deny", &everyone), rule("deny", &to_role("ATND"))],
            vec![],
            Some(RULED_OUT),
            Some(RULED_OUT),
        ),
        (
            "a deny of the attested path, whatever the role",
            vec![rule("deny", &attested)],
            vec![],
            Some(RULED_OUT),
            Some(RULED_OUT),
        ),
    ]
}

/// The rows the record's own settings decide.
fn ruled_by_the_record() -> Vec<Row> {
    let admit = Some(Outcome::Admit);
    vec![
        (
            "the record's own deny of the stated role",
            vec![],
            vec![directive("consent", "deny", &to_role("ATND"))],
            None,
            None,
        ),
        (
            "the record's own deny of the stated role an emergency lifts",
            vec![],
            vec![directive(
                "consent",
                "deny",
                &lifted_in_emergency(to_role("ATND")),
            )],
            None,
            admit,
        ),
    ]
}

/// The credential states `ATND` and nobody could check it.
#[tokio::test]
async fn an_unchecked_role_is_undecided_only_where_it_changes_the_answer() {
    let stated = || code("HL7_ParticipationType", "ATND");
    for (shows, rules, directives, ordinary, emergency) in ruled_by_the_policy()
        .into_iter()
        .chain(ruled_by_the_record())
    {
        let unchecked = || AttestedRole::Unchecked(stated());
        let (told, _) = answer(unchecked(), &rules, &directives, read(None)).await;
        assert_eq!(told, ordinary, "{shows}, an ordinary read");
        let (told, _) = answer(unchecked(), &rules, &directives, break_glass(read(None))).await;
        assert_eq!(told, emergency, "{shows}, an emergency");

        let (named, _) = answer(
            AttestedRole::Named(stated()),
            &rules,
            &directives,
            read(None),
        )
        .await;
        let (unnamed, _) = answer(AttestedRole::Unnamed, &rules, &directives, read(None)).await;
        assert_eq!(
            ordinary,
            named.filter(|_| named == unnamed),
            "{shows}: undecided exactly where the stated role and PART differ"
        );
    }
}

/// An emergency that lifts a deny of either role the caller may hold marks the
/// access as one that lifted it, so the access log names the deny.
#[tokio::test]
async fn an_emergency_is_marked_by_the_deny_of_either_role() {
    use ferroehr::access_eval::procedure::Lifted;
    let unchecked = || AttestedRole::Unchecked(code("HL7_ParticipationType", "ATND"));
    for denied in ["ATND", "PART"] {
        let rules = [rule("deny", &lifted_in_emergency(to_role(denied)))];
        let verdict = judged(unchecked(), &rules, &[], break_glass(read(None)))
            .await
            .expect("the emergency decides");
        assert!(
            verdict.lifted.contains(&Lifted::Rule),
            "{denied}: {:?}",
            verdict.lifted
        );
        assert_eq!(verdict.grounds.lifted_rules.len(), 1, "{denied}");
    }
}

/// An access that rests on the attested relationship names its role in the
/// access log: the checked one, `PART`, or `unknown` for one nobody could check.
#[tokio::test]
async fn the_access_log_names_an_unchecked_role_as_unknown() {
    let stated = code("HL7_ParticipationType", "ATND");
    let rules = [rule("deny", &to_role("RESP"))];
    for (role, named) in [
        (AttestedRole::Named(stated.clone()), stated.clone()),
        (AttestedRole::Unnamed, code("HL7_ParticipationType", "PART")),
        (AttestedRole::Unchecked(stated), code("openehr", "253")),
    ] {
        let (told, logged) = answer(role, &rules, &[], read(None)).await;
        assert_eq!(told, Some(Outcome::Admit));
        assert_eq!(logged, Some(named));
    }
}

/// Where both roles refuse and one refusal hides the data, the answer hides it, so
/// an unchecked role never tells a caller that a restriction may stand there.
#[tokio::test]
async fn a_restriction_of_either_role_hides_the_record() {
    let everyone = json!({ "applies_to": [{ "caller_kind": term("access_service") }] });
    let rules = [rule("deny", &everyone)];
    let restricted = [directive("restriction", "deny", &to_role("ATND"))];
    let stated = AttestedRole::Unchecked(code("HL7_ParticipationType", "ATND"));
    let (told, _) = answer(stated, &rules, &restricted, read(None)).await;
    assert_eq!(told, Some(Outcome::Absent(Refusal::Restricted)));
}

/// The record is judged whole: a rule on the stated role over a part of it leaves
/// the access undecided, for the parts it does not cover too.
#[tokio::test]
async fn a_rule_over_a_part_of_the_record_leaves_all_of_it_undecided() {
    let mut part = to_role("ATND");
    part["data"] = json!([{ "templates": ["lab_hiv.v1"] }]);
    let rules = [rule("deny", &part)];
    let stated = AttestedRole::Unchecked(code("HL7_ParticipationType", "ATND"));
    assert!(judged(stated, &rules, &[], read(None)).await.is_none());
}
