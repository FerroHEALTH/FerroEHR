// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records of one act as the store writes them: each event with the
//! subject of its EHR and the access-log entry of an access to EHR data
//! (#5127). No openEHR spec governs the audit trail: our own design.

use std::collections::{BTreeMap, BTreeSet};

use super::ResolvedSubject;
#[cfg(feature = "fhir")]
use crate::access_log::entry::for_store;
use crate::access_log::entry::writes_entry;
use crate::access_log::member::{Member, PartyClass, Target};
use crate::system_log::event::{AuditEvent, EntryScope, ServedParties};
use crate::system_log::message::AuditContext;
use crate::system_log::store::AuditRecord;
#[cfg(feature = "fhir")]
use crate::telemetry::stage::{self, Stage};

/// The subjects of the EHRs one act's records reference, as the act read
/// them: each EHR's subject or its absence, and the EHRs whose lookup
/// failed. The records are rendered from these, never from the memo again,
/// so an entry the memo's cap evicts meanwhile changes no record (#5926).
#[derive(Debug, Default)]
pub(super) struct Subjects {
    /// Each EHR's subject, `None` for one that names none.
    pub(super) resolved: BTreeMap<String, Option<ResolvedSubject>>,
    /// The EHRs whose lookup failed.
    pub(super) unavailable: BTreeSet<String>,
}

/// The records of `events`, each with its subject from `subjects` (or its
/// lookup marked failed when its EHR's lookup failed) and the access-log
/// entry it writes. `subjects` is `None` when subjects are not resolved at
/// all.
///
/// Member events ([`EntryScope::Member`]) that reached several EHRs join the
/// record of their request's operation before them, which names no EHR, as
/// its members, each with its subject and the count and categories of what
/// it served ([`grouped`]). The parties an event served become its members
/// too ([`AuditEvent::parties`]). Every event time is cut to the microsecond the
/// store keeps, so a document rendered from the record and one rendered from
/// the store name the same instant.
pub(super) fn render_records(
    events: Vec<AuditEvent>,
    ctx: &AuditContext,
    subjects: Option<&Subjects>,
) -> Vec<AuditRecord> {
    #[cfg(not(feature = "fhir"))]
    let _: &AuditContext = ctx;
    let mut records: Vec<AuditRecord> = Vec::with_capacity(events.len());
    let mut render = |mut event: AuditEvent, mut members: Vec<Member>| {
        if let Some(served) = &event.parties {
            members.extend(party_members(served));
        }
        event.timestamp = crate::system_log::content_digest::to_microsecond(event.timestamp);
        let (subject, namespace, failed) = subject_of(subjects, event.ehr_id.as_deref());
        event.subject_lookup_failed |= failed;
        event.subject_namespace = namespace;
        #[cfg(feature = "fhir")]
        let entry = {
            let _draft = stage::enter(Stage::Draft);
            for_store(&event, subject.as_deref(), ctx)
        };
        #[cfg(not(feature = "fhir"))]
        let entry = None;
        records.push(AuditRecord {
            event,
            subject,
            entry,
            members,
        });
    };
    if events.iter().all(|event| event.entry != EntryScope::Member) {
        for event in events {
            render(event, Vec::new());
        }
    } else {
        for (event, members) in grouped(events) {
            if members.len() < 2 {
                render(event, Vec::new());
                for (alone, _) in members {
                    render(alone, Vec::new());
                }
            } else {
                let members = members
                    .into_iter()
                    .map(|(member, ehr_id)| member_of(subjects, &member, ehr_id))
                    .collect();
                render(event, members);
            }
        }
    }
    records
}

/// The member `event` makes of `ehr_id`, the EHR it reached: its subject in
/// `subjects`, and the count and categories of what the request served from
/// it (EHDS Annex II 3.2(c)).
fn member_of(subjects: Option<&Subjects>, event: &AuditEvent, ehr_id: uuid::Uuid) -> Member {
    let (subject, namespace, failed) = subject_of(subjects, event.ehr_id.as_deref());
    Member {
        target: Target::Ehr(ehr_id),
        subject,
        namespace,
        lookup_failed: failed || event.subject_lookup_failed,
        result_count: event.result_count,
        categories: event
            .category
            .as_ref()
            .and_then(|category| serde_json::to_string(&category.content).ok()),
    }
}

