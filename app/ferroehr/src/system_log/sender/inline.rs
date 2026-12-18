// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records a write's guarded statement writes beside its CONTRIBUTION
//! in place of a reservation, where the audit store shares the clinical
//! database (#7557). No specification governs it: our own design.

#[cfg(feature = "fhir")]
use std::sync::Arc;

use super::AuditSender;
use crate::system_log::AuditError;
use crate::system_log::event::AuditEvent;
use crate::telemetry::stage::{self, Stage};

impl AuditSender {
    /// [`Self::record`] held under `reservation`, written on `conn`, a
    /// connection of the audit pool the write took before its own (#5964),
    /// naming the subject of the EHR the write creates as `created` says;
    /// unless `inline` and every record is an access-log entry: those are
    /// rendered into the values the write's guarded statement writes beside
    /// its CONTRIBUTION (#7557), and nothing is held. A write that took no
    /// audit connection gets back the records it must hold
    /// ([`Recorded::Unwritten`], #7743).
    ///
    /// # Errors
    /// As [`Self::record`].
    pub(crate) async fn record_or_inline(
        &self,
        #[cfg_attr(
            not(feature = "fhir"),
            expect(
                unused_mut,
                reason = "only the fhir feature lends the connection to the entries"
            )
        )]
        mut conn: Option<&mut sqlx::PgConnection>,
        (events, created): (
            Vec<AuditEvent>,
            Option<&crate::system_log::reservation::Created>,
        ),
        (reservation, inline): (uuid::Uuid, bool),
    ) -> Result<Recorded, AuditError> {
        let rendered = stage::instrument(Stage::Entry, self.rendered(events, created));
        let Some((records, ends, count)) = rendered.await else {
            return Ok(Recorded::Written(None));
        };
        #[cfg(feature = "fhir")]
        let records = if inline {
            let rows = self.inner.store.inline_rows(conn.as_deref_mut(), records);
            match stage::instrument(Stage::Entry, rows).await {
                Ok(Ok(entries)) => {
                    let beside = match self.inner.store.group().beside(entries) {
                        Ok(beside) => Arc::new(beside),
                        Err(error) => {
                            return self
                                .settled(count, false, None, Err(error.into()))
                                .map(|()| Recorded::Written(None));
                        }
                    };
                    return Ok(Recorded::Written(Some(Inline { count, beside })));
                }
                Ok(Err(records)) => records,
                Err(error) => {
                    return self
                        .settled(count, false, None, Err(error))
                        .map(|()| Recorded::Written(None));
                }
            }
        } else {
            records
        };
        #[cfg(not(feature = "fhir"))]
        debug_assert!(
            !inline,
            "only the fhir feature writes entries in the write's transaction"
        );
        let rendered = Rendered {
            records,
            ends,
            count,
        };
        match conn {
            Some(conn) => self
                .write_rendered(conn, rendered, reservation)
                .await
                .map(|()| Recorded::Written(None)),
            None => Ok(Recorded::Unwritten(rendered)),
        }
    }

    /// The `rendered` records held under `reservation`, written on `conn`, a
    /// connection of the audit pool.
    ///
    /// # Errors
    /// As [`Self::record`].
    pub(crate) async fn write_rendered(
        &self,
        conn: &mut sqlx::PgConnection,
        rendered: Rendered,
        reservation: uuid::Uuid,
    ) -> Result<(), AuditError> {
        let Rendered {
            records,
            ends,
            count,
        } = rendered;
        let write = self
            .inner
            .store
            .write_held_on(conn, records, &ends, reservation);
        self.wrote(count, true, stage::instrument(Stage::Entry, write))
            .await
    }

    /// Forget what the intake writers learned the store holds, after a
    /// guarded statement carrying entries was refused for a part or token
    /// the store no longer holds.
    #[cfg(feature = "fhir")]
    pub(crate) fn forget_intake(&self) {
        self.inner.store.group().forget();
    }

    /// Meters `inline`, whose write committed with its entries, teaches the
    /// intake writers what it stored, and wakes the chainer.
    #[cfg(feature = "fhir")]
    pub(crate) fn inline_committed(&self, inline: Inline) {
        let Inline { count, beside } = inline;
        self.inner.store.group().stored(&beside);
        // NOTE: our own design (#7557), a committed write's entries are written, so this is Ok.
        let _metered = self.settled(count, false, None, Ok(()));
    }
}

/// The access-log entries a write's guarded statement writes beside its
/// CONTRIBUTION, so they commit with it and no reservation holds them
/// (#7557). No specification governs it: our own design.
#[cfg(feature = "fhir")]
#[derive(Debug)]
pub(crate) struct Inline {
    /// How many records they are.
    count: u64,
    /// Their values as a guarded write's statement carries them.
    beside: Arc<crate::access_log::intake::beside::BesideIntake>,
}

#[cfg(feature = "fhir")]
impl Inline {
    /// The values a guarded write's statement carries to write the entries
    /// beside its CONTRIBUTION (#7557).
    pub(crate) fn beside(&self) -> Arc<crate::access_log::intake::beside::BesideIntake> {
        Arc::clone(&self.beside)
    }
}

/// What [`AuditSender::record_or_inline`] did with a write's records.
#[derive(Debug)]
pub(crate) enum Recorded {
    /// It held them under the reservation, or there were none; or, with the
    /// values, the write's guarded statement writes them beside its
    /// CONTRIBUTION.
    Written(Option<Inline>),
    /// They are to be held, on an audit connection the write did not take.
    Unwritten(Rendered),
}

/// A write's records rendered for the store, with their retention ends and
/// how many they are.
#[derive(Debug)]
pub(crate) struct Rendered {
    records: Vec<crate::system_log::store::AuditRecord>,
    ends: Vec<crate::system_log::store::RecordEnd>,
    count: u64,
}

/// Without the `fhir` feature no write inserts its entries itself.
#[cfg(not(feature = "fhir"))]
pub(crate) type Inline = std::convert::Infallible;
