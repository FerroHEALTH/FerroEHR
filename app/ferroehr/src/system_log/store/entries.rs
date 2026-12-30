// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access-log entry as the stored record of the access it covers, and
//! its projection as the document the ITI-81 search and the FHIR Feed serve
//! (#5127).
//!
//! A record whose access writes an entry is stored as the entry alone, in the
//! access log's own chain, apart from the `audit_event` records, with the
//! columns the search filters on, read from the entry's projection, and the
//! render policy that projection is written under on the entry's own row
//! (`migrations/audit/0004_baseline_access_log.sql`). A read renders the
//! document from the entry's content. The entry is written into the intake
//! before the response and chained after
//! (`migrations/audit/0006_baseline_intake.sql`). A record read back
//! from its entry ([`EntryScope::Written`]) is never stored again. No openEHR
//! spec governs audit storage: our own design.

use std::collections::BTreeSet;
use std::sync::Arc;

use openehr_base::containers::NonEmptyVec;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::access_log_tombstone::AccessLogTombstone;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use sqlx::postgres::{PgConnection, PgRow};
use sqlx::{Connection, Row};

use crate::access_log::intake::{EntryToken, IndexRow, IntakeEntry, IntakeMember};

use super::chains::AuditChain;
use super::writers::Pinned;
use super::{AuditRecord, AuditStore, RecordEnd, stored_record};
use crate::access_log::store::AccessLogStore;
use crate::system_log::AuditError;
use crate::system_log::event::{AuditEvent, EntryScope, EventOutcome};
use crate::system_log::render::{CompiledPolicy, StoredRecord};

/// The records of a batch that are stored by their columns, with their
/// retention ends, and the records that are stored as their entry; a record
/// read back from its entry is neither.
pub(super) fn split(
    records: Vec<AuditRecord>,
    ends: &[RecordEnd],
) -> (Vec<AuditRecord>, Vec<RecordEnd>, Vec<AuditRecord>) {
    let mut rows = Vec::new();
    let mut row_ends = Vec::new();
    let mut entries = Vec::new();
    for (index, record) in records.into_iter().enumerate() {
        if record.event.entry == EntryScope::Written {
            continue;
        }
        if record.entry.is_some() {
            entries.push(record);
        } else {
            row_ends.extend(ends.get(index).copied());
            rows.push(record);
        }
    }
    (rows, row_ends, entries)
}

/// The intake rows of a batch of entries: each one's uid and its row.
pub(super) type EntryRows = (Vec<uuid::Uuid>, Vec<IntakeEntry>);

/// Writes `intake` on `conn`, held under `reserved_by` when it names a
/// reservation, with every shared part and token sent as text.
///
/// # Errors
/// [`AuditError::AccessLog`] when the statement fails.
pub(super) async fn insert(
    conn: &mut PgConnection,
    intake: &[IntakeEntry],
    reserved_by: Option<uuid::Uuid>,
) -> Result<(), AuditError> {
    crate::access_log::intake::take_in(
        conn,
        intake,
        reserved_by,
        &BTreeSet::new(),
        &crate::access_log::intake::tokens::KnownTokens::default(),
    )
    .await?;
    Ok(())
}

impl AuditStore {
    /// Write the entries `records` carry on `conn`, which holds no
    /// transaction, held under `reservation`, in one statement that commits
    /// on its own and sends only what the gathered writers do not know the
    /// store holds ([`crate::access_log::intake::GroupWriter::write_on`]).
    ///
    /// # Errors
    /// As [`Self::entry_rows`], and the store's.
    #[cfg(feature = "fhir")]
    pub(super) async fn held_entries_on(
        &self,
        conn: &mut PgConnection,
        writing: &Pinned,
        records: Vec<AuditRecord>,
        reservation: uuid::Uuid,
    ) -> Result<(), AuditError> {
        let entered = self.with_entries(writing, records).await?;
        let (_, intake) = self.entry_rows(writing, entered).await?;
        self.group()
            .write_on(conn, &intake, Some(reservation))
            .await?;
        Ok(())
    }

