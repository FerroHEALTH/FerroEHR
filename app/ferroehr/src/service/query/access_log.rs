// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An AQL query over `ACCESS_LOG_ENTRY` (#5131), run against the access log
//! under the log's own access control (#5130).
//!
//! A reviewer the admin class admits reads every entry in the full view,
//! narrowed by the request's `ehr_id` scope; the subject of care and their
//! representative read the entries of the EHR they are confined to and those
//! that name their `PERSON`, which a person without an EHR reads alone, in the
//! subject view, without those about data held from them under EHDS Art. 3(3)
//! (`docs/law/eu/ehds/text.html`) and, where the deployment may hold data so, without
//! what sums up the objects of an access; and a representative without those about
//! what they may not read (`super::access_log_objects`); any other caller is refused. The log's
//! access control is its own, so no clinical grant reaches it (the draft's
//! recording rule 8). No openEHR spec governs AQL over the access log: our own
//! design.

use std::borrow::Cow;
use std::sync::Arc;

use jiff::Timestamp;

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_its::rest::stored_query::QualifiedQueryName;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;

use crate::access_log::store::AccessLogStore;
use crate::access_log::view::{
    LOG_REFUSED, LogReader, LogStanding, OwnLog, Restrictions, withheld,
};
use crate::aql::access_log::elements;
use crate::aql::access_log::path::LogList;
use crate::aql::access_log::project::{Shown, cell, literal};
use crate::aql::access_log::shapes::shaped_statement;
use crate::aql::access_log::sql::LogScope;
use crate::aql::access_log::{LogCell, LogPlan};
use crate::aql::cell::Cell;
use crate::aql::exec::{ColumnMeta, QueryResult};
use crate::aql::ir::Params;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::admin::access_log_read::LOG_STORE;
use crate::service::query::request::{AqlQueryRequest, LogRead, QueryOutcome};

use super::budget::{apply_result_ceiling, compose_paging};
use super::execute::Failure;
use super::result_set::{result_set_json, substitute_params};

/// A record of the log, and the place of the element its row reads of each list the
/// statement opened.
type LogRow = (AccessLogRecord, Vec<Option<i64>>);

/// The fewest records the first window reads of a page that is cut from what its
/// reader is shown.
const FIRST_WINDOW: i64 = 100;

/// How many times the records of a window the next one reads, so that a page reads
/// the log in few statements, and few records past those it needs.
const WINDOW_GROWTH: i64 = 4;

/// The records the first window reads for a page that ends at the entry `end`.
fn first_window(end: i64) -> i64 {
    end.saturating_mul(2).max(FIRST_WINDOW)
}

/// The entry of a record, `None` for a tombstone.
const fn entry_of((record, _): &LogRow) -> Option<&AccessLogEntry> {
    match record {
        AccessLogRecord::AccessLogEntry(entry) => Some(entry),
        AccessLogRecord::AccessLogTombstone(_) => None,
    }
}

