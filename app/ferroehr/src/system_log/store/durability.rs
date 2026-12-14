// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which system records answer before their commit is flushed: those of an
//! operation that touches no personal electronic health data (Regulation
//! (EU) 2025/327 Annex II 3.2 covers access to such data alone). No
//! specification governs the timing: our own design.

use sqlx::Connection;
use sqlx::postgres::{PgConnection, Postgres};

use super::AuditRecord;
use crate::system_log::event::{AccessDomain, ObjectClass};

impl super::AuditStore {
    /// Stops the gathered writer's watch once every entry it answered before
    /// its flush is durable (#7674); call it before the process ends.
    #[cfg_attr(
        not(feature = "fhir"),
        expect(clippy::unused_async, reason = "a slim build has no gathered writer")
    )]
    pub async fn retire_gathered(&self) {
        #[cfg(feature = "fhir")]
        self.group.retire().await;
    }
}

/// Whether every one of `records` is a system record of an operation that
/// touches no personal electronic health data: no access-log entry, no
/// subject, the system domain, and no authentication, whose record stays
/// durable before the answer as a security event.
pub(super) fn touch_no_health_data(records: &[AuditRecord]) -> bool {
    records.iter().all(|record| {
        record.entry.is_none()
            && !writes_entry(record)
            && record.subject.is_none()
            && record.event.domain == AccessDomain::System
            && record.event.object != ObjectClass::Authentication
    })
}

/// Whether `record`'s access writes an access-log entry.
#[cfg(feature = "fhir")]
fn writes_entry(record: &AuditRecord) -> bool {
    crate::access_log::entry::writes_entry(&record.event)
}

/// Whether `record`'s access writes an access-log entry: never in a slim build.
#[cfg(not(feature = "fhir"))]
fn writes_entry(_record: &AuditRecord) -> bool {
    false
}

/// A transaction on `conn` whose commit is flushed before it returns when
/// `flushed`, and otherwise left to the write-ahead log writer.
///
/// # Errors
/// The store errors when a statement fails.
pub(super) async fn begin(
    conn: &mut PgConnection,
    flushed: bool,
) -> Result<sqlx::Transaction<'_, Postgres>, sqlx::Error> {
    let mut tx = conn.begin().await?;
    if !flushed {
        // NOTE: PostgreSQL docs §28.4, the commit mode is read when the commit begins.
        sqlx::query("SET LOCAL synchronous_commit = off")
            .execute(&mut *tx)
            .await?;
    }
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::{AuditRecord, touch_no_health_data};
    use crate::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};

    fn record(action: EventActionCode, object: ObjectClass) -> AuditRecord {
        AuditRecord {
            event: AuditEvent::new(action, object, EventOutcome::Success),
            subject: None,
            entry: None,
        }
    }

    /// A template read answers before its flush; an authentication, an EHR
    /// read and a party read do not.
    #[test]
    fn only_records_of_no_health_data_skip_the_flush() {
        assert!(touch_no_health_data(&[record(
            EventActionCode::Read,
            ObjectClass::Template
        )]));
        for object in [
            ObjectClass::Authentication,
            ObjectClass::Composition,
            ObjectClass::Demographic,
        ] {
            assert!(
                !touch_no_health_data(&[record(EventActionCode::Read, object)]),
                "{object:?}"
            );
        }
        let mut subject = record(EventActionCode::Read, ObjectClass::Template);
        subject.subject = Some("patient-42".to_owned());
        assert!(
            !touch_no_health_data(&[subject]),
            "a record naming a subject"
        );
    }
}