    /// The intake rows of `records`, which the write they record writes in
    /// its own statement (#7557), with their render policies registered
    /// on `conn`, a connection of the store's pool; `records` back when one
    /// is no access-log entry or groups members (#7667), which only a held
    /// write takes, or when a policy is yet to be registered and the write
    /// took no connection of the store's pool (#7743).
    ///
    /// # Errors
    /// As [`Self::write`].
    #[cfg(feature = "fhir")]
    pub async fn inline_rows(
        &self,
        conn: Option<&mut PgConnection>,
        records: Vec<AuditRecord>,
    ) -> Result<Result<Vec<IntakeEntry>, Vec<AuditRecord>>, AuditError> {
        if !Self::only_entries(&records) || records.iter().any(|record| !record.members.is_empty())
        {
            return Ok(Err(records));
        }
        let writing = self.writing.pin();
        match conn {
            Some(conn) => Self::register_policies_on(conn, &writing, &records).await?,
            None if !Self::all_registered(&writing, &records) => return Ok(Err(records)),
            None => {}
        }
        let entered = self.with_entries(&writing, records).await?;
        let (_, intake) = self.entry_rows(&writing, entered).await?;
        Ok(Ok(intake))
    }

    /// The intake rows of the entries `records` carry, with each one's uid,
    /// in their order. The index row is read from the record of the access,
    /// and the search tokens from the entry's projection under the policy it
    /// is written under (#7552).
    ///
    /// # Errors
    /// [`AuditError::AccessLog`] when an entry has no stored form, the
    /// projection errors of the index rows, and the
    /// [`crate::system_log::render::RenderPolicy::compile`] errors.
    pub(super) async fn entry_rows(
        &self,
        writing: &Pinned,
        records: Vec<AuditRecord>,
    ) -> Result<EntryRows, AuditError> {
        let mut uids = Vec::with_capacity(records.len());
        let mut intake = Vec::with_capacity(records.len());
        for record in records {
            let Some(mut entry) = record.entry else {
                continue;
            };
            let grouped = record.members;
            let written = writing.of(&record.event);
            let digest = Self::registered(&written)?.digest.clone();
            let policy = written.compiled().await?;
            let index = index_row(&record.event, record.subject, digest);
            let key = crate::access_log::shared_key::SharedKey::of(
                record.event,
                &entry.system_id,
                &entry.retention,
            )?;
            uids.push(uuid::Uuid::parse_str(entry.uid.value()).map_err(AuditError::EntryUid)?);
            let keyed = IntakeEntry::keyed(&mut entry, Some(index), &key, &self.shared_parts)?;
            // NOTE: our own design (#7213), entries whose stored parts are equal under one policy
            // have the same search tokens, so the writer derives them once.
            let token_key = keyed.token_key();
            let tokens = self
                .entry_tokens
                .entries
                .get_with(token_key, || entry_tokens(&entry, &policy));
            // NOTE: our own design (#7667), a member's tokens follow from its group's stored parts
            // and its own facts, so members alike take them from a cache of their own.
            let members = grouped
                .into_iter()
                .map(|member| {
                    let tokens = self
                        .entry_tokens
                        .members
                        .try_get_with(member.token_key(&token_key), || {
                            member_tokens(&entry, &member, &policy)
                        })?;
                    Ok(IntakeMember { member, tokens })
                })
                .collect::<Result<Vec<_>, AuditError>>()?;
            intake.push(keyed.with_tokens(tokens).with_members(members));
        }
        Ok((uids, intake))
    }

