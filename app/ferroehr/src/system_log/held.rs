// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access records of a run that may not be the request's answer (#7012).
//!
//! A ride decides on the party copies as they stand and is answered only once
//! the store's revisions its statements read show the copies held them
//! (`party_binding::request::ride`, #6320); a run the store overtook is
//! dropped and the request runs again on the path that reads the store
//! first. The log records every access event (Regulation (EU) 2025/327
//! Annex II point 3.2, `docs/law/eu/ehds/text.html`), and a dropped run
//! answered nothing, so its rerun records the one access event the caller
//! received: a record the run writes through
//! [`crate::service::FerroEhrService::record_events`] waits here until the
//! run is known to be the answer, and goes with the run when it is not. A ride
//! never writes, so no write lands without its record. No openEHR spec governs
//! the ride: our own design.

use std::cell::RefCell;
use std::future::Future;

use crate::system_log::event::AuditEvent;

tokio::task_local! {
    /// The records held for the running run.
    static HELD: RefCell<Vec<AuditEvent>>;
}

/// Runs `fut` and returns its output with the records it held.
///
/// Every record `fut` writes through
/// [`crate::service::FerroEhrService::record_events`] is held, in the order
/// written; the caller writes them once the run is the answer, and drops them
/// otherwise.
pub async fn holding<F: Future>(fut: F) -> (F::Output, Vec<AuditEvent>) {
    HELD.scope(RefCell::new(Vec::new()), async move {
        let output = fut.await;
        let held = HELD.with(RefCell::take);
        (output, held)
    })
    .await
}

/// Holds `events` for the running [`holding`] scope; outside one, gives them
/// back to be written now.
pub(crate) fn hold(events: Vec<AuditEvent>) -> Option<Vec<AuditEvent>> {
    let mut events = Some(events);
    // NOTE: tokio LocalKey::try_with, outside a holding run every record is written at once.
    let _outside = HELD.try_with(|held| {
        if let Some(events) = events.take() {
            held.borrow_mut().extend(events);
        }
    });
    events
}

#[cfg(test)]
mod tests {
    use super::{hold, holding};
    use crate::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};

    fn event() -> AuditEvent {
        AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Demographic,
            EventOutcome::Success,
        )
    }

    #[tokio::test]
    async fn a_holding_run_keeps_its_records_and_others_write_at_once() {
        assert_eq!(
            hold(vec![event()]).map(|events| events.len()),
            Some(1),
            "outside a holding run a record is given back to be written"
        );
        let (returned, held) = holding(async { hold(vec![event(), event()]).is_none() }).await;
        assert!(returned, "inside one it is held");
        assert_eq!(held.len(), 2, "and handed to the run's caller");
        let ((), none) = holding(async {}).await;
        assert!(none.is_empty(), "a run that records nothing holds nothing");
    }
}