/// The members the parties `served` make: each names its party, and a
/// `PERSON` is its own subject of care, under the namespace this CDR names its
/// parties in, as the subject of an EHR names it (EHDS Art. 9(2)).
fn party_members(served: &ServedParties) -> impl Iterator<Item = Member> + '_ {
    served.parties.iter().map(|(party, class)| {
        let person = *class == PartyClass::Person;
        Member {
            target: Target::Party(*party, *class),
            subject: person.then(|| party.to_string()),
            namespace: person
                .then(|| served.namespace.to_string())
                .filter(|namespace| !namespace.is_empty()),
            lookup_failed: false,
            result_count: None,
            categories: None,
        }
    })
}

/// The subject of `ehr_id` in `subjects`, its namespace, and whether its
/// lookup failed.
fn subject_of(
    subjects: Option<&Subjects>,
    ehr_id: Option<&str>,
) -> (Option<String>, Option<String>, bool) {
    match (subjects, ehr_id) {
        (Some(subjects), Some(ehr_id)) if subjects.unavailable.contains(ehr_id) => {
            (None, None, true)
        }
        (Some(subjects), Some(ehr_id)) => match subjects.resolved.get(ehr_id).cloned().flatten() {
            Some(resolved) => (Some(resolved.id), resolved.namespace, false),
            None => (None, None, false),
        },
        _ => (None, None, false),
    }
}

