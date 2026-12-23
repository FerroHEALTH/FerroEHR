// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each sink delivers to, what it delivered and why its last attempt
//! failed, as the operator reads it (#7882).
//!
//! The destination comes from the configuration this server started with. The
//! rest stands on the sink's cursors (`audit.delivery_cursor`), so every
//! replica answers the same and a restart loses none of it. Nothing here
//! names a record's content. No specification governs the report: our own
//! design.

use jiff::Timestamp;

use super::{AuditStore, CursorView, Sink};
use crate::db::acquire::acquire;
use crate::system_log::AuditError;

/// Where a sink delivers, from its configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// The repository's host.
    pub host: String,
    /// Its port.
    pub port: u16,
    /// When the client certificate the sink presents expires; `None` when it
    /// presents none.
    pub certificate_expires: Option<Timestamp>,
}

/// Why an attempt to deliver failed, as a class with no record content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryFailure {
    /// The connection could not be opened.
    Connection,
    /// The TLS handshake failed, as over a certificate that is not trusted.
    TlsHandshake,
    /// The repository did not answer within the timeout.
    Timeout,
    /// The record could not be written to the open connection.
    Write,
    /// The record was not sent, for a reason of no other class.
    NotSent,
    /// No credential could be had, or the repository did not accept it.
    Credentials,
    /// The repository answered this HTTP status, which may pass.
    Status(u16),
}

impl DeliveryFailure {
    /// The class as `audit.delivery_cursor.failure` holds it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connection => "connection",
            Self::TlsHandshake => "tls_handshake",
            Self::Timeout => "timeout",
            Self::Write => "write",
            Self::NotSent => "not_sent",
            Self::Credentials => "credentials",
            Self::Status(_) => "status",
        }
    }

    /// The HTTP status, for a [`Self::Status`].
    const fn status(self) -> Option<u16> {
        match self {
            Self::Status(status) => Some(status),
            _ => None,
        }
    }
}

/// One sink, as the operator reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SinkView {
    /// The sink.
    pub sink: &'static str,
    /// Whether this server's configuration names the sink.
    pub configured: bool,
    /// What it sends: `fhir_r4` or `dicom_syslog`.
    pub format: &'static str,
    /// Where it delivers; `None` for a sink the configuration does not name.
    pub destination: Option<DestinationView>,
    /// How many records it delivered since midnight UTC.
    pub delivered_today: i64,
    /// When its repository last accepted a record, an RFC 3339 instant.
    pub last_delivered_at: Option<String>,
    /// The records it has still to deliver.
    pub behind: i64,
    /// When the oldest of them was recorded, an RFC 3339 instant.
    pub oldest_waiting_at: Option<String>,
    /// How many records it parked.
    pub parked: i64,
    /// Why it cannot deliver; `None` once it delivered again.
    pub last_error: Option<FailureView>,
}

/// Where a sink delivers, as the operator reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DestinationView {
    /// The repository's host.
    pub host: String,
    /// Its port.
    pub port: u16,
    /// When the client certificate expires, an RFC 3339 instant.
    pub client_certificate_expires_at: Option<String>,
}

/// A failed attempt, as the operator reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FailureView {
    /// The class ([`DeliveryFailure::as_str`]).
    pub class: String,
    /// The HTTP status of the class `status`.
    pub status: Option<i32>,
    /// When the attempt failed, an RFC 3339 instant.
    pub at: String,
}

/// What the store holds of one cursor beside its position.
#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub(super) struct Progress {
    delivered_today: i64,
    delivered_at: Option<jiff_sqlx::Timestamp>,
    oldest: Option<jiff_sqlx::Timestamp>,
    failed_at: Option<jiff_sqlx::Timestamp>,
    failure: Option<String>,
    failure_status: Option<i32>,
}

