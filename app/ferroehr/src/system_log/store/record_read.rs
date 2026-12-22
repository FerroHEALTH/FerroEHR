// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The logical id of a stored audit record and the read of one record by
//! it, the FHIR R4 `read` of an `AuditEvent` beside the ITI-81 search.
//!
//! A record's place in the store is its chain and its position in that
//! chain: an access-log entry and a member of a grouped entry draw their
//! positions from one sequence, so the pair names one record of
//! `audit.audit_record`. Its id is `{chain}-{position}`, with the chain
//! written `system` or `access-log` (FHIR R4 `id`, `[A-Za-z0-9\-\.]{1,64}`).
//! The id is stable for the record: a position never moves. No openEHR spec
//! governs this: our own design; IHE ITI TF-2 §3.81 names the search alone
//! and leaves the read to FHIR R4 (`http.html#read`).

use std::fmt::Write as _;

use sqlx::Row as _;
use sqlx::postgres::PgRow;

use super::AuditStore;
use super::chains::AuditChain;
use crate::system_log::AuditError;

/// The logical id of one stored audit record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordId {
    /// The chain that holds it.
    pub chain: AuditChain,
    /// Its position in the chain.
    pub chain_seq: i64,
}

impl RecordId {
    /// The octets of the longest id: `access-log-` and the digits of [`i64::MAX`].
    const LONGEST: usize = 30;

    /// The chain as an id writes it.
    const fn chain_word(chain: AuditChain) -> &'static str {
        match chain {
            AuditChain::System => "system",
            AuditChain::AccessLog => "access-log",
        }
    }

    /// The id of the record `row` of `audit.audit_record` holds.
    ///
    /// # Errors
    /// [`AuditError::Store`] when a column does not read, and
    /// [`AuditError::Unreadable`] when the row names no chain.
    pub(crate) fn of_row(row: &PgRow) -> Result<Self, AuditError> {
        let chain_seq: i64 = row.try_get("chain_seq")?;
        let chain: &str = row.try_get("chain")?;
        let chain = AuditChain::named(chain).ok_or(AuditError::Unreadable {
            chain_seq,
            reason: "its chain is none the store keeps",
        })?;
        Ok(Self { chain, chain_seq })
    }
}

impl std::fmt::Display for RecordId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", Self::chain_word(self.chain), self.chain_seq)
    }
}

impl From<RecordId> for String {
    /// The id as `Display` writes it, in one allocation, since a page of the
    /// search writes one per record.
    fn from(id: RecordId) -> Self {
        let mut text = Self::with_capacity(RecordId::LONGEST);
        let _written = write!(text, "{id}");
        text
    }
}

impl std::str::FromStr for RecordId {
    type Err = UnknownRecordId;

    /// Reads an id [`RecordId`]'s `Display` writes, and nothing else: a
    /// position is a positive decimal with no sign and no leading zero.
    fn from_str(id: &str) -> Result<Self, Self::Err> {
        let (chain, position) = id.rsplit_once('-').ok_or(UnknownRecordId)?;
        let chain = AuditChain::ALL
            .into_iter()
            .find(|candidate| Self::chain_word(*candidate) == chain)
            .ok_or(UnknownRecordId)?;
        let canonical = !position.is_empty()
            && !position.starts_with('0')
            && position.bytes().all(|byte| byte.is_ascii_digit());
        if !canonical {
            return Err(UnknownRecordId);
        }
        // NOTE: a canonical decimal past i64::MAX names no position the store can hold.
        let chain_seq = position
            .parse::<i64>()
            .map_err(|_overflow| UnknownRecordId)?;
        Ok(Self { chain, chain_seq })
    }
}

/// An id that names no record this store could hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the id names no audit record this repository could hold")]
pub struct UnknownRecordId;

/// One record as the read serves it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadRecord {
    /// The record as a FHIR R4 `AuditEvent`, carrying its id.
    pub document: fhir_types::r4::audit_event::AuditEvent,
    /// The EHR the record is about, when it names one.
    pub ehr_id: Option<String>,
}

impl AuditStore {
    /// The record `id` names, rendered as the ITI-81 search serves it, with
    /// the EHR it is about; `None` when the store holds no such record, or
    /// a write still holds it.
    ///
    /// # Errors
    /// [`AuditError::Store`] when the read fails, and the rendering errors of
    /// a record that cannot be read back.
    pub async fn read(&self, id: RecordId) -> Result<Option<ReadRecord>, AuditError> {
        let Some(row) = self.row_at(id.chain, id.chain_seq).await? else {
            return Ok(None);
        };
        let (policy, stored) = self.record_of(&row).await?;
        let (event, subject) = crate::system_log::render::classified(stored, &policy.categories)?;
        let mut document =
            crate::system_log::fhir::to_resource(&event, &policy.context, subject.as_deref())?
                .into_resource();
        document.id = Some(id.into());
        Ok(Some(ReadRecord {
            document,
            ehr_id: event.ehr_id,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{AuditChain, RecordId, UnknownRecordId};

    #[test]
    fn an_id_reads_back_as_the_record_it_names() {
        for chain in AuditChain::ALL {
            let id = RecordId {
                chain,
                chain_seq: 4711,
            };
            assert_eq!(id.to_string().parse::<RecordId>(), Ok(id));
        }
        let longest = String::from(RecordId {
            chain: AuditChain::AccessLog,
            chain_seq: i64::MAX,
        });
        assert_eq!(longest.len(), RecordId::LONGEST);
        assert_eq!(longest, "access-log-9223372036854775807");
        assert_eq!(
            RecordId {
                chain: AuditChain::AccessLog,
                chain_seq: 12
            }
            .to_string(),
            "access-log-12"
        );
    }

    #[test]
    fn an_id_outside_the_written_form_names_no_record() {
        for id in [
            "",
            "system",
            "system-",
            "system-0",
            "system-01",
            "system-+1",
            "system--1",
            "system-1a",
            "access_log-1",
            "ledger-1",
            "system-9223372036854775808",
        ] {
            assert_eq!(id.parse::<RecordId>(), Err(UnknownRecordId), "{id}");
        }
    }
}
