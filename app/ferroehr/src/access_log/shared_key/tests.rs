// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shared part written from a key is the shared part of the entry its
//! event writes, byte for byte, and the key holds exactly the facts the
//! shared part is written from: a change of any fact in the key gives
//! another key, and a change of any fact left out of it leaves the shared
//! part as it was (#7103).

use proptest::prelude::*;

use super::{SharedKey, shared_part};
use crate::access_eval::justification::{Justification, Reason};
use crate::access_eval::record::{Decision, Refused, Step};
use crate::access_log::entry::{authorisation, entry_of};
use crate::access_log::projection::tests::{EHR, events, policy};
use crate::access_log::retention::stated;
use crate::access_log::store::canonical_form;
use crate::access_log::stored_form::parts::Cut;
use crate::storage::access_projection::EhrSubject;
use crate::system_log::binding::Summary;
use crate::system_log::event::{
    AccessDecision, AccessDomain, ActingMode, AuditEvent, EntryScope, EventActionCode,
    EventOutcome, EventType, ObjectClass, QueryNaming,
};
use crate::system_log::retention::LogRetention;
use ferrohealth_smart::assurance::AssuranceLevel;
use openehr_rm::draft::access_control::terminology::log::Authorisation;
use openehr_rm::draft::access_control::terminology::{Confidentiality, Refusal, Term as _};
use openehr_rm::draft::access_log::access_log::access_retention::AccessRetention;

/// The system the entries are recorded by.
const SYSTEM: &str = "cdr.example.org";

/// The retention the entries are kept under, ending on `day` of November
/// 2031.
fn retention(day: i8) -> AccessRetention {
    stated(
        Some(jiff::civil::date(2031, 11, day)),
        &LogRetention::default(),
    )
}

/// The shared part of the entry `event` writes, rendered whole and cut as
/// the writer cuts it; `None` when it writes no entry or keeps no shared
/// part.
fn rendered(event: &AuditEvent, subject: Option<&str>, kept: &AccessRetention) -> Option<String> {
    let entry = entry_of(event, subject, SYSTEM, kept.clone())?;
    let whole = canonical_form(&entry).expect("the canonical form");
    let cut = Cut::of(&whole).expect("the form reads");
    cut.parts(None).expect("the parts cut").1
}

/// The key of `event`'s entry.
fn key(event: &AuditEvent, kept: &AccessRetention) -> SharedKey {
    SharedKey::of(event.clone(), SYSTEM, kept).expect("the key")
}

/// The shared part written from `event`'s key.
fn keyed(event: &AuditEvent, kept: &AccessRetention) -> Option<String> {
    shared_part(&key(event, kept)).expect("the shared part writes")
}

/// `text` changed, as an optional fact holds it.
fn other(text: Option<&str>) -> Option<String> {
    text.map_or_else(
        || Some("other".to_owned()),
        |text| Some(format!("{text}-other")),
    )
}

/// `event`'s decision, made when it has none.
fn decided(event: &mut AuditEvent) -> &mut Decision {
    event.decided.get_or_insert_with(Box::default)
}