/// The columns [`Progress`] reads of a cursor `c`.
macro_rules! progress {
    () => {
        "CASE WHEN c.delivered_on = (now() AT TIME ZONE 'UTC')::date \
              THEN c.delivered_count ELSE 0 END AS delivered_today, \
         c.delivered_at, c.failed_at, c.failure, c.failure_status, \
         CASE c.chain \
         WHEN 'system' THEN (SELECT e.recorded_at FROM audit.audit_event e \
                              WHERE e.seq > c.through_id ORDER BY e.seq LIMIT 1) \
         ELSE least((SELECT e.time_recorded FROM audit.access_log_entry e \
                      WHERE e.id > c.through_id AND e.render_policy_id IS NOT NULL \
                      ORDER BY e.id LIMIT 1), \
                    (SELECT m.time_recorded FROM audit.access_log_member m \
                       JOIN audit.access_log_entry e ON e.id = m.entry_id \
                      WHERE m.id > c.through_id AND e.render_policy_id IS NOT NULL \
                      ORDER BY m.id LIMIT 1)) END AS oldest"
    };
}
pub(super) use progress;

/// The RFC 3339 form of `at`.
fn instant(at: Timestamp) -> String {
    at.to_string()
}

/// `sink` from its `cursors` with what each holds, or `None` for a sink with
/// no cursor.
pub(super) fn sink_view(
    sink: Sink,
    cursors: &[(CursorView, Progress)],
    parked: i64,
    destination: Option<&Destination>,
) -> Option<SinkView> {
    let own: Vec<&(CursorView, Progress)> = cursors
        .iter()
        .filter(|(cursor, _)| cursor.sink == sink.as_str())
        .collect();
    let configured = own.first()?.0.configured;
    let delivered_at = own
        .iter()
        .filter_map(|(_, progress)| progress.delivered_at.map(jiff_sqlx::Timestamp::to_jiff))
        .max();
    let failed = own
        .iter()
        .filter_map(|(_, progress)| {
            Some((
                progress.failed_at?.to_jiff(),
                progress.failure.clone()?,
                progress.failure_status,
            ))
        })
        .max_by_key(|(at, _, _)| *at)
        .filter(|(at, _, _)| delivered_at.is_none_or(|delivered| *at > delivered));
    Some(SinkView {
        sink: sink.as_str(),
        configured,
        format: sink.format(),
        destination: destination.map(|to| DestinationView {
            host: to.host.clone(),
            port: to.port,
            client_certificate_expires_at: to.certificate_expires.map(instant),
        }),
        delivered_today: own
            .iter()
            .map(|(_, progress)| progress.delivered_today)
            .sum(),
        last_delivered_at: delivered_at.map(instant),
        behind: own.iter().map(|(cursor, _)| cursor.behind).sum(),
        oldest_waiting_at: own
            .iter()
            .filter_map(|(_, progress)| progress.oldest.map(jiff_sqlx::Timestamp::to_jiff))
            .min()
            .map(instant),
        parked,
        last_error: failed.map(|(at, class, status)| FailureView {
            class,
            status,
            at: instant(at),
        }),
    })
}

impl AuditStore {
    /// Notes that an attempt to deliver to `sink`'s repository failed for
    /// `failure`. It stands until the repository accepts or refuses a record.
    ///
    /// # Errors
    /// [`AuditError::Store`] when the statement fails.
    pub async fn note_failure(
        &self,
        sink: Sink,
        failure: DeliveryFailure,
    ) -> Result<(), AuditError> {
        sqlx::query(
            "UPDATE audit.delivery_cursor \
                SET failed_at = now(), failure = $2, failure_status = $3 WHERE sink = $1",
        )
        .bind(sink.as_str())
        .bind(failure.as_str())
        .bind(failure.status().map(i32::from))
        .execute(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(())
    }

    /// Asks every sink to deliver again each record it parked that the store
    /// still holds; returns how many. A record retention removed or replaced
    /// first has nothing left to deliver, so it stays as it is.
    ///
    /// # Errors
    /// [`AuditError::Store`] when the statement fails.
    pub async fn retry_every_parked(&self) -> Result<u64, AuditError> {
        let asked = sqlx::query(
            "UPDATE audit.delivery_parked SET retry = true \
              WHERE reason IN ('unrenderable', 'refused')",
        )
        .execute(&mut *acquire(&self.pool).await?)
        .await?;
        Ok(asked.rows_affected())
    }
}
