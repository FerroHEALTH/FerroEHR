// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The images a body names by URI without bringing them (#8712).
//!
//! RM `DV_MULTIMEDIA.uri` (`org.openehr.rm.data_types.dv_multimedia.adoc`) may
//! refer to anything outside the record, and only a URI of this server's own
//! bucket is judged: the object store has to hold the image. A write that names
//! a new one it does not hold is refused; one that carries on an image its
//! object named before is stored and says that the image is gone, so a lost
//! image never blocks a correction. No openEHR spec governs where an image is
//! kept: our own design.

use std::collections::BTreeSet;

use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::BlobKey;
use futures::StreamExt as _;

use crate::error::{ServiceError, Violation};
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::storage::blob_ref::{self, Noted, Outcome};
use crate::versioning::Kind;
use crate::versioning::notice::Notice;

/// How long a deletion of an image takes at most, in seconds; the object
/// store's client answers within it.
const DELETION_SECONDS: u64 = 600;

/// How many images the object store is asked for at once.
const AT_ONCE: usize = 16;

/// The text of a write that names an image whose deletion runs.
const DELETING: &str = "an image this content names is being deleted from the object store, so \
                        nothing was stored; send the request again with the image in it, as \
                        `data` without `uri`";

/// The text of a write whose image the object store does not answer for.
const UNANSWERED: &str = "the object store does not say whether it holds an image this content \
                          names, so nothing was stored; retry later";

/// The cause behind [`DELETING`].
#[derive(Debug, thiserror::Error)]
#[error("the deletion of an image the content names has not ended")]
struct Deleting;

/// The refusal of a write that names an image whose deletion has run for the
/// longest of `running` seconds.
///
/// It asks for a retry after as long again, so a deletion of a second costs one
/// and a cut one a few tries, and never past the end of the deletion's time.
fn deleting(running: u64) -> ServiceError {
    let left = DELETION_SECONDS.saturating_sub(running);
    ServiceError::overloaded(DELETING, Deleting).retrying_after(running.min(left).max(1))
}

/// Refuses a write one of whose images, of the notes `noted`, is being deleted.
///
/// # Errors
/// [`ServiceError::Overloaded`] (`503`) with the time to wait.
pub(super) fn refuse_deleting(noted: &[Noted]) -> Result<(), ServiceError> {
    match noted.iter().filter_map(|note| note.running).max() {
        Some(running) => Err(deleting(running)),
        None => Ok(()),
    }
}

impl FerroEhrService {
    /// Asks the object store for each blob of `named`, which a write of `kind`
    /// names, and answers the URIs of those it does not hold. An image an
    /// erasure had deleted and that is back has its note lifted.
    ///
    /// The images of `carried` never refuse the write: one the store does not
    /// answer for is taken as held, with a line in the log.
    ///
    /// # Errors
    /// `503` while the deletion of one runs, and for one not `carried` that the
    /// object store does not answer for; a database failure.
    pub(in crate::service) async fn missing_images(
        &self,
        engine: &MultimediaEngine,
        kind: Kind,
        named: &[BlobKey],
        carried: &BTreeSet<String>,
    ) -> Result<Vec<String>, ServiceError> {
        if named.is_empty() {
            return Ok(Vec::new());
        }
        let pool = self.blob_pool(kind);
        let uris: Vec<String> = named
            .iter()
            .map(|key| engine.store().uri_for(key))
            .collect();
        let noted = blob_ref::noted(pool, &uris).await?;
        refuse_deleting(&noted)?;
        let asked: Vec<_> = named.iter().map(|key| engine.store().exists(key)).collect();
        // NOTE: our own design (#5774), the questions wait on the blob store, so the
        // request gives back the connections it keeps.
        let answers: Vec<_> =
            crate::db::acquire::awaiting(futures::stream::iter(asked).buffered(AT_ONCE).collect())
                .await;
        let mut missing = Vec::new();
        for (answer, uri) in answers.into_iter().zip(uris) {
            match answer {
                Ok(true) => {}
                Ok(false) => missing.push(uri),
                Err(error) if carried.contains(&uri) => tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the object store did not say whether it holds an image a new version carries on"
                ),
                Err(error) => return Err(ServiceError::overloaded(UNANSWERED, error)),
            }
        }
        let back: Vec<uuid::Uuid> = noted
            .iter()
            .filter(|note| !missing.contains(&note.uri))
            .map(|note| note.id)
            .collect();
        blob_ref::settle(pool, Outcome::Kept, &back).await?;
        Ok(missing)
    }

    /// Judges the blobs `named` a body of `kind` names without bringing them:
    /// a notice for each the object store does not hold and the object `held`
    /// named before.
    ///
    /// A demographic version keeps no notice, so the log says it instead.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] (`422`) for an image nobody holds that is
    /// new to the object, and as [`Self::missing_images`].
    pub(super) async fn judge_named(
        &self,
        engine: &MultimediaEngine,
        kind: Kind,
        held: Option<VoId>,
        named: &[BlobKey],
    ) -> Result<Vec<Notice>, ServiceError> {
        if named.is_empty() {
            return Ok(Vec::new());
        }
        let carried = match held {
            Some(vo_id) => blob_ref::named_by(self.blob_pool(kind), vo_id).await?,
            None => BTreeSet::new(),
        };
        let missing = self.missing_images(engine, kind, named, &carried).await?;
        if let Some(uri) = missing.iter().find(|uri| !carried.contains(*uri)) {
            return Err(ServiceError::content_invalid(
                Violation::new(format!(
                    "names the image {uri}, which the object store of this server does not \
                     hold; send the image as `data` without `uri`"
                ))
                .with_path("DV_MULTIMEDIA.uri"),
            ));
        }
        if kind.is_demographic() {
            if !missing.is_empty() {
                tracing::warn!(
                    images = missing.len(),
                    kind = kind.as_str(),
                    "a new version of a party carries on images the object store does not hold"
                );
            }
            return Ok(Vec::new());
        }
        Ok(missing
            .into_iter()
            .map(|uri| Notice::ImageMissing { counted: true, uri })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::{DELETION_SECONDS, deleting};

    fn asked(running: u64) -> Option<u64> {
        deleting(running).retry_after()
    }

    #[test]
    fn a_retry_waits_as_long_as_the_deletion_ran_and_never_past_its_end() {
        assert_eq!(asked(0), Some(1));
        assert_eq!(asked(40), Some(40));
        assert_eq!(asked(400), Some(DELETION_SECONDS - 400));
        assert_eq!(asked(DELETION_SECONDS), Some(1));
    }
}