impl FerroEhrService {
    /// Run the access-log query `plan`, written as `aql`, for the caller
    /// `request` stands for, and assemble its `RESULT_SET`.
    ///
    /// # Errors
    /// - `not_permitted` (`403`): the caller is neither the person nor a
    ///   reviewer;
    /// - `not_found` (`404`): the person scopes an EHR other than their own,
    ///   or the reviewer one that does not exist;
    /// - `precondition` (`400`): a paging collision, a page or an unbounded
    ///   query above the result ceiling, a value of another type than its
    ///   path's, or an unbound parameter;
    /// - `conflict` (`409`): the local audit store is off;
    /// - `Timeout` (`408`): the statement overran the query budget;
    /// - `exception`: the store failed.
    pub(super) async fn execute_access_log(
        &self,
        plan: &LogPlan,
        aql: &str,
        name: Option<&QualifiedQueryName>,
        request: &AqlQueryRequest,
        params: &Params,
    ) -> Result<QueryOutcome, Failure> {
        let standing = self
            .known_standing(&request.log_standing, request.log_alone)
            .await?;
        let delayed = self.access_delay_enabled();
        let (reader, OwnLog { ehrs, person, .. }) =
            reader_of(&standing, &request.ehr_ids, delayed)?;
        let log = self.access_log_store().map_err(Failure::analysis)?;
        if reader == LogReader::Reviewer {
            self.check_ehr_ids(&ehrs).await?;
        }
        let (limit, offset) = compose_paging(plan.limit, plan.offset, plan.limit_is_top, request)?;
        let bounds = apply_result_ceiling(limit, self.query_result_ceiling)?;
        let limit = bounds.limit;
        let now = Timestamp::now();
        let holds = if reader != LogReader::Reviewer && !ehrs.is_empty() {
            let own: Vec<String> = ehrs.iter().map(EhrId::to_string).collect();
            self.person_holds(&own, now)
                .await
                .map_err(Failure::analysis)?
        } else {
            None
        };
        let restrictions = Restrictions::of(self.access_policy().in_force().policy.as_deref());
        let lists = elements::selected(plan, reader, &restrictions);
        // NOTE: EHDS Art. 3(3) and 4(2), while a hold is in force and for a representative the page
        // is cut from what the reader is shown.
        let cut_later = holds.is_some() || reader == LogReader::Representative;
        let page_end = limit.map(|limit| limit.saturating_add(offset.unwrap_or(0)));
        let mut window = if cut_later {
            (page_end.map(first_window), None)
        } else {
            (limit, offset)
        };
        let mut entries = loop {
            let scope = LogScope {
                reader,
                restrictions: &restrictions,
                ehrs: &ehrs,
                person,
                limit: window.0,
                offset: window.1,
            };
            let (mut entries, read) = self
                .log_entries(&log, (aql, plan, params), &scope, lists.len())
                .await?;
            if !cut_later {
                bounds.refuse_past_ceiling(read)?;
                break entries;
            }
            if let Some(holds) = &holds {
                entries
                    .retain(|row| entry_of(row).is_some_and(|entry| !withheld(entry, holds, now)));
            }
            if reader == LogReader::Representative {
                let readable = self
                    .readable_of_log(
                        &ehrs,
                        |vo_id| {
                            let held = holds.as_ref();
                            held.is_some_and(|holds| holds.withholds(&vo_id.to_string(), now))
                        },
                        entries.iter().filter_map(entry_of),
                    )
                    .await
                    .map_err(Failure::analysis)?;
                entries.retain(|row| entry_of(row).is_some_and(|entry| readable.shows(entry)));
            }
            let shown = i64::try_from(entries.len()).unwrap_or(i64::MAX);
            match (window.0, page_end) {
                // Each window begins at the first entry, so the page is cut from one reading.
                (Some(asked), Some(end))
                    if i64::try_from(read).is_ok_and(|read| read >= asked) && shown < end =>
                {
                    window.0 = Some(asked.saturating_mul(WINDOW_GROWTH));
                }
                _ => break entries,
            }
        };
        if cut_later {
            let skip = offset.and_then(|o| usize::try_from(o).ok()).unwrap_or(0);
            let take = limit
                .and_then(|l| usize::try_from(l).ok())
                .unwrap_or(usize::MAX);
            entries = entries.into_iter().skip(skip).take(take).collect();
            bounds.refuse_past_ceiling(entries.len())?;
        }
        let rows: Vec<Vec<Cell>> = entries
            .iter()
            .map(|(record, places)| row(plan, record, (&lists, places), reader, &restrictions))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                Failure::analysis(ServiceError::internal("render the access-log entry", error))
            })?;
        let served_rows = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let log_read = LogRead {
            ehr_id: match ehrs.as_slice() {
                [ehr] => Some(ehr.to_string()),
                _ => one_ehr(&entries),
            },
        };
        let executed = substitute_params(aql, params);
        let mut outcome =
            QueryOutcome::plain(result_set_json(aql, &executed, name, result(plan, rows)));
        outcome.served_rows = served_rows;
        outcome.log_read = Some(log_read);
        Ok(outcome)
    }

    /// The entries the statement of the `query` (its text, its plan and its values)
    /// selects for `scope`, each with the places of the elements its row reads of
    /// the `lists` lists the statement opened, and how many records it read.
    ///
    /// # Errors
    /// The refusals of the statement, the timeout of the query budget and the store's
    /// failure.
    async fn log_entries(
        &self,
        log: &AccessLogStore,
        (aql, plan, params): (&str, &LogPlan, &Params),
        scope: &LogScope<'_>,
        lists: usize,
    ) -> Result<(Vec<LogRow>, usize), Failure> {
        let (sql, values) = shaped_statement(aql, plan, params, scope).map_err(Failure::plan)?;
        let places: Vec<String> = (0..lists).map(elements::place_column).collect();
        let records = self
            .within_budget(log.select(sql, values, &places))
            .await?
            .map_err(|error| Failure::analysis(ServiceError::internal(LOG_STORE, error)))?;
        let read = records.len();
        let entries = records.into_iter().filter(|row| entry_of(row).is_some());
        Ok((entries.collect(), read))
    }

    /// `standing` with the EHRs of a person known by their `PERSON` alone:
    /// each whose subject names them, as the evaluator finds the records of a
    /// login with no launch context. Without them the person would read the
    /// entries that name their `PERSON` and not that others are missing. A
    /// caller whose grants reach an EHR through a launch context alone, which
    /// names none here, is refused when the person has one, and so is a query
    /// that names no EHR where it has to (`log_alone`,
    /// [`AqlQueryRequest::log_alone`]).
    ///
    /// # Errors
    /// The failures of the party and the clinical store.
    async fn known_standing<'s>(
        &self,
        standing: &'s LogStanding,
        log_alone: bool,
    ) -> Result<Cow<'s, LogStanding>, Failure> {
        let LogStanding::Person(own) = standing else {
            return Ok(Cow::Borrowed(standing));
        };
        let Some(person) = own.person.filter(|_| own.ehrs.is_empty()) else {
            return Ok(Cow::Borrowed(standing));
        };
        let mut records = self
            .subject_records(&[person])
            .await
            .map_err(Failure::analysis)?;
        let ehrs = records.remove(&person).unwrap_or_default();
        if (own.launch_only || log_alone) && !ehrs.is_empty() {
            return Ok(Cow::Owned(LogStanding::Refused));
        }
        Ok(Cow::Owned(LogStanding::Person(Arc::new(OwnLog {
            ehrs,
            ..OwnLog::clone(own)
        }))))
    }
}

