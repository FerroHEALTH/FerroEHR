// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The person's own access trail while data is held from them.
//!
//! Regulation (EU) 2025/327 Art. 9(1) gives the person the record of every
//! access to their data, and Art. 3(3) delays their access to newly
//! registered data "until a health professional is able to properly
//! communicate and explain" it (`docs/law/eu/ehds/text.html`). A record about
//! a held composition would tell the person it exists, so the person's read
//! leaves it out through `ehds_logging::withheld` until the hold is released
//! or expires, and then serves it unchanged with its original time. The
//! syslog and FHIR feeds deliver to an Audit Record Repository (IHE ITI TF-1
//! §9.1.1.3) and the change events to the deployment's broker, none of which
//! is the access service Art. 9(2) names, so they carry such records
//! unfiltered. No openEHR spec governs it: our own design/extension.

use ehds_logging::detail;
use ehds_logging::withheld::{Holds, Reader};
use jiff::Timestamp;
use sea_query::{Alias, Expr, ExprTrait, PostgresQueryBuilder, Query};
use sea_query_sqlx::{SqlxBinder as _, SqlxValues};

use crate::db::acquire::acquire;
use crate::system_log::AuditError;
use crate::system_log::event::AuditEvent;
use crate::system_log::fhir::{access_record, to_resource};
use crate::system_log::message::AuditContext;
use crate::system_log::render::classified;
use crate::system_log::search::condition::search_condition;
use crate::system_log::search::{TokenMatch, resolve_criteria};
use crate::system_log::store::page_shapes::Kind;
use crate::system_log::store::record_read::RecordId;
use crate::system_log::store::{
    AuditPage, AuditSearchFilter, AuditStore, TrailReader, newest_first,
};

impl AuditStore {
    /// The EHR ids the records `filter` selects name, each once.
    ///
    /// # Errors
    /// [`AuditError::Store`] when a query fails.
    pub async fn ehrs_of(&self, filter: &AuditSearchFilter) -> Result<Vec<String>, AuditError> {
        let Some(resolved) = resolve_criteria(&self.pool, filter).await? else {
            return Ok(Vec::new());
        };
        let (template, values) = self.shaped(Kind::Ehrs, filter, &resolved);
        Ok(
            sqlx::query_scalar_with(sqlx::AssertSqlSafe(template.sql(0)), values)
                .persistent(false)
                .fetch_all(&mut *acquire(&self.pool).await?)
                .await?,
        )
    }

    /// The ITI-81 retrieval of the person's own trail: the records `filter`
    /// selects that [`Holds::trail`] shows the person at `now`, newest first,
    /// and how many there are when the filter asks.
    ///
    /// Every matching record is read to count what the person sees, so the
    /// total and the pages agree; the service takes this path only while a
    /// hold of the person is in force.
    ///
    /// # Errors
    /// [`AuditError::Store`] when a query fails, and the rendering errors of a
    /// record that cannot be read back.
    pub async fn search_for_person(
        &self,
        filter: &AuditSearchFilter,
        holds: &Holds,
        now: Timestamp,
    ) -> Result<AuditPage, AuditError> {
        let Some(resolved) = resolve_criteria(&self.pool, filter).await? else {
            return Ok(AuditPage::empty(filter));
        };
        let (template, values) = self.shaped(Kind::Trail, filter, &resolved);
        let rows = sqlx::query_with(sqlx::AssertSqlSafe(template.sql(0)), values)
            .persistent(false)
            .fetch_all(&mut *acquire(&self.pool).await?)
            .await?;
        let skip = usize::try_from(Ord::max(filter.offset, 0)).unwrap_or(usize::MAX);
        let take = usize::try_from(filter.count.clamp(1, 1000)).unwrap_or(50);
        let mut shown = 0_usize;
        let mut documents = Vec::new();
        for row in &rows {
            let (policy, stored) = self.record_of(row).await?;
            let (event, subject) = classified(stored, &policy.categories)?;
            if !shows(holds, &event, &policy.context, subject.as_deref(), now)? {
                continue;
            }
            if shown >= skip && documents.len() < take {
                let mut document =
                    to_resource(&event, &policy.context, subject.as_deref())?.into_resource();
                if filter.reader == TrailReader::DelayedPerson {
                    let named = crate::access_log::entry::names_objects(&event);
                    leave_summaries_out(&mut document, named);
                }
                document.id = Some(RecordId::of_row(row)?.into());
                documents.push(document);
            }
            shown = shown.saturating_add(1);
        }
        let more = shown > skip.saturating_add(documents.len());
        Ok(AuditPage {
            total: filter
                .total
                .then(|| i64::try_from(shown).unwrap_or(i64::MAX)),
            documents,
            more,
        })
    }
}