    /// `records`, each whose access writes an access-log entry carrying it:
    /// the drain's records carry theirs, and the store builds the entry of any
    /// other under the policy it is written under, so no access the log
    /// covers is stored by its columns. The time of a record it builds the
    /// entry of is cut to the microsecond the store keeps, as the drain cuts
    /// its own, so the entry's `time_recorded` is the instant its index holds.
    ///
    /// # Errors
    /// The [`crate::system_log::render::RenderPolicy::compile`] errors.
    pub(super) async fn with_entries(
        &self,
        writing: &Pinned,
        mut records: Vec<AuditRecord>,
    ) -> Result<Vec<AuditRecord>, AuditError> {
        for record in &mut records {
            if record.entry.is_none() && crate::access_log::entry::writes_entry(&record.event) {
                record.event.timestamp =
                    crate::system_log::content_digest::to_microsecond(record.event.timestamp);
                let policy = writing.of(&record.event).compiled().await?;
                record.entry = crate::access_log::entry::for_store(
                    &record.event,
                    record.subject.as_deref(),
                    &policy.context,
                );
            }
        }
        Ok(records)
    }
    /// Replace the access-log entry `uid` by its tombstone, removed at
    /// `time_removed` on `grounds`, and write `event`, the record of the
    /// change, into the intake as its own entry, in one transaction, so the
    /// log holds the tombstone and the record of its making or neither;
    /// `None` when no entry has the uid.
    ///
    /// Every intake row is chained first, so an entry written moments ago is
    /// in the log the tombstone replaces it in, and the record of the
    /// erasure is chained before this returns. The record is written once,
    /// as its entry, and the act tells its write recorder so, which leaves the
    /// operator's act no second record of it.
    ///
    /// # Errors
    /// [`AuditError::AccessLog`] when the tombstone or the entry cannot be
    /// written, the chaining errors of [`Self::settle`], and the projection
    /// and store errors of the index row.
    pub async fn erase_entry(
        &self,
        uid: &str,
        time_removed: DvDateTime,
        grounds: NonEmptyVec<DvCodedText>,
        event: &AuditEvent,
    ) -> Result<Option<AccessLogTombstone>, AuditError> {
        self.settle(super::intake::Chains::BOTH).await?;
        let record = AuditRecord {
            event: event.clone(),
            subject: None,
            entry: None,
            members: Vec::new(),
        };
        let writing = self.writing.pin();
        let recorded = self.with_entries(&writing, vec![record]).await?;
        self.register_policies(&writing, &recorded).await?;
        let (_, intake) = self.entry_rows(&writing, recorded).await?;
        let mut conn = crate::db::acquire::acquire(&self.pool).await?;
        let mut tx = conn.begin().await?;
        let tombstone = AccessLogStore::tombstone_in(&mut tx, uid, time_removed, grounds).await?;
        if tombstone.is_none() {
            return Ok(None);
        }
        insert(&mut tx, &intake, None).await?;
        // NOTE: our own design (#5762), the audit domain's own store, whose records are this transaction's
        // rows.
        tx.commit().await?;
        // NOTE: our own design (#5879), the connection goes back before the chain settles, which
        // would otherwise wait for a second one while every connection is held so.
        drop(conn);
        self.settle(super::intake::Chains::BOTH).await?;
        Ok(tombstone)
    }

    /// The row of `audit.audit_record` at position `chain_seq` of `chain`.
    ///
    /// # Errors
    /// [`AuditError::Store`] when the read fails.
    pub(super) async fn row_at(
        &self,
        chain: AuditChain,
        chain_seq: i64,
    ) -> Result<Option<PgRow>, AuditError> {
        Ok(sqlx::query(ROW_AT.as_str())
            .bind(chain.as_str())
            .bind(chain_seq)
            .fetch_optional(&mut *crate::db::acquire::acquire(&self.pool).await?)
            .await?)
    }

    /// The audit record at position `chain_seq` of `chain`, with its
    /// classification computed again and the subject of care of its EHR, as
    /// its projections read it; `None` when no record holds the position.
    ///
    /// # Errors
    /// [`AuditError::Store`] when the read fails, and the errors of
    /// reading the row and of the classification.
    pub async fn record(
        &self,
        chain: AuditChain,
        chain_seq: i64,
    ) -> Result<Option<(AuditEvent, Option<String>)>, AuditError> {
        let row = self.row_at(chain, chain_seq).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let (policy, stored) = self.record_of(&row).await?;
        crate::system_log::render::classified(stored, &policy.categories).map(Some)
    }