/// The reader `standing` makes the caller, and whose log they read: for a
/// reviewer the EHRs `scope` names, with none every entry, and for the person
/// their own, or of it the EHRs named. The deployment may delay the person's access
/// when `delayed`.
///
/// # Errors
/// A `403` for a refused caller and for a person of whom neither an EHR nor a
/// `PERSON` is known, and a `404` for the person scoping an EHR other than
/// their own.
fn reader_of(
    standing: &LogStanding,
    scope: &[EhrId],
    delayed: bool,
) -> Result<(LogReader, OwnLog), Failure> {
    let named = || OwnLog {
        ehrs: scope.to_vec(),
        ..OwnLog::default()
    };
    let reader = match standing {
        LogStanding::Person(own) if own.represented => LogReader::Representative,
        // NOTE: EHDS Art. 3(3), decided by the register and never by a hold, whose begin and end a
        // change of what the person is shown would tell.
        _ if delayed => LogReader::DelayedPerson,
        _ => LogReader::Person,
    };
    match standing {
        // NOTE: our own design, a scope that names nothing reads every entry, so a person of whom
        // nothing is known is refused here and never reaches a statement.
        LogStanding::Person(own) if own.ehrs.is_empty() && own.person.is_none() => {
            Err(Failure::analysis(ServiceError::not_permitted(LOG_REFUSED)))
        }
        LogStanding::Refused => Err(Failure::analysis(ServiceError::not_permitted(LOG_REFUSED))),
        LogStanding::Person(own) => match scope.iter().find(|ehr| !own.ehrs.contains(ehr)) {
            // NOTE: EHDS Art. 9(2), another EHR answers as an unknown one does.
            Some(other) => Err(Failure::analysis(ServiceError::not_found(
                Missing::Ehr,
                format!("no EHR with id {other}"),
            ))),
            None if scope.is_empty() => Ok((reader, OwnLog::clone(own))),
            None => Ok((reader, named())),
        },
        LogStanding::Reviewer => Ok((LogReader::Reviewer, named())),
    }
}

/// The result of `plan` that served `rows`.
fn result(plan: &LogPlan, rows: Vec<Vec<Cell>>) -> QueryResult {
    let columns = plan
        .columns
        .iter()
        .map(|column| ColumnMeta {
            name: column.name.clone(),
            path: match &column.value {
                LogCell::Path(path) => Some(path.text.clone()),
                LogCell::Literal(_) => None,
            },
        })
        .collect();
    QueryResult::of_rows(columns, rows)
}

/// The row `plan` selects of `record`, read out of what `reader` is shown
/// of it under `restrictions`, at the elements `places` of the `lists` the
/// statement opened, with no JSON value of it built.
fn row(
    plan: &LogPlan,
    record: &AccessLogRecord,
    (lists, places): (&[LogList], &[Option<i64>]),
    reader: LogReader,
    restrictions: &Restrictions,
) -> Result<Vec<Cell>, serde_json::Error> {
    let shown = Shown::of(record, reader, restrictions);
    plan.columns
        .iter()
        .map(|column| match &column.value {
            LogCell::Path(path) => cell(
                record,
                path,
                &elements::places_of(path, lists, places),
                &shown,
            ),
            LogCell::Literal(primitive) => Ok(literal(primitive)),
        })
        .collect()
}

/// The EHR every entry of `entries` is about, when they are all about one.
fn one_ehr(entries: &[LogRow]) -> Option<String> {
    let mut ehrs = entries
        .iter()
        .map(|row| entry_of(row)?.ehr_id.as_ref().map(HierObjectId::value));
    let first = ehrs.next()??;
    ehrs.all(|ehr| ehr == Some(first)).then(|| first.to_owned())
}