/// A change of one fact of an event.
pub(crate) type Change = (&'static str, fn(&mut AuditEvent));

/// One change of each fact the key holds.
pub(crate) const KEY_CHANGES: [Change; 35] = [
    ("action", |e| {
        e.action = if e.action == EventActionCode::Read {
            EventActionCode::Update
        } else {
            EventActionCode::Read
        };
    }),
    ("object", |e| {
        e.object = if e.object == ObjectClass::Ehr {
            ObjectClass::Composition
        } else {
            ObjectClass::Ehr
        };
    }),
    ("event_type", |e| {
        e.event_type = Some(EventType::rest("e56_other_operation"));
    }),
    ("outcome", |e| {
        e.outcome = if e.outcome == EventOutcome::Success {
            EventOutcome::MinorFailure
        } else {
            EventOutcome::Success
        };
    }),
    ("decision", |e| {
        e.decision = if e.decision == AccessDecision::Refused {
            AccessDecision::Admitted
        } else {
            AccessDecision::Refused
        };
    }),
    ("entry", |e| {
        e.entry = if e.entry == EntryScope::ByDomain {
            EntryScope::Refusal
        } else {
            EntryScope::ByDomain
        };
    }),
    ("domain", |e| {
        e.domain = if e.domain == AccessDomain::Ehr {
            AccessDomain::Linkage
        } else {
            AccessDomain::Ehr
        };
    }),
    ("user_id", |e| e.user_id.push_str("-other")),
    ("issuer", |e| e.issuer = other(e.issuer.as_deref())),
    ("client_id", |e| e.client_id = other(e.client_id.as_deref())),
    ("user_is_requestor", |e| {
        e.user_is_requestor = !e.user_is_requestor;
    }),
    ("roles", |e| e.roles.push("other-role".to_owned())),
    ("token_id", |e| e.token_id = other(e.token_id.as_deref())),
    ("purpose", |e| e.purpose = other(e.purpose.as_deref())),
    ("permit", |e| e.permit = other(e.permit.as_deref())),
    ("justification", |e| {
        e.justification = match e.justification {
            Some(_) => None,
            None => Some(Box::new(Justification {
                emergency: true,
                reason: Reason::new("other reason").expect("a reason"),
            })),
        };
    }),
    ("legal_basis", |e| {
        e.legal_basis = match e.legal_basis {
            Some(_) => None,
            None => Some(ehds_logging::regulatory::LegalBasis {
                lawfulness: ehds_logging::regulatory::Lawfulness::PublicTask,
                condition: Some(ehds_logging::regulatory::Condition::HealthOrSocialCare),
            }),
        };
    }),
    ("category", |e| {
        e.category = match e.category.take() {
            Some(_) => None,
            None => crate::access_log::projection::tests::classified_read(&policy()).category,
        };
    }),
    ("category_map_digest", |e| {
        e.category_map_digest = match e.category_map_digest {
            Some(_) => None,
            None => Some(policy().categories.digest()),
        };
    }),
    ("actor.mode", |e| {
        e.actor.mode = if e.actor.mode == Some(ActingMode::Person) {
            Some(ActingMode::Delegated)
        } else {
            Some(ActingMode::Person)
        };
    }),
    ("actor.assurance_level", |e| {
        e.actor.assurance_level = if e.actor.assurance_level == Some(AssuranceLevel::Low) {
            Some(AssuranceLevel::High)
        } else {
            Some(AssuranceLevel::Low)
        };
    }),
    ("actor.assurance_value", |e| {
        e.actor.assurance_value = other(e.actor.assurance_value.as_deref());
    }),
    ("actor.professional_id", |e| {
        e.actor.professional_id = other(e.actor.professional_id.as_deref());
    }),
    ("binding", |e| {
        e.binding = match e.binding.take() {
            Some(_) => None,
            None => crate::access_log::projection::tests::classified_read(&policy()).binding,
        };
    }),
    ("token", |e| {
        e.token = match e.token.take() {
            Some(_) => None,
            None => crate::access_log::projection::tests::classified_read(&policy()).token,
        };
    }),
    ("query", |e| {
        e.query = match e.query.take() {
            Some(_) => None,
            None => Some(QueryNaming::of("AQL", "SELECT e FROM EHR e", None)),
        };
    }),
    ("names an EHR", |e| {
        let names = e.ehr_id.as_deref().is_some_and(|id| {
            openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId::new(id)
                .is_ok()
        });
        e.ehr_id = if names {
            Some("not an EHR id".to_owned())
        } else {
            Some(EHR.to_owned())
        };
    }),
    ("serves parties", |e| {
        e.parties = match e.parties.take() {
            Some(_) => None,
            None => Some(std::sync::Arc::default()),
        };
    }),
    ("decided", |e| {
        e.decided = match e.decided.take() {
            Some(_) => None,
            None => Some(Box::default()),
        };
    }),
    ("decided.refused", |e| {
        let decision = decided(e);
        decision.refused = match decision.refused.take() {
            Some(_) => None,
            None => Some(Refused {
                code: Refusal::ALL[0],
                step: Step::Subject,
                by: "other policy".to_owned(),
            }),
        };
    }),
    ("decided.refused.by", |e| {
        let decision = decided(e);
        let refused = decision.refused.get_or_insert_with(|| Refused {
            code: Refusal::ALL[0],
            step: Step::Subject,
            by: String::new(),
        });
        refused.by.push_str("-other");
    }),
    ("decided.grounds", |e| {
        decided(e)
            .grounds
            .push(authorisation(Authorisation::Agreement));
    }),
    ("decided.policies", |e| {
        decided(e).policies.push("policy::other::1".to_owned());
    }),
    ("decided.confidentiality", |e| {
        let decision = decided(e);
        decision.confidentiality = match decision.confidentiality {
            Some(_) => None,
            None => Some(Confidentiality::Restricted),
        };
    }),
    ("decided.justification", |e| {
        let decision = decided(e);
        decision.justification = match decision.justification.take() {
            Some(_) => None,
            None => Some(Box::new(Justification {
                emergency: false,
                reason: Reason::new("other reason").expect("a reason"),
            })),
        };
    }),
];

/// One change of each fact of an event the key leaves out.
pub(crate) const ROW_CHANGES: [Change; 13] = [
    ("timestamp", |e| {
        e.timestamp = e
            .timestamp
            .checked_add(jiff::SignedDuration::from_hours(1))
            .expect("an instant");
    }),
    ("request_id", |e| {
        e.request_id = other(e.request_id.as_deref());
    }),
    ("client_ip", |e| e.client_ip = other(e.client_ip.as_deref())),
    ("ehr_id", |e| {
        let names = e.ehr_id.as_deref().is_some_and(|id| {
            openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId::new(id)
                .is_ok()
        });
        if names {
            e.ehr_id = Some("0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f00".to_owned());
        }
    }),
    ("subject_namespace", |e| {
        e.subject_namespace = other(e.subject_namespace.as_deref());
    }),
    ("judged_subject", |e| {
        e.judged_subject = Some(EhrSubject {
            namespace: "other".to_owned(),
            id: "other-subject".to_owned(),
        });
    }),
    ("subject_lookup_failed", |e| {
        e.subject_lookup_failed = !e.subject_lookup_failed;
    }),
    ("object_id", |e| e.object_id = other(e.object_id.as_deref())),
    ("result_count", |e| {
        e.result_count = Some(e.result_count.map_or(7, |count| count + 1));
    }),
    ("origins", |e| {
        e.origins.push("other.example.org".to_owned());
    }),
    ("origin_count", |e| {
        e.origin_count = Some(e.origin_count.map_or(7, |count| count + 1));
    }),
    ("review", |e| {
        e.review = match e.review {
            Some(_) => None,
            None => Some(Confidentiality::VeryRestricted),
        };
    }),
    ("summary", |e| {
        e.summary = Some(Summary {
            count: 9,
            ehr_ids: vec![EHR.to_owned()],
            parties_unnamed: false,
            ehrs_unnamed: false,
        });
    }),
];

/// For every shape of record the log writes an entry for, the shared part
/// written from its key is its entry's shared part, byte for byte.
#[test]
fn the_shared_part_of_a_key_is_the_shared_part_of_its_entry() {
    let kept = retention(13);
    for (name, event, subject) in events(&policy()) {
        assert_eq!(
            keyed(&event, &kept),
            rendered(&event, subject, &kept),
            "{name}"
        );
    }
}

/// A change of any fact the key holds gives another key, whose shared part
/// is the changed entry's; a change of any fact it leaves out gives the same
/// key and leaves the entry's shared part as it was.
#[test]
fn the_key_holds_every_fact_of_the_shared_part_and_no_other() {
    let kept = retention(13);
    for (name, event, subject) in events(&policy()) {
        let before = key(&event, &kept);
        for (fact, change) in KEY_CHANGES {
            let mut changed = event.clone();
            change(&mut changed);
            assert_ne!(key(&changed, &kept), before, "{name}: {fact}");
            assert_eq!(
                keyed(&changed, &kept),
                rendered(&changed, subject, &kept),
                "{name}: {fact}"
            );
        }
        for (fact, change) in ROW_CHANGES {
            let mut changed = event.clone();
            change(&mut changed);
            assert_eq!(key(&changed, &kept), before, "{name}: {fact}");
            assert_eq!(
                rendered(&changed, subject, &kept),
                rendered(&event, subject, &kept),
                "{name}: {fact}"
            );
        }
        let later = retention(14);
        assert_ne!(key(&event, &later), before, "{name}: retention");
        assert_eq!(
            keyed(&event, &later),
            rendered(&event, subject, &later),
            "{name}: retention"
        );
        let elsewhere = SharedKey::of(event.clone(), "other.example.org", &kept).expect("the key");
        assert_ne!(elsewhere, before, "{name}: system_id");
    }
}

/// The hash of `key`.
fn hash_of(key: &SharedKey) -> u64 {
    use std::hash::{BuildHasher as _, BuildHasherDefault};
    BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(key)
}

/// A change of any fact the key holds gives another hash, so the keys of one
/// caller do not collide in the cache of shared parts; a change it leaves out
/// keeps the hash, as the equality it is consistent with does.
#[test]
fn the_hash_reads_every_fact_the_key_holds() {
    let kept = retention(13);
    for (name, event, _) in events(&policy()) {
        let before = hash_of(&key(&event, &kept));
        for (fact, change) in KEY_CHANGES {
            let mut changed = event.clone();
            change(&mut changed);
            assert_ne!(hash_of(&key(&changed, &kept)), before, "{name}: {fact}");
        }
        for (fact, change) in ROW_CHANGES {
            let mut changed = event.clone();
            change(&mut changed);
            assert_eq!(hash_of(&key(&changed, &kept)), before, "{name}: {fact}");
        }
        assert_ne!(
            hash_of(&key(&event, &retention(14))),
            before,
            "{name}: retention"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Over generated audit events, the shared part written from the key is
    /// the entry's shared part, byte for byte.
    #[test]
    fn the_shared_part_of_a_generated_key_is_its_entrys(
        event in crate::access_log::stored_form::parts::tests::event(),
    ) {
        let kept = retention(13);
        prop_assert_eq!(keyed(&event, &kept), rendered(&event, None, &kept));
    }
}
