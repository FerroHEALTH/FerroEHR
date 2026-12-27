// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry of a query that served parties, and its kept shared part.

use super::super::{IntakeEntry, row_columns};
use super::{index_of, kept_and_fresh, keyed_entry};
use crate::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};

/// A demographic query that served several parties stores the bytes and the
/// digest a fresh rendering stores, its shared part among them, and a reader
/// joins them back into the entry it wrote.
#[test]
fn a_query_that_served_parties_keeps_its_shared_part() {
    use crate::access_log::member::PartyClass;
    use crate::system_log::event::{AccessDomain, QueryNaming, ServedParties};
    let mut event = AuditEvent::new(
        EventActionCode::Execute,
        ObjectClass::Query,
        EventOutcome::Success,
    );
    event.domain = AccessDomain::Demographic;
    event.user_id = "alice".to_owned();
    event.request_id = Some("of-parties".to_owned());
    event.result_count = Some(2);
    event.query = Some(QueryNaming::of("AQL", "SELECT p FROM PARTY p", None));
    event.parties = Some(std::sync::Arc::new(ServedParties {
        namespace: "demographic".into(),
        parties: vec![
            (uuid::Uuid::from_u128(1), PartyClass::Person),
            (uuid::Uuid::from_u128(2), PartyClass::Role),
        ],
    }));
    let parts = crate::access_log::shared_key::SharedParts::default();
    for round in ["miss", "hit"] {
        let (kept, fresh) = kept_and_fresh(&event, None, &parts).expect("an entry");
        let (_, shared, ..) = kept.as_ref().expect("the entry is admitted");
        assert!(shared.is_some(), "{round}: who asked is kept");
        assert_eq!(kept, fresh, "{round}");
    }
    let (entry, key) = keyed_entry(&event, None).expect("an entry");
    let stored = IntakeEntry::keyed(&mut entry.clone(), Some(index_of(&event)), &key, &parts)
        .expect("the intake form");
    let shared = stored.shared.as_ref().map(|part| part.text.as_str());
    let columns = row_columns(&stored.derived, stored.index.as_ref()).expect("the columns");
    let read =
        crate::access_log::stored_form::parts::assemble::whole(&stored.row, shared, &columns)
            .expect("the parts join");
    let whole = crate::access_log::store::canonical_form(&entry).expect("the canonical form");
    assert_eq!(read, whole);
}
