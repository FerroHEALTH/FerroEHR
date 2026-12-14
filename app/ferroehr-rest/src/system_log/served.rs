// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access records for what one response served beyond the object it
//! addressed: each EHR an AQL statement served, and each party a party read
//! disclosed through `reverse_relationships`.
//!
//! The handler that knows what it served sets a response extension, and the
//! audit middleware ([`crate::system_log::middleware`]) writes one record per
//! entry beside the operation's own, so the caller identity stays in the one
//! place that has it. Each EHR served is a member of the operation's one
//! access-log entry, rendered per subject as IHE BALP 1.1.4 §1:52.4.1.6 asks
//! (one `AuditEvent` per subject), and the entry is the record of the group
//! of events EHDS Annex II 3.2 names; each party served is a record of its
//! own. Carrying the entries as a response extension is our own design.

use std::collections::BTreeMap;

use axum::response::Response;

use ferroehr::system_log::categories::{AccessedContent, ContentIds};
use ferroehr::system_log::event::{
    AuditEvent, EntryScope, EventActionCode, EventOutcome, EventType, ObjectClass, QueryNaming,
};

use crate::state::AppState;
use crate::system_log::middleware::{AccessContext, Caller, fill_access, fill_common};

/// The access records for everything the response served beyond the
/// addressed object: [`AuditServedEhrs`] and [`AuditServedParties`].
pub(super) fn records(
    state: &AppState,
    resp: &Response,
    op: &'static str,
    caller: Caller<'_>,
    client_ip: Option<&str>,
    timestamp: jiff::Timestamp,
    access: &AccessContext,
) -> Vec<AuditEvent> {
    let mut records = served_ehr_records(state, resp, op, caller, client_ip, timestamp, access);
    records.extend(served_party_records(
        resp, op, caller, client_ip, timestamp, access, state,
    ));
    records
}

/// The EHRs a query served, each with its served-row count and the
/// identifiers of the versions it served from that EHR.
///
/// A response extension the query dispatch sets and the audit middleware
/// reads: an AQL statement is one operation but potentially many accesses, and
/// NEN 7513 and EHDS Art. 9 both ask which records were accessed. Carrying it
/// here rather than emitting from the service keeps the caller identity in the
/// one place that has it.
///
/// Its fields are private so every writer goes through [`Self::add`], which
/// adds to what an earlier writer on the same response recorded: an
/// `http::Extensions::insert` would replace it and lose those records.
#[derive(Debug, Clone, Default)]
pub struct AuditServedEhrs {
    /// The served EHRs with their served-row counts, in first-served order.
    served: Vec<(String, u64)>,
    /// The identifiers of the versions served from each EHR, keyed by EHR id.
    content: BTreeMap<String, Vec<ContentIds>>,
    /// The statement that served them, named and never quoted, which each
    /// EHR's access-log entry names.
    query: Option<QueryNaming>,
}

impl AuditServedEhrs {
    /// Records on `resp` the EHRs `served` with their served-row counts, the
    /// version identifiers `content` served from each and the statement
    /// `query` that served them, beside what the response already records.
    ///
    /// An EHR recorded already keeps its place and adds the new count, so it
    /// still gets one access record; a statement recorded already is kept.
    /// With no EHR served there is nothing to record.
    pub fn add(
        resp: &mut Response,
        served: impl IntoIterator<Item = (String, u64)>,
        content: BTreeMap<String, Vec<ContentIds>>,
        query: Option<QueryNaming>,
    ) {
        let mut served = served.into_iter().peekable();
        if served.peek().is_none() {
            return;
        }
        let held = resp.extensions_mut().get_or_insert_default::<Self>();
        for (ehr, rows) in served {
            match held.served.iter_mut().find(|(known, _)| *known == ehr) {
                Some((_, total)) => *total = total.saturating_add(rows),
                None => held.served.push((ehr, rows)),
            }
        }
        for (ehr, ids) in content {
            held.content.entry(ehr).or_default().extend(ids);
        }
        if held.query.is_none() {
            held.query = query;
        }
    }

    /// The served EHRs with their served-row counts, in first-served order.
    #[must_use]
    pub fn served(&self) -> &[(String, u64)] {
        &self.served
    }
}

/// The parties a read disclosed beside the one it addressed.
///
/// They are the source parties named by a target party's
/// `reverse_relationships`, the subjects without an EHR a care relationship
/// revealed, and the parties a demographic query served.
///
/// Its fields are private so every writer goes through [`Self::add`], for the
/// reason [`AuditServedEhrs`] gives.
#[derive(Debug, Clone, Default)]
pub struct AuditServedParties {
    /// The disclosed party container ids, in first-served order, each once.
    parties: Vec<String>,
}

