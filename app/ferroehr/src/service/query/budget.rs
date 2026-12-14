// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The bounds of one AQL execution, which the clinical, the joined and the
//! access-log paths share: the page the AQL clauses and the REST paging
//! compose, the result-row ceiling, and the execution time budget.

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::query::request::AqlQueryRequest;

use super::execute::Failure;

impl FerroEhrService {
    /// `run`'s output, or the timeout failure when it overruns
    /// `[record.query] timeout`, so an over-long query is `408` rather than
    /// hanging to the global request timeout.
    ///
    /// # Errors
    /// [`Failure::timeout`] when the budget runs out first.
    pub(super) async fn within_budget<T>(
        &self,
        run: impl Future<Output = T>,
    ) -> Result<T, Failure> {
        // Boxed, so the caller's future holds the statement once and never beside its timer.
        let run = Box::pin(run);
        match self.query_timeout {
            Some(budget) => tokio::time::timeout(budget, run)
                .await
                .map_err(|_elapsed| Failure::timeout(budget)),
            None => Ok(run.await),
        }
    }
}

/// Compose the effective `(limit, offset)` from the AQL clauses and the REST
/// paging parameters.
///
/// The REST layer pages OVER the result set the AQL `LIMIT`/`OFFSET` clauses
/// define: `offset` is "the row number in result-set to start result-set
/// from" and `fetch` is "the number of rows to fetch" (ITS-REST query
/// `Request.md` §Common Headers and Query Parameters) — the two layers
/// compose; the only prohibited combination is `fetch` with the deprecated
/// AQL `TOP` modifier, which `Request.md` names explicitly.
pub(super) fn compose_paging(
    aql_limit: Option<i64>,
    aql_offset: Option<i64>,
    limit_is_top: bool,
    request: &AqlQueryRequest,
) -> Result<(Option<i64>, Option<i64>), Failure> {
    if request.fetch.is_some() && limit_is_top {
        return Err(Failure::analysis(ServiceError::precondition(
            "the `fetch` query parameter cannot be combined with the deprecated AQL TOP \
             modifier (ITS-REST query Request.md §Common Headers and Query Parameters)"
                .to_owned(),
        )));
    }
    if let Some(f) = request.fetch
        && f < 0
    {
        return Err(Failure::analysis(ServiceError::precondition(format!(
            "the `fetch` query parameter must be non-negative, got {f}"
        ))));
    }
    if let Some(o) = request.offset
        && o < 0
    {
        return Err(Failure::analysis(ServiceError::precondition(format!(
            "the `offset` query parameter must be non-negative, got {o}"
        ))));
    }
    let rest_offset = request.offset.unwrap_or(0);
    let offset = match (aql_offset, request.offset) {
        (None, None) => None,
        _ => Some(aql_offset.unwrap_or(0).saturating_add(rest_offset)),
    };
    let limit = match aql_limit {
        None => request.fetch,
        Some(l) => {
            // The page window sits inside the AQL-limited result set: skip
            // `rest_offset` rows of it, then take at most `fetch`.
            let remaining = l.saturating_sub(rest_offset).max(0);
            Some(request.fetch.map_or(remaining, |f| f.min(remaining)))
        }
    };
    Ok((limit, offset))
}

/// The `LIMIT` one execution runs with, and the result ceiling it probes
/// when nothing else bounds the query.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bounds {
    /// The page the statement reads.
    pub(super) limit: Option<i64>,
    /// The ceiling a query nothing bounds reads one row past.
    probe: Option<i64>,
}

impl Bounds {
    /// Refuses a result of `rows` rows that reached past the probed ceiling.
    ///
    /// # Errors
    /// [`Failure::analysis`] with a precondition (`400`) when the read holds
    /// the row past the ceiling, since serving the rest would be a silent subset.
    pub(super) fn refuse_past_ceiling(&self, rows: usize) -> Result<(), Failure> {
        let Some(ceiling) = self.probe else {
            return Ok(());
        };
        if i64::try_from(rows).unwrap_or(i64::MAX) <= ceiling {
            return Ok(());
        }
        Err(Failure::analysis(ServiceError::precondition(format!(
            "the query selects more than {ceiling} rows, the largest page this server serves \
             (`query.max_result_rows`); page it with `offset` and a `fetch` at or below it, \
             or bound it with an AQL LIMIT"
        ))))
    }
}

/// Applies the configured result-row ceiling to the composed page `limit`.
///
/// A query nothing else bounds reads one row past the ceiling, and
/// [`Bounds::refuse_past_ceiling`] refuses it when that row arrives, so the
/// whole result is never counted and never served as a silent subset (AQL
/// master03 §LIMIT makes `LIMIT` the query author's). A page asked for by AQL `LIMIT`
/// or `fetch` is served up to the ceiling and refused above it. ITS-REST
/// leaves the `fetch` default and maximum to the implementation (query
/// `Request.md` §Common Headers and Query Parameters), and each refusal is the
/// released `400` branch (`400_Query`).
pub(super) fn apply_result_ceiling(
    limit: Option<i64>,
    ceiling: Option<i64>,
) -> Result<Bounds, Failure> {
    match (limit, ceiling) {
        (None, Some(ceiling)) => Ok(Bounds {
            limit: Some(ceiling.saturating_add(1)),
            probe: Some(ceiling),
        }),
        (Some(asked), Some(ceiling)) if asked > ceiling => {
            Err(Failure::analysis(ServiceError::precondition(format!(
                "the requested page of {asked} rows exceeds the largest page this server \
                 serves ({ceiling} rows, `query.max_result_rows`); page with `offset` and \
                 a `fetch` at or below it"
            ))))
        }
        (bounded, _) => Ok(Bounds {
            limit: bounded,
            probe: None,
        }),
    }
}