    /// The record `row` of `audit.audit_record` holds, and the policy it is
    /// rendered under: an entry read from its content, any other record from
    /// its columns.
    ///
    /// # Errors
    /// As [`Self::record_of_with`].
    pub(crate) async fn record_of(
        &self,
        row: &PgRow,
    ) -> Result<(Arc<CompiledPolicy>, StoredRecord), AuditError> {
        let shared = row.try_get("shared_part")?;
        self.record_of_with(row, shared).await
    }

    /// The record `row` of `audit.audit_record` holds, and the policy it is
    /// rendered under: an entry read from its content and `shared`, its
    /// shared part, any other record from its columns.
    ///
    /// # Errors
    /// [`AuditError::Unreadable`] and [`AuditError::UnreadableJson`] when the
    /// row or its policy does not read, [`AuditError::Recorded`] when an
    /// entry does not read as an audit record.
    pub(crate) async fn record_of_with(
        &self,
        row: &PgRow,
        shared: Option<&str>,
    ) -> Result<(Arc<CompiledPolicy>, StoredRecord), AuditError> {
        if row.try_get::<Option<&str>, _>("entry_type")?.is_none() {
            let (digest, stored) = stored_record(row)?;
            let policy = self.policy(stored.chain_seq, digest).await?;
            return Ok((policy, stored));
        }
        let chain_seq: i64 = row.try_get("chain_seq")?;
        let entry: AccessLogEntry = crate::access_log::store::stored_with(row, shared)?;
        let digest: &[u8] = row.try_get("render_policy")?;
        let policy = self.policy(chain_seq, digest).await?;
        let stored = crate::access_log::recorded::stored(&entry, chain_seq)?;
        Ok((policy, stored))
    }

    /// The typed FHIR R4 `AuditEvent` of a stored row, an access-log entry's
    /// with `shared` as its shared part, rendered under the policy it names.
    ///
    /// # Errors
    /// [`AuditError::Unreadable`] and [`AuditError::UnreadableJson`] when the
    /// row or its policy does not read.
    #[cfg(feature = "fhir")]
    pub(super) async fn resource(
        &self,
        row: &PgRow,
        shared: Option<&str>,
    ) -> Result<ihe_atna::balp::AuditEventResource, AuditError> {
        let (policy, stored) = self.record_of_with(row, shared).await?;
        crate::system_log::render::render(stored, &policy)
    }

    /// The FHIR R4 `AuditEvent` of each of `rows`, an ITI-81 page in its
    /// order, which carries each shared part on the first record naming it
    /// (`shared_digest`), so the records after it reuse that text (#6244). With
    /// `summaries_left_out` each is served without the name of its query, what sums up
    /// the objects of its access and, unless it names them, its grounds
    /// ([`TrailReader::DelayedPerson`](super::TrailReader)).
    ///
    /// # Errors
    /// [`AuditError::Unreadable`] for a record whose shared part is on no
    /// earlier record of the page, and the errors of [`Self::resource`].
    #[cfg(feature = "fhir")]
    pub(super) async fn page_documents(
        &self,
        rows: &[PgRow],
        summaries_left_out: bool,
    ) -> Result<Vec<fhir_types::r4::audit_event::AuditEvent>, AuditError> {
        let mut parts: std::collections::BTreeMap<&[u8], &str> = std::collections::BTreeMap::new();
        let mut documents = Vec::with_capacity(rows.len());
        for row in rows {
            let digest: Option<&[u8]> = row.try_get("shared_digest")?;
            let carried: Option<&str> = row.try_get("shared_part")?;
            let part = match digest {
                None => carried,
                Some(digest) => {
                    if let Some(text) = carried {
                        parts.insert(digest, text);
                    }
                    let Some(text) = parts.get(digest).copied() else {
                        return Err(AuditError::Unreadable {
                            chain_seq: row.try_get("chain_seq")?,
                            reason: "its shared part is on no earlier record of the page",
                        });
                    };
                    Some(text)
                }
            };
            let (policy, mut stored) = self.record_of_with(row, part).await?;
            let named = summaries_left_out
                .then(|| crate::system_log::withheld::leave_grounds_out(&mut stored.event));
            let mut document = crate::system_log::render::render(stored, &policy)?.into_resource();
            if let Some(named) = named {
                crate::system_log::withheld::leave_summaries_out(&mut document, named);
            }
            document.id = Some(super::record_read::RecordId::of_row(row)?.into());
            documents.push(document);
        }
        Ok(documents)
    }
}

