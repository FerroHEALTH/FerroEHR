// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A query judged on an access copy older than the store.
//!
//! The access condition of a query is judged from this replica's copies of
//! the settings classes and, for a query pinned to one EHR, of that EHR's
//! settings and subject. The statement fails when a copy is older than the
//! store (`clinical/0009_baseline_access.sql`), so a stale verdict never
//! answers rows, a count or a page, and never an empty result that reads as
//! "nothing recorded". The service then drops the stale copy, judges the
//! query again from a fresh read, as a direct read judged on an older
//! revision is judged again (`FerroEhrService::ehr_verdict_at`), and runs
//! it once more. It refuses with `503` and `Retry-After`
//! ([`ServiceError::access_refreshing`]) only while the store keeps moving:
//! once a copy it already read again is found older once more and
//! [`STALE_WAIT`] has passed since the first stale statement, or once a
//! fresh read stays equal to the stale one for [`STALE_WAIT`] of pauses.
//!
//! The rows of a query over several EHRs name the version of the settings that
//! filtered each. In an emergency that may lift an opt-out, whose record states
//! what the rows were served over, settings that changed while the statement
//! ran have it run once more, and the query is refused only when they change
//! again under that second run (`FerroEhrService::outrun`, #8936).
//!
//! Each case is counted on `aql_stale_access_total{copy, outcome}`. No
//! openEHR spec governs the copies or the refusal: our own design (#5794).

use std::borrow::Cow;
use std::time::{Duration, Instant};

use crate::access_eval::condition::{AccessCondition, current};
use crate::access_eval::stale::{STALE_POLL, STALE_WAIT};
use crate::aql::error::{AqlError, StaleCopy};
use crate::aql::exec::QueryResult;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::query::execute::Failure;
use crate::service::query::request::QueryAccess;

/// The metric label of settings that changed under the rows they filtered.
const SERVED: &str = "served";

/// What a query's re-judge loop has seen of the store since its first
/// statement that found a copy stale.
#[derive(Debug, Default)]
pub(super) struct Rejudge {
    /// When the first statement found a copy stale.
    since: Option<Instant>,
    /// The copies this query has read again.
    read_again: Vec<StaleCopy>,
    /// Whether the statement ran again for settings that changed under its rows.
    outrun: bool,
}

impl Rejudge {
    /// Records a statement that found `copy` stale at `at`, and answers
    /// whether the store moved past this query's own fresh read of `copy`.
    fn stale(&mut self, copy: StaleCopy, at: Instant) -> bool {
        self.since.get_or_insert(at);
        if self.read_again.contains(&copy) {
            return true;
        }
        self.read_again.push(copy);
        false
    }

    /// Whether a fresh judgement read at `at` refuses the query: only when
    /// the store moved and [`STALE_WAIT`] has passed since the first stale
    /// statement, so a slow read of a store that holds still never does.
    fn refuses(&self, moved: bool, at: Instant) -> bool {
        moved
            && self
                .since
                .is_some_and(|since| at.saturating_duration_since(since) >= STALE_WAIT)
    }
}

impl FerroEhrService {
    /// The condition of a query whose statement failed with `error`: judged
    /// again ([`Self::judged_again`]) when the statement found an access copy
    /// older than the store.
    ///
    /// # Errors
    /// `error` itself when it is any other, and as [`Self::judged_again`].
    pub(super) async fn judged_after(
        &self,
        error: AqlError,
        base: &QueryAccess,
        pinned: Option<&[EhrId]>,
        stale: &AccessCondition,
        rejudge: &mut Rejudge,
    ) -> Result<AccessCondition, Failure> {
        // NOTE: our own design (#5794), a verdict judged on a stale copy is judged again, or the
        // query is refused; it never answers fewer rows.
        let Some(copy) = error.stale_copy() else {
            return Err(Failure::exec(error));
        };
        self.judged_again(copy, base, pinned, stale, rejudge)
            .await
            .map_err(Failure::exec_refused)
    }

    /// The condition of a query whose statement found `copy` stale, judged
    /// again from a fresh read: the running request's condition, or the one
    /// `base` gives outside a request, with its care resolved and its EHR decided for
    /// `pinned`, as [`Self::query_access_condition`] does.
    ///
    /// A judgement equal to `stale` reads the copy again after a pause, for
    /// at most [`STALE_WAIT`] of pauses; a judgement that differs refuses
    /// the query when [`Rejudge::refuses`] says the store kept moving.
    ///
    /// # Errors
    /// [`ServiceError::AccessRefreshing`] (`503`) when the store kept moving
    /// or the copy did not catch up, and the errors of the reads.
    async fn judged_again(
        &self,
        copy: StaleCopy,
        base: &QueryAccess,
        pinned: Option<&[EhrId]>,
        stale: &AccessCondition,
        rejudge: &mut Rejudge,
    ) -> Result<AccessCondition, ServiceError> {
        let moved = rejudge.stale(copy, Instant::now());
        let mut paused = Duration::ZERO;
        loop {
            match copy {
                StaleCopy::Pinned => {
                    for ehr_id in pinned.unwrap_or_default() {
                        self.ehr_access.forget(*ehr_id).await;
                    }
                }
                StaleCopy::Classes => self.ehr_access.forget_classes(),
            }
            let unresolved = match base {
                QueryAccess::Given(given) if current().is_none() => Cow::Borrowed(given),
                _ => Cow::Owned(Box::pin(self.request_access_condition()).await?),
            };
            let fresh = Box::pin(self.query_access_condition(&unresolved, pinned)).await?;
            if fresh != *stale {
                if rejudge.refuses(moved, Instant::now()) {
                    break;
                }
                count(copy.label(), "judged_again");
                return Ok(fresh);
            }
            if paused >= STALE_WAIT {
                break;
            }
            tokio::time::sleep(STALE_POLL).await;
            paused = paused.saturating_add(STALE_POLL);
        }
        count(copy.label(), "refused");
        Err(ServiceError::access_refreshing())
    }

    /// Whether the statement that served `result` runs once more: in an
    /// emergency that may lift an opt-out, the settings of an EHR it served
    /// changed since, so the record of the override would state other settings
    /// than the rows were served over. Each served EHR is judged on the way.
    ///
    /// # Errors
    /// [`ServiceError::AccessRefreshing`] (`503`) when they changed again under
    /// the second run, and the errors of the reads.
    pub(super) async fn outrun(
        &self,
        result: &QueryResult,
        rejudge: &mut Rejudge,
    ) -> Result<bool, ServiceError> {
        // NOTE: EHDS Art. 10(2), only an emergency lifts an opt-out.
        let Some(access) = current().filter(|access| access.states_an_emergency_over_opt_outs())
        else {
            return Ok(false);
        };
        self.seams.around_served_judged().await;
        self.judge_served_ehrs(result).await?;
        if !self.judged_on_other_settings(&access, result).await? {
            return Ok(false);
        }
        if std::mem::replace(&mut rejudge.outrun, true) {
            count(SERVED, "refused");
            return Err(ServiceError::access_refreshing());
        }
        count(SERVED, "judged_again");
        self.seams.around_served_judged().await;
        Ok(true)
    }
}

/// Increment `aql_stale_access_total{copy, outcome}`.
fn count(copy: &'static str, outcome: &'static str) {
    crate::telemetry::metrics::metrics().aql_stale_access.add(
        1,
        &[
            opentelemetry::KeyValue::new("copy", copy),
            opentelemetry::KeyValue::new("outcome", outcome),
        ],
    );
}

#[cfg(test)]
#[path = "stale_tests.rs"]
mod tests;
