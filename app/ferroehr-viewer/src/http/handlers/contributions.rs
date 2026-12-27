// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's contributions: `GET /patients/{ehr_id}/contributions` lists
//! the contributions of the last thirty days, newest first, each with the
//! versions it commits.
//!
//! The path holds the EHR id the CDR minted and nothing else; the page
//! narrows and pages the window in the browser, so no committer's name
//! reaches an address. No clinical value reaches a log line here.

use std::collections::BTreeMap;

use axum::extract::Path;
use futures::{StreamExt as _, stream};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError};
use crate::http::handlers::record::header;
use crate::views::contributions::{Row, Window};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/contributions", index);
}

/// The days the page reaches back.
const DAYS: u16 = 30;

/// The most contributions the page lists; a busier window says so.
const MOST: usize = 200;

/// The contribution reads the page runs at once.
const AT_ONCE: usize = 8;

/// `GET /patients/{ehr_id}/contributions`: the contributions of the last
/// thirty days with the versions each commits.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let start = jiff::Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_hours(24 * i64::from(DAYS)))
        .unwrap_or(jiff::Timestamp::MIN);
    let from = start.to_string();
    let (head, listed, names) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.contributions_since(&credential, ehr_id, &from),
        cdr.version_names(&credential, ehr_id, &from),
    );
    let record = header(head)?;
    let names = Part::of("composition names", names, std::convert::identity);
    let known = match &names {
        Part::Read { value } => value.clone(),
        Part::Failed { .. } => BTreeMap::new(),
    };
    let contributions = match listed {
        Ok((mut rows, more)) => {
            let capped = more || rows.len() > MOST;
            rows.truncate(MOST);
            let rows: Vec<Row> = stream::iter(rows)
                .map(|summary| {
                    let (cdr, credential, known) = (&cdr, &credential, &known);
                    async move {
                        let read = cdr.contribution(credential, ehr_id, &summary.uid).await;
                        // NOTE: our own design, a contribution that commits an EHR_ACCESS, as the
                        // one creating the record does, reads as absent to a user who may not
                        // read those settings, and is left out.
                        let absent = read.as_ref().err().and_then(CdrError::refused)
                            == Some(StatusCode::NOT_FOUND);
                        (!absent).then(|| Row::of(summary, read, known))
                    }
                })
                .buffered(AT_ONCE)
                .filter_map(std::future::ready)
                .collect()
                .await;
            Part::Read {
                value: Window {
                    days: DAYS,
                    from: from.clone(),
                    rows,
                    capped,
                },
            }
        }
        Err(error) => Part::of(
            "contributions",
            Err::<Window, _>(error),
            std::convert::identity,
        ),
    };
    Ok(inertia::render(
        "Record/Contributions",
        props! {
            ehrId => ehr_id,
            record => record,
            contributions => contributions,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}
