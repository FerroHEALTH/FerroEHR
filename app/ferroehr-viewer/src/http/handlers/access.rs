// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access settings: `GET /patients/{ehr_id}/access` draws the
//! directives of the current `EHR_ACCESS` with the versions of it.
//!
//! The path holds the EHR id the CDR minted and nothing else. The CDR reads
//! the settings only to the parties that may commit them, and answers the
//! rest as if the record held none; the page draws that answer as the
//! CDR's status.

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError};
use crate::http::handlers::record::header;
use crate::views::access::Settings;
use crate::views::composition::revisions;
use crate::views::part::Part;
use crate::views::user::Signed;

/// `GET /patients/{ehr_id}/access`: the record's access directives and the
/// versions of its `EHR_ACCESS`, newest first.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let (head, access, history) = futures::join!(
        cdr.record(&credential, ehr_id),
        cdr.ehr_access(&credential, ehr_id),
        cdr.ehr_access_history(&credential, ehr_id),
    );
    let record = header(head)?;
    let settings =
        access.and_then(|access| Settings::of(&access).map_err(|_unread| CdrError::Shape));
    Ok(inertia::render(
        "Record/Access",
        props! {
            ehrId => ehr_id,
            record => record,
            settings => Part::of("EHR access", settings, |settings| settings),
            revisions => Part::of("EHR access history", history, |history| revisions(&history)),
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}