/// The events of each host, `events`, with the member events joined to it:
/// the host is the last event before them of the same request that writes
/// an access-log entry and names no EHR, and each member is one event and
/// the EHR it reached, once, in the order served
/// (`ferroehr-rest::system_log::served::AuditServedEhrs`). A member event
/// with no host, or whose EHR id is no UUID, stands alone; one alone with
/// its host writes its own entry too ([`render_records`]), as every access
/// to one EHR does. No specification governs the grouping: our own design
/// (EHDS Annex II 3.2, "every access event or group of events").
fn grouped(events: Vec<AuditEvent>) -> Vec<(AuditEvent, Vec<(AuditEvent, uuid::Uuid)>)> {
    let mut out: Vec<(AuditEvent, Vec<(AuditEvent, uuid::Uuid)>)> =
        Vec::with_capacity(events.len());
    let mut host: Option<usize> = None;
    for mut event in events {
        if event.entry == EntryScope::Member {
            event.entry = EntryScope::ByDomain;
            // NOTE: an EHR id that is no UUID names no stored EHR a member could name, so the
            // event keeps an entry of its own.
            let ehr = event
                .ehr_id
                .as_deref()
                .and_then(|id| uuid::Uuid::parse_str(id).ok());
            let joined = host
                .and_then(|at| out.get_mut(at))
                .filter(|(hosting, _)| hosting.request_id == event.request_id);
            match (joined, ehr) {
                (Some((_, members)), Some(ehr)) => members.push((event, ehr)),
                _ => out.push((event, Vec::new())),
            }
            continue;
        }
        let hosts = writes_entry(&event) && event.ehr_id.is_none();
        out.push((event, Vec::new()));
        host = hosts.then(|| out.len() - 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_log::event::{EventActionCode, EventOutcome, ObjectClass};

    /// The statement and the EHRs it served, as the middleware records them:
    /// the operation record of request `r1` and one member event per EHR.
    fn served(ehrs: &[uuid::Uuid]) -> Vec<AuditEvent> {
        let mut statement = AuditEvent::new(
            EventActionCode::Execute,
            ObjectClass::Query,
            EventOutcome::Success,
        );
        statement.request_id = Some("r1".to_owned());
        let mut events = vec![statement];
        for ehr in ehrs {
            let mut member = AuditEvent::new(
                EventActionCode::Read,
                ObjectClass::Ehr,
                EventOutcome::Success,
            );
            member.request_id = Some("r1".to_owned());
            member.ehr_id = Some(ehr.to_string());
            member.entry = EntryScope::Member;
            events.push(member);
        }
        events
    }

    /// The subjects of `ehrs`, each named `patient-<n>` in their order.
    fn subjects_of(ehrs: &[uuid::Uuid]) -> Subjects {
        let mut subjects = Subjects::default();
        for (n, ehr) in ehrs.iter().enumerate() {
            subjects.resolved.insert(
                ehr.to_string(),
                Some(ResolvedSubject {
                    id: format!("patient-{n}"),
                    namespace: Some("demographic".to_owned()),
                }),
            );
        }
        subjects
    }

    /// A request that served several EHRs writes one record, its statement's,
    /// with one member per EHR in the order served, each naming its subject
    /// (EHDS Annex II 3.2, Art. 9(2)).
    #[test]
    fn the_ehrs_a_statement_served_are_members_of_its_one_record() {
        let ehrs: Vec<uuid::Uuid> = (0..3).map(|_| uuid::Uuid::now_v7()).collect();
        let records = render_records(
            served(&ehrs),
            &AuditContext::default(),
            Some(&subjects_of(&ehrs)),
        );
        assert_eq!(records.len(), 1, "one record for the request");
        let record = &records[0];
        assert_eq!(record.event.ehr_id, None);
        let named: Vec<(Target, Option<String>)> = record
            .members
            .iter()
            .map(|member| (member.target, member.subject.clone()))
            .collect();
        let expected: Vec<(Target, Option<String>)> = ehrs
            .iter()
            .enumerate()
            .map(|(n, ehr)| (Target::Ehr(*ehr), Some(format!("patient-{n}"))))
            .collect();
        assert_eq!(named, expected);
    }

    /// Each member carries the count of what the request served from its own
    /// EHR, never the statement's count of every EHR (EHDS Annex II 3.2(c)).
    #[test]
    fn each_member_carries_the_count_of_its_own_ehr() {
        let ehrs = [uuid::Uuid::now_v7(), uuid::Uuid::now_v7()];
        let mut events = served(&ehrs);
        for (event, count) in events.iter_mut().zip([3, 1, 2]) {
            event.result_count = Some(count);
        }
        let records = render_records(events, &AuditContext::default(), Some(&subjects_of(&ehrs)));
        assert_eq!(records.len(), 1, "one record for the request");
        let counts: Vec<Option<u64>> = records[0]
            .members
            .iter()
            .map(|member| member.result_count)
            .collect();
        assert_eq!(counts, vec![Some(1), Some(2)]);
    }

    /// A request that served one EHR writes its statement's record and the
    /// record of that EHR with its subject, and no member.
    #[test]
    fn a_statement_that_served_one_ehr_keeps_the_record_of_it() {
        let ehrs = [uuid::Uuid::now_v7()];
        let records = render_records(
            served(&ehrs),
            &AuditContext::default(),
            Some(&subjects_of(&ehrs)),
        );
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].event.ehr_id, None);
        assert_eq!(records[1].event.ehr_id, Some(ehrs[0].to_string()));
        assert_eq!(records[1].subject.as_deref(), Some("patient-0"));
        assert_eq!(records[1].event.entry, EntryScope::ByDomain);
        assert!(records.iter().all(|record| record.members.is_empty()));
    }

    /// A demographic read that served several parties writes one record with an
    /// entry, whose members name each party, a `PERSON` as its own subject and
    /// a party of another class with none.
    #[test]
    fn the_parties_a_read_served_are_members_of_its_one_record() {
        let (person, role) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let mut read = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Demographic,
            EventOutcome::Success,
        );
        assert!(!writes_entry(&read), "a party read alone writes no entry");
        read.parties = Some(std::sync::Arc::new(ServedParties {
            namespace: "demographic".into(),
            parties: vec![(person, PartyClass::Person), (role, PartyClass::Role)],
        }));
        let records = render_records(
            vec![read],
            &AuditContext::default(),
            Some(&Subjects::default()),
        );
        assert_eq!(records.len(), 1, "one record for the request");
        let record = &records[0];
        assert!(writes_entry(&record.event), "it writes an entry");
        let named: Vec<(Target, Option<&str>, Option<&str>)> = record
            .members
            .iter()
            .map(|member| {
                (
                    member.target,
                    member.subject.as_deref(),
                    member.namespace.as_deref(),
                )
            })
            .collect();
        let own = person.to_string();
        assert_eq!(
            named,
            vec![
                (
                    Target::Party(person, PartyClass::Person),
                    Some(own.as_str()),
                    Some("demographic")
                ),
                (Target::Party(role, PartyClass::Role), None, None),
            ]
        );
    }

    /// A member event with no operation record of its request before it
    /// keeps a record of its own, so no access goes unrecorded.
    #[test]
    fn a_member_with_no_host_keeps_its_own_record() {
        let ehrs = [uuid::Uuid::now_v7(), uuid::Uuid::now_v7()];
        let mut events = served(&ehrs);
        events.remove(0);
        let records = render_records(events, &AuditContext::default(), Some(&subjects_of(&ehrs)));
        assert_eq!(records.len(), 2);
        for (record, ehr) in records.iter().zip(&ehrs) {
            assert_eq!(record.event.ehr_id, Some(ehr.to_string()));
            assert_eq!(record.event.entry, EntryScope::ByDomain);
            assert_eq!(record.members, Vec::new(), "an EHR alone groups none");
        }
    }
}