/// The ITI-81 search tokens of `facts`, the search facts of the rendering
/// of `event`; none, metered and logged, when it could not be rendered,
/// since it cannot be served either.
pub(super) fn tokens_of(
    facts: Result<Vec<ihe_atna::balp::search::SearchFact<'static>>, AuditError>,
    event: &AuditEvent,
) -> BTreeSet<crate::system_log::search::SearchToken> {
    match facts {
        Ok(facts) => crate::system_log::search::fact_tokens(facts, event),
        Err(e) => {
            crate::telemetry::metrics::metrics()
                .atna_audit_serialize_failed
                .add(1, &[]);
            tracing::warn!("ATNA audit record stored without search tokens: {e}");
            BTreeSet::new()
        }
    }
}

/// The index row of the entry whose record is `event`, written under the
/// policy `digest`, its search tokens still to be filled in.
pub(crate) fn index_row(event: &AuditEvent, subject: Option<String>, digest: Vec<u8>) -> IndexRow {
    let nonempty = |value: &str| (!value.is_empty()).then(|| value.to_owned());
    IndexRow {
        action: event.action.as_code(),
        outcome: match event.outcome {
            EventOutcome::Success => 0,
            EventOutcome::MinorFailure => 4,
            EventOutcome::SeriousFailure => 8,
        },
        principal: nonempty(&event.user_id),
        patient_id: subject,
        resource_id: event.object_id.clone(),
        request_id: event.request_id.clone(),
        client_ip: event.client_ip.clone(),
        // NOTE: no specification governs this: our own design; only a classified access names its
        // EHR in the index, as only its EHDS access record names it.
        ehr_id: event.category.as_ref().and(event.ehr_id.clone()),
        render_policy: digest,
    }
}

/// The search tokens of `member`'s rendering: `group`, its group's entry,
/// under the member's EHR or party with its subject, as every reader renders it
/// ([`crate::access_log::member::Member::dressed`]).
///
/// # Errors
/// [`AuditError::AccessLog`] when the group's access details do not read.
fn member_tokens(
    group: &AccessLogEntry,
    member: &crate::access_log::member::Member,
    policy: &CompiledPolicy,
) -> Result<Vec<EntryToken>, AuditError> {
    let entry = member
        .clone()
        .dressed(group.clone())
        .map_err(crate::access_log::store::AccessLogError::Member)?;
    Ok(entry_tokens(&entry, policy))
}

/// The read of the record at one chain position, its text built once (#6467).
static ROW_AT: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| row_at_statement(AuditChain::System, 0).0);

/// The read of the record at position `chain_seq` of `chain`, with its values.
fn row_at_statement(chain: AuditChain, chain_seq: i64) -> (String, sea_query_sqlx::SqlxValues) {
    use sea_query::{Alias, Expr, ExprTrait, PostgresQueryBuilder};
    use sea_query_sqlx::SqlxBinder as _;

    super::newest_first(
        sea_query::Cond::all()
            .add(Expr::col(Alias::new("chain")).eq(chain.as_str()))
            .add(Expr::col(Alias::new("chain_seq")).eq(chain_seq)),
    )
    .build_sqlx(PostgresQueryBuilder)
}

/// The most entries' search tokens [`EntryTokens`] keeps before it starts
/// again.
const KEPT_TOKENS: usize = 4096;

