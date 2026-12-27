// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access records for what one response served beyond the object it
//! addressed: each EHR an AQL statement served, and each party a party read
//! disclosed through `reverse_relationships`.
//!
//! The handler that knows what it served sets a response extension, and the
//! audit middleware ([`crate::system_log::middleware`]) writes what it names
//! beside the operation's own record, so the caller identity stays in the one
//! place that has it. Each EHR served, and each party of a read that served
//! several, is a member of the operation's one access-log entry, rendered per
//! subject as IHE BALP 1.1.4 §1:52.4.1.6 asks (one `AuditEvent` per subject),
//! and the entry is the record of the group of events EHDS Annex II 3.2
//! names; a party served alone gets the record a read of it by id writes.
//! Carrying the entries as a response extension is our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::response::Response;
use indexmap::IndexMap;
use uuid::Uuid;

use ferroehr::access_log::member::PartyClass;
use ferroehr::system_log::binding::Summary;
use ferroehr::system_log::categories::{AccessedContent, ContentIds};
use ferroehr::system_log::event::{
    AuditEvent, EntryScope, EventActionCode, EventOutcome, EventType, ObjectClass, QueryNaming,
    ServedParties,
};

use crate::state::AppState;
use crate::system_log::middleware::{AccessContext, Caller, fill_access, fill_common};

/// The access records for everything the response served beyond the
/// addressed object: [`AuditServedEhrs`] and [`AuditServedParties`], the
/// parties of a read that served several in `operation`, its own record, which
/// also says when the response served EHRs or parties it does not name.
#[expect(
    clippy::too_many_arguments,
    reason = "the operation's record and the parts every record of the request is filled from"
)]
pub(super) fn records(
    operation: &mut AuditEvent,
    state: &AppState,
    resp: &Response,
    op: &'static str,
    caller: Caller<'_>,
    client_ip: Option<&str>,
    timestamp: jiff::Timestamp,
    access: &AccessContext,
) -> Vec<AuditEvent> {
    let extensions = resp.extensions();
    let ehrs_unnamed = extensions
        .get::<AuditServedEhrs>()
        .is_some_and(|served| served.unnamed);
    let parties_unnamed = extensions
        .get::<AuditServedParties>()
        .is_some_and(|served| served.unnamed);
    if ehrs_unnamed || parties_unnamed {
        operation.summary = Some(Summary {
            count: operation.result_count.unwrap_or_default(),
            ehr_ids: Vec::new(),
            parties_unnamed,
            ehrs_unnamed,
        });
    }
    let mut records = served_ehr_records(state, resp, op, caller, client_ip, timestamp, access);
    records.extend(served_party_records(
        operation, resp, op, caller, client_ip, timestamp, access, state,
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
    /// Whether the response served EHRs it does not name here.
    unnamed: bool,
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

    /// Records on `resp` that it served EHRs it does not name, which its
    /// operation's record then says.
    pub fn leave_unnamed(resp: &mut Response) {
        resp.extensions_mut()
            .get_or_insert_default::<Self>()
            .unnamed = true;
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
/// revealed, and each party a demographic query served, thousands of them
/// when an aggregate read as many.
///
/// Its fields are private so every writer goes through [`Self::add`], for the
/// reason [`AuditServedEhrs`] gives.
#[derive(Debug, Clone, Default)]
pub struct AuditServedParties {
    /// The disclosed parties, by container and class, in first-served order.
    parties: IndexMap<Uuid, PartyClass>,
    /// Whether the response served parties it does not name here.
    unnamed: bool,
}

impl AuditServedParties {
    /// Records on `resp` each of `parties`, a container and its class, the
    /// response does not record already, after those it does, so each is
    /// recorded once.
    pub fn add(resp: &mut Response, parties: impl IntoIterator<Item = (Uuid, PartyClass)>) {
        let mut parties = parties.into_iter().peekable();
        if parties.peek().is_none() {
            return;
        }
        let held = resp.extensions_mut().get_or_insert_default::<Self>();
        for (party, class) in parties {
            held.parties.entry(party).or_insert(class);
        }
    }

    /// Records on `resp` that it served parties it does not name, which its
    /// operation's record then says.
    pub fn leave_unnamed(resp: &mut Response) {
        resp.extensions_mut()
            .get_or_insert_default::<Self>()
            .unnamed = true;
    }

    /// The disclosed parties, by container and class, in first-served order.
    #[must_use]
    pub fn parties(&self) -> &IndexMap<Uuid, PartyClass> {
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
        unnamed: _,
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

/// The records of the parties a read disclosed beside the one it addressed
/// ([`AuditServedParties`]).
///
/// Several become the members of `operation`'s one entry, so they cost no
/// record each and none is returned. One alone gets the record a read of it by
/// id writes, under the operation's own event type, and so does each party of
/// an operation on an EHR, whose entry is that EHR's.
#[expect(
    clippy::too_many_arguments,
    reason = "the operation's record and the parts every record of the request is filled from"
)]
fn served_party_records(
    operation: &mut AuditEvent,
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
    if served.parties().len() > 1
        && operation.ehr_id.is_none()
        && operation.entry == EntryScope::ByDomain
    {
        operation.parties = Some(Arc::new(ServedParties {
            namespace: state.backend().party_namespace(),
            parties: served
                .parties()
                .iter()
                .map(|(party, class)| (*party, *class))
                .collect(),
        }));
        return Vec::new();
    }
    let mut records = Vec::with_capacity(served.parties().len());
    for party in served.parties().keys() {
        let mut event = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Demographic,
            EventOutcome::Success,
        );
        event.event_type = Some(EventType::rest(op));
        fill_common(&mut event, caller, client_ip.map(str::to_owned), timestamp);
        event.object_id = Some(party.to_string());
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
        let (person, source) = (Uuid::now_v7(), Uuid::now_v7());
        AuditServedParties::add(&mut resp, [(person, PartyClass::Person)]);
        AuditServedParties::add(
            &mut resp,
            [
                (source, PartyClass::Organisation),
                (person, PartyClass::Person),
            ],
        );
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
        assert_eq!(
            parties
                .parties()
                .iter()
                .map(|(id, class)| (*id, *class))
                .collect::<Vec<_>>(),
            [
                (person, PartyClass::Person),
                (source, PartyClass::Organisation)
            ]
        );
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
