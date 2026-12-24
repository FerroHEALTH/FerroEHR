// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answer that shows the browser the CDR's work as it runs.
//!
//! It is one JSON object a line, each a step the page draws in place
//! (`resources/js/lib/steps.ts` reads them). No specification governs the form:
//! our own design.

use futures::StreamExt as _;
use laravel::http::Streamed;
use serde::Serialize;

use crate::cdr::CdrError;
use crate::cdr::work::{NDJSON, Stepped, Work};

/// One line for each step of `begun`, or the one line of work the CDR did not
/// begin. A browser that leaves ends the answer.
pub fn steps<S>(what: &'static str, begun: Result<Work<S>, CdrError>) -> Streamed
where
    S: Stepped + Serialize + Send + 'static,
{
    let (refused, work) = match begun {
        Ok(work) => (None, Some(work)),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(work = what, kind = ?failure.kind, status = ?failure.status, "the CDR did not begin the work");
            (Some(S::refused(failure)), None)
        }
    };
    let working = futures::stream::unfold(work, |work: Option<Work<S>>| async move {
        let mut work = work?;
        let step = work.next().await?;
        Some((step, Some(work)))
    });
    let lines = futures::stream::iter(refused)
        .chain(working)
        .map(|step| format!("{}\n", serde_json::json!(step)));
    Streamed::new(lines).content_type(NDJSON)
}