/// The search tokens of the entries a store has written, by their
/// [`IntakeEntry::token_key`], so an entry whose stored parts another entry
/// had under the same policy takes that entry's tokens (#7552), and of its
/// members, by [`crate::access_log::member::Member::token_key`] (#7667).
#[derive(Debug, Default)]
pub(crate) struct EntryTokens {
    /// The entries' tokens.
    entries: KeptTokens,
    /// The members' tokens, kept apart so no member evicts an entry's.
    members: KeptTokens,
}

/// Search tokens by a key, at most [`KEPT_TOKENS`] of them.
#[derive(Debug, Default)]
struct KeptTokens {
    kept: std::sync::Mutex<std::collections::BTreeMap<[u8; 32], Arc<[EntryToken]>>>,
}

impl KeptTokens {
    /// The tokens kept for `key`, or those `derive` gives, which are then
    /// kept.
    fn get_with(
        &self,
        key: [u8; 32],
        derive: impl FnOnce() -> Vec<EntryToken>,
    ) -> Arc<[EntryToken]> {
        match self.try_get_with(key, || Ok::<_, std::convert::Infallible>(derive())) {
            Ok(tokens) => tokens,
            Err(never) => match never {},
        }
    }

    /// The tokens kept for `key`, or those `derive` gives, which are then
    /// kept.
    ///
    /// # Errors
    /// The error of `derive`, when it fails; nothing is kept then.
    fn try_get_with<E>(
        &self,
        key: [u8; 32],
        derive: impl FnOnce() -> Result<Vec<EntryToken>, E>,
    ) -> Result<Arc<[EntryToken]>, E> {
        let kept = |map: &std::collections::BTreeMap<_, Arc<[EntryToken]>>| map.get(&key).cloned();
        let lock = || {
            self.kept
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some(tokens) = kept(&lock()) {
            return Ok(tokens);
        }
        let tokens = crate::access_log::intake::shared_first(derive()?);
        let mut map = lock();
        if map.len() >= KEPT_TOKENS {
            map.clear();
        }
        map.insert(key, Arc::clone(&tokens));
        Ok(tokens)
    }
}

/// The ITI-81 search tokens of the projection of `entry`, rendered under
/// `policy`, as the intake statement takes them (#7552). An entry that does
/// not render has none, metered and logged, since it cannot be served either.
pub(crate) fn entry_tokens(entry: &AccessLogEntry, policy: &CompiledPolicy) -> Vec<EntryToken> {
    let projection = crate::access_log::projection::Projection {
        context: &policy.context,
        categories: &policy.categories,
    };
    // NOTE: our own design (#7213), an entry's tokens do not depend on its position.
    let read = projection.record(entry, 0).and_then(|(event, subject)| {
        crate::system_log::fhir::search_facts(
            &event,
            &policy.context,
            subject.as_deref(),
            crate::system_log::fhir::Facts::Whole,
        )
        .map(|facts| (facts, event))
    });
    let (facts, event) = match read {
        Ok(read) => read,
        Err(error) => {
            crate::telemetry::metrics::metrics()
                .atna_audit_serialize_failed
                .add(1, &[]);
            tracing::warn!("access-log entry written without search tokens: {error}");
            return Vec::new();
        }
    };
    let mut tokens: Vec<EntryToken> = facts
        .into_iter()
        .filter_map(|fact| crate::system_log::search::fact_token(fact, &event))
        .map(|(parameter, system, code)| EntryToken {
            shared: crate::system_log::store::AuditElement::shares(parameter),
            parameter,
            system,
            code,
        })
        .collect();
    tokens.sort_unstable();
    tokens.dedup();
    tokens
}

#[cfg(test)]
mod row_at_tests {
    use super::{AuditChain, ROW_AT, row_at_statement};

    #[test]
    fn the_record_read_keeps_one_text_and_binds_the_position() {
        for chain in AuditChain::ALL {
            let (sql, values) = row_at_statement(chain, 42);
            assert_eq!(sql, *ROW_AT);
            assert_eq!(
                values.0.0,
                vec![
                    sea_query::Value::from(chain.as_str()),
                    sea_query::Value::from(42_i64)
                ]
            );
        }
    }
}