/// The entity of an access record that holds what it reached, as `ehds-logging`
/// names it.
const CATEGORIES: &str = "ehds-categories";
/// The entity of an access record that holds one origin of what it reached.
const ORIGIN: &str = "origin";
/// What of [`CATEGORIES`] says nothing of the objects: the correlation, the
/// stored query and the regulatory facts.
const NO_SUMMARY: [&str; 7] = [
    detail::CORRELATION,
    detail::CORRELATION_SOURCE,
    detail::STORED_QUERY,
    detail::LEGAL_BASIS,
    detail::LEGAL_CONDITION,
    detail::CONTROLLER,
    detail::PROCESSOR,
];

/// Leaves out of `document` how many rows or objects its access answered, and,
/// unless the record names its objects (`named`), its categories, origins and
/// period, which sum up all of them.
///
/// A person whose access the deployment may delay (EHDS Art. 3(3),
/// `docs/law/eu/ehds/text.html`) reads every record so, whether or not a
/// document is held at the time. No openEHR spec governs it: our own design.
pub(crate) fn leave_summaries_out(
    document: &mut fhir_types::r4::audit_event::AuditEvent,
    named: bool,
) {
    document.entity.retain_mut(|entity| {
        let name = entity.name.as_ref().and_then(|name| name.value.as_deref());
        if name == Some(ORIGIN) {
            return named;
        }
        if name == Some(CATEGORIES) {
            if !named {
                entity.security_label.clear();
            }
            entity.detail.retain(|held| {
                let kind = held.r#type.value.as_deref().unwrap_or_default();
                kind != detail::DELIVERED && (named || NO_SUMMARY.contains(&kind))
            });
        }
        true
    });
}

/// The read of the EHR ids the records `filter` selects name, each once, its
/// token criteria resolved to `resolved`.
pub(crate) fn ehrs_statement(
    filter: &AuditSearchFilter,
    resolved: &[Option<TokenMatch>],
) -> (String, SqlxValues) {
    Query::select()
        .distinct()
        .column(Alias::new("ehr_id"))
        .from((Alias::new("audit"), Alias::new("audit_record")))
        .cond_where(search_condition(filter, resolved))
        .and_where(Expr::col(Alias::new("ehr_id")).is_not_null())
        .build_sqlx(PostgresQueryBuilder)
}

/// The read of the records `filter` selects, newest first, its token
/// criteria resolved to `resolved`.
pub(crate) fn trail_statement(
    filter: &AuditSearchFilter,
    resolved: &[Option<TokenMatch>],
) -> (String, SqlxValues) {
    newest_first(search_condition(filter, resolved)).build_sqlx(PostgresQueryBuilder)
}

/// Whether the person sees the record of `event` at `now`.
///
/// # Errors
/// [`AuditError::Render`] when the record has no form as an access record.
fn shows(
    holds: &Holds,
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
    now: Timestamp,
) -> Result<bool, AuditError> {
    Ok(match access_record(event, ctx, subject)? {
        Some(record) => holds.shows(Reader::Person, &record, now),
        // NOTE: EHDS Art. 3(3), a record outside the access record (a hold's own mark) names
        // only its object, which the register holds by the same key.
        None => event
            .object_id
            .as_deref()
            .is_none_or(|object| !holds.withholds(object, now)),
    })
}
