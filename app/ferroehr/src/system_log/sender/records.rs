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
use crate::access_log::member::Member;
use crate::system_log::event::{AuditEvent, EntryScope};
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
/// A member event ([`EntryScope::Member`]) joins the record of its request's
/// operation before it, which names no EHR: one member makes that record the
/// access to its EHR, several stay its members, each with its subject
/// ([`grouped`]). Every event time is cut to the microsecond the store keeps,
/// so a document rendered from the record and one rendered from the store
/// name the same instant.
pub(super) fn render_records(
    events: Vec<AuditEvent>,
    ctx: &AuditContext,
    subjects: Option<&Subjects>,
) -> Vec<AuditRecord> {
    #[cfg(not(feature = "fhir"))]
    let _: &AuditContext = ctx;
    let mut records: Vec<AuditRecord> = Vec::with_capacity(events.len());
    for (mut event, members) in grouped(events) {
        event.timestamp = crate::system_log::event::stored_instant(event.timestamp);
        let (subject, namespace, failed) = subject_of(subjects, event.ehr_id.as_deref());
        event.subject_lookup_failed |= failed;
        event.subject_namespace = namespace;
        let members = members
            .into_iter()
            .map(|ehr_id| {
                let (subject, namespace, lookup_failed) =
                    subject_of(subjects, Some(&ehr_id.to_string()));
                Member {
                    ehr_id,
                    subject,
                    namespace,
                    lookup_failed,
                }
            })
            .collect();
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
    }
    records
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
        (Some(subjects), Some(ehr_id)) => match subjects.resolved.get(ehr_id).cloned().flatten()
        {
            Some(resolved) => (Some(resolved.id), resolved.namespace, false),
            None => (None, None, false),
        },
        _ => (None, None, false),
    }
}

/// `events` with each member event joined to its host: the last event
/// before it of the same request that writes an access-log entry and names
/// no EHR. A host with one member becomes the access to that member's EHR;
/// a host with several keeps them as its members in the order served, each
/// EHR once as the response recorded it
/// (`ferroehr-rest::system_log::served::AuditServedEhrs`). A member with no host, or whose EHR id is no UUID, writes its own
/// entry. No specification governs the grouping: our own design (EHDS Annex
/// II 3.2, "every access event or group of events").
fn grouped(events: Vec<AuditEvent>) -> Vec<(AuditEvent, Vec<uuid::Uuid>)> {
    let mut out: Vec<(AuditEvent, Vec<uuid::Uuid>)> = Vec::with_capacity(events.len());
    let mut host: Option<usize> = None;
    for mut event in events {
        if event.entry == EntryScope::Member {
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
                (Some((_, members)), Some(ehr)) => members.push(ehr),
                _ => {
                    event.entry = EntryScope::ByDomain;
                    out.push((event, Vec::new()));
                }
            }
            continue;
        }
        let hosts = writes_entry(&event) && event.ehr_id.is_none();
        out.push((event, Vec::new()));
        host = hosts.then(|| out.len() - 1);
    }
    for (event, members) in &mut out {
        if let [only] = members.as_slice() {
            event.ehr_id = Some(only.to_string());
            members.clear();
        }
    }
    out
}
