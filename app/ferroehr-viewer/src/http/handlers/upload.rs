// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The upload of one definition file, a template or an archetype: its input,
//! the ids of the archetypes the CDR stores that its preview marks, and the
//! refusals its form draws.

use futures::future::try_join;
use http::StatusCode;
use laravel::http::UploadedFile;
use laravel::validation::invalid;

use crate::cdr::dashboard::Adl;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::views::part::Part;

/// A definition file as an upload form posts it.
#[laravel::input]
#[validate(anyone)]
pub struct DefinitionUpload {
    /// The ADL release, `1.4` or `2`.
    #[validate(required.message("adl"))]
    adl: String,
    /// The file.
    #[validate(required.message("file"))]
    file: UploadedFile,
}

impl std::fmt::Debug for DefinitionUpload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefinitionUpload")
            .field("adl", &self.adl)
            .field("size", &self.file.size())
            .finish_non_exhaustive()
    }
}

impl DefinitionUpload {
    /// The release and the content of the file.
    ///
    /// # Errors
    /// Fails validation with `adl` for a release that is neither `1.4` nor
    /// `2`, and with `file` when the file cannot be read.
    pub async fn read(self) -> laravel::Result<(Adl, Vec<u8>)> {
        let Some(adl) = Adl::of(&self.adl) else {
            invalid!(adl => "adl");
        };
        let Ok(content) = self.file.bytes().await else {
            invalid!(file => "unread");
        };
        Ok((adl, content))
    }
}

/// The ids of the archetypes of both releases the CDR stores, sorted.
pub async fn held(cdr: &Cdr, credential: &Credential) -> Part<Vec<String>> {
    let read = try_join(
        cdr.archetype_ids(credential, Adl::Adl14),
        cdr.archetype_ids(credential, Adl::Adl2),
    )
    .await;
    Part::of("archetype lists", read, |(mut adl14, adl2)| {
        adl14.extend(adl2);
        adl14.sort();
        adl14
    })
}

/// The refusal of the upload `write` that `error` failed, drawn on its form.
///
/// # Errors
/// Always fails validation: with `file` when the CDR holds the id (`409`)
/// or refuses the file (`400`, `422`), and with `cdr` for any other refusal
/// or failure of the CDR.
pub fn refused<T>(write: &'static str, error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    match error.refused() {
        Some(StatusCode::CONFLICT) => invalid!(file => "held"),
        Some(StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) => {
            invalid!(file => "refused")
        }
        _ => invalid!(cdr => failure.to_string()),
    }
}