impl AuditServedParties {
    /// Records on `resp` each of `parties` the response does not record
    /// already, after those it does, so each gets one access record.
    pub fn add(resp: &mut Response, parties: impl IntoIterator<Item = String>) {
        let mut parties = parties.into_iter().peekable();
        if parties.peek().is_none() {
            return;
        }
        let held = resp.extensions_mut().get_or_insert_default::<Self>();
        for party in parties {
            if !held.parties.contains(&party) {
                held.parties.push(party);
            }
        }
    }

    /// The disclosed party container ids, in first-served order, each once.
    #[must_use]
    pub fn parties(&self) -> &[String] {
        &self.parties
    }
}

/// One record per EHR a query served, beside the statement's own operation
/// record, each a member of that record's one access-log entry
/// ([`EntryScope::Member`]).
///
/// The statement record answers "who ran what"; its members answer "whose
/// record was disclosed", which EHDS Art. 9(2) asks per person, and the
/// entry with its members is one record of the group of events (EHDS Annex
/// II 3.2).
fn served_ehr_records(
    state: &AppState,
    resp: &Response,
    op: &'static str,
    caller: Caller<'_>,
    client_ip: Option<&str>,
    timestamp: jiff::Timestamp,
    access: &AccessContext,
) -> Vec<AuditEvent> {
    let Some(AuditServedEhrs {
        served,
        content,
        query,
    }) = resp.extensions().get::<AuditServedEhrs>()
    else {
        return Vec::new();
    };
    let mut records = Vec::with_capacity(served.len());
    for (ehr_id, rows) in served {
        let mut event = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Ehr,
            EventOutcome::Success,
        );
        event.event_type = Some(EventType::rest(op));
        fill_common(&mut event, caller, client_ip.map(str::to_owned), timestamp);
        event.ehr_id = Some(ehr_id.clone());
        event.object_id = Some(ehr_id.clone());
        event.result_count = Some(*rows);
        event.query.clone_from(query);
        caller.stamp_decision(&mut event);
        event.category = content.get(ehr_id).and_then(|objects| {
            state
                .backend()
                .audit_classify(&AccessedContent::Objects(objects.clone()), event.action)
        });
        fill_access(&mut event, access, state);
        event.entry = EntryScope::Member;
        records.push(event);
    }
    records
}

/// One access record per party a read disclosed beside the one it
/// addressed ([`AuditServedParties`]), under the operation's own event type.
fn served_party_records(
    resp: &Response,
    op: &'static str,
    caller: Caller<'_>,
    client_ip: Option<&str>,
    timestamp: jiff::Timestamp,
    access: &AccessContext,
    state: &AppState,
) -> Vec<AuditEvent> {
    let Some(served) = resp.extensions().get::<AuditServedParties>() else {
        return Vec::new();
    };
    let mut records = Vec::with_capacity(served.parties().len());
    for party in served.parties() {
        let mut event = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Demographic,
            EventOutcome::Success,
        );
        event.event_type = Some(EventType::rest(op));
        fill_common(&mut event, caller, client_ip.map(str::to_owned), timestamp);
        event.object_id = Some(party.clone());
        fill_access(&mut event, access, state);
        records.push(event);
    }
    records
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_writer_adds_to_the_records_of_the_first() {
        let mut resp = Response::new(axum::body::Body::empty());
        AuditServedParties::add(&mut resp, ["person".to_owned()]);
        AuditServedParties::add(&mut resp, ["source".to_owned(), "person".to_owned()]);
        AuditServedEhrs::add(&mut resp, [("ehr".to_owned(), 1)], BTreeMap::new(), None);
        AuditServedEhrs::add(
            &mut resp,
            [("other".to_owned(), 2), ("ehr".to_owned(), 3)],
            BTreeMap::new(),
            None,
        );
        let parties = resp
            .extensions()
            .get::<AuditServedParties>()
            .expect("parties");
        assert_eq!(parties.parties(), ["person", "source"]);
        let ehrs = resp.extensions().get::<AuditServedEhrs>().expect("ehrs");
        assert_eq!(
            ehrs.served(),
            [("ehr".to_owned(), 4), ("other".to_owned(), 2)]
        );
    }

    #[test]
    fn nothing_served_records_nothing() {
        let mut resp = Response::new(axum::body::Body::empty());
        AuditServedParties::add(&mut resp, Vec::new());
        AuditServedEhrs::add(&mut resp, Vec::new(), BTreeMap::new(), None);
        assert!(resp.extensions().get::<AuditServedParties>().is_none());
        assert!(resp.extensions().get::<AuditServedEhrs>().is_none());
    }
}
