// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The images a body names by URI without bringing them (#8712).
//!
//! RM `DV_MULTIMEDIA.uri` (`org.openehr.rm.data_types.dv_multimedia.adoc`) may
//! refer to anything outside the record, and only a URI of this server's own
//! bucket is judged. A write names a new image only where its writer may read a
//! document of the same EHR that holds it, and the object store has to hold it;
//! any other write brings the bytes. One that carries on an image its object
//! named before is stored and says when the image is gone, so a lost image never
//! blocks a correction. A new image is as long as the document says. No openEHR
//! spec governs where an image is kept: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferroehr_ext::multimedia::blob::BlobKey;
use ferroehr_ext::multimedia::{MultimediaEngine, Survey};
use futures::StreamExt as _;

use crate::aql::sql::composition_reads::CompositionReads;
use crate::db::acquire::acquire;
use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_facts::{RefusedVersions, judges_each_version, refused_versions};
use crate::storage::blob_ref::{self, Noted, Outcome};
use crate::versioning::Kind;
use crate::versioning::attestation::AttestationInput;
use crate::versioning::notice::Notice;

use super::Images;

/// How long a deletion of an image takes at most, in seconds; the object
/// store's client answers within it.
const DELETION_SECONDS: u64 = 600;

/// How long a write waits before it asks again for an image the object store
/// gave no answer for, in seconds.
const SILENT_SECONDS: u64 = 30;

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

/// The refusal of a write that names the image `uri`, which says one thing
/// whatever the reason.
fn not_taken(uri: &str) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!(
            "names the image {uri}, which this server does not take by its address here; \
             send the image as `data` without `uri`"
        ))
        .with_path("DV_MULTIMEDIA.uri"),
    )
}

/// The refusal of a write that declares `declared` bytes for the new image `uri`,
/// which is `length` bytes long.
///
/// RM `DV_MULTIMEDIA.size` is the "Original size in bytes of unencoded
/// encapsulated data".
fn other_size(uri: &str, declared: i64, length: u64) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!(
            "declares {declared} bytes for the image {uri}, which is {length} bytes long"
        ))
        .with_path("DV_MULTIMEDIA.size"),
    )
}

/// What the object store answers of the images a write names, by their URIs.
pub(in crate::service) struct Asked {
    /// Those it does not hold.
    pub(in crate::service) missing: Vec<String>,
    /// The length in bytes of each it holds.
    lengths: BTreeMap<String, u64>,
}

/// The templates whose documents the running request's credential reads; `None`
/// outside a request.
fn reads() -> Option<CompositionReads> {
    crate::request_scope::read(|scope| scope.composition_reads)
        .flatten()
        .map(|asked| asked())
}

/// The versions of `objects`, of the EHR `ehr_id` with its verdict at hand, the running
/// request may not read; no statement where no rule reads a version.
///
/// # Errors
/// A database failure.
async fn versions_refused(
    conn: &mut sqlx::PgConnection,
    ehr_id: EhrId,
    objects: &[VoId],
) -> Result<RefusedVersions, ServiceError> {
    if !judges_each_version(Some(ehr_id)) {
        return Ok(RefusedVersions::default());
    }
    let refused = refused_versions(conn, objects).await?;
    if refused.moved() {
        return Err(ServiceError::access_refreshing());
    }
    Ok(refused)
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
    /// names, and answers which it holds. The note on a deletion
    /// that ended is lifted, so it refuses no write that may name a missing image.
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
    ) -> Result<Asked, ServiceError> {
        let mut found = Asked {
            missing: Vec::new(),
            lengths: BTreeMap::new(),
        };
        if named.is_empty() {
            return Ok(found);
        }
        let pool = self.blob_pool(kind);
        let uris: Vec<String> = named
            .iter()
            .map(|key| engine.store().uri_for(key))
            .collect();
        let noted = blob_ref::noted(pool, &uris).await?;
        refuse_deleting(&noted)?;
        let asked: Vec<_> = named.iter().map(|key| engine.store().length(key)).collect();
        // NOTE: our own design (#5774), the questions wait on the blob store, so the
        // request gives back the connections it keeps.
        let answers: Vec<_> =
            crate::db::acquire::awaiting(futures::stream::iter(asked).buffered(AT_ONCE).collect())
                .await;
        for (answer, uri) in answers.into_iter().zip(uris) {
            match answer {
                Ok(Some(length)) => {
                    found.lengths.insert(uri, length);
                }
                Ok(None) => found.missing.push(uri),
                Err(error) if carried.contains(&uri) => tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the object store did not say whether it holds an image a new version carries on"
                ),
                Err(error) => {
                    return Err(
                        ServiceError::overloaded(UNANSWERED, error).retrying_after(SILENT_SECONDS)
                    );
                }
            }
        }
        let ended: Vec<uuid::Uuid> = noted.iter().map(|note| note.id).collect();
        blob_ref::settle(pool, Outcome::Kept, &ended).await?;
        Ok(found)
    }

    /// The URIs of `uris` that a document of the EHR `images` goes into names and
    /// the running request is served, by its access and by its credential; none for a
    /// party, for an EHR it creates and where no credential says what it reads.
    ///
    /// # Errors
    /// As [`Self::judged_by_object`], and a database failure.
    async fn readable_images(
        &self,
        images: &Images,
        uris: &[String],
    ) -> Result<BTreeSet<String>, ServiceError> {
        let Some((ehr_id, reads)) = images.ehr_id.zip(reads()) else {
            return Ok(BTreeSet::new());
        };
        // The verdict on the EHR, by which the objects are judged below.
        self.judged_by_object(ehr_id).await?;
        let mut conn = acquire(&self.pool).await?;
        let naming = blob_ref::naming(&mut conn, ehr_id, uris, &reads).await?;
        let objects: Vec<VoId> = naming.iter().map(|(_, vo_id, _)| *vo_id).collect();
        // Asked of no object too, so an image without a document costs as many statements.
        let unread = self.unread_of(&mut conn, &objects).await?;
        let refused = versions_refused(&mut conn, ehr_id, &objects).await?;
        Ok(naming
            .into_iter()
            .filter(|(_, vo_id, versions)| {
                !unread.hidden.contains(vo_id)
                    && !unread.unknown.contains(vo_id)
                    && versions.iter().any(|at| !refused.at(*vo_id, *at))
            })
            .map(|(uri, ..)| uri)
            .collect())
    }

    /// The URIs of the images the object `held` of `kind` names, which a new version
    /// of it carries on: only what the versions name that the running request reads of
    /// an object of the EHR `images` goes into.
    ///
    /// # Errors
    /// As [`Self::judged_by_object`], and a database failure.
    async fn carried_images(
        &self,
        (kind, held): (Kind, VoId),
        images: &Images,
    ) -> Result<BTreeSet<String>, ServiceError> {
        let pool = self.blob_pool(kind);
        let Some(ehr_id) = images.ehr_id.filter(|_| !kind.is_demographic()) else {
            let carried = blob_ref::named_by(pool, held, None).await?;
            return Ok(carried.into_iter().map(|(uri, _)| uri).collect());
        };
        // NOTE: our own design (#8712), outside a request the server itself writes, and it reads
        // every template.
        let reads = reads().unwrap_or_default();
        let carried = blob_ref::named_by(pool, held, Some((ehr_id, &reads))).await?;
        if carried.is_empty() {
            return Ok(BTreeSet::new());
        }
        // The verdict on the EHR, by which the object is judged below.
        self.judged_by_object(ehr_id).await?;
        let mut conn = acquire(&self.pool).await?;
        let unread = self.unread_of(&mut conn, &[held]).await?;
        if !unread.hidden.is_empty() || !unread.unknown.is_empty() {
            return Ok(BTreeSet::new());
        }
        let refused = versions_refused(&mut conn, ehr_id, &[held]).await?;
        Ok(carried
            .into_iter()
            .filter(|(_, at)| !refused.at(held, *at))
            .map(|(uri, _)| uri)
            .collect())
    }

    /// Judges the images the views of `attestations` name, as [`Self::judge_named`]
    /// judges those of a body. `held` is the object of `kind` they attest.
    ///
    /// A view has no version of its own to say that an image is gone, so one the
    /// object store has lost is refused.
    ///
    /// # Errors
    /// As [`Self::judge_named`], and `422` for an image the object store has lost.
    pub(super) async fn judge_attested(
        &self,
        (kind, held): (Kind, Option<VoId>),
        attestations: &[AttestationInput],
        images: &Images,
    ) -> Result<(), ServiceError> {
        let Some(engine) = &self.multimedia else {
            return Ok(());
        };
        for attestation in attestations {
            let Some(view) = &attestation.parts.attested_view else {
                continue;
            };
            let named = engine.named_typed(view);
            let told = self
                .judge_named(engine, (kind, held), &named, images)
                .await?;
            if let Some(Notice::ImageMissing { uri, .. }) = told.first() {
                return Err(not_taken(uri));
            }
        }
        Ok(())
    }

    /// Judges the blobs `named` a body of `kind` names without bringing them:
    /// a notice for each the object store does not hold and the object `held`
    /// named before.
    ///
    /// The length of a new one is judged too. That of an image the object carries on
    /// is not, since the object may hold it from before any length was judged.
    ///
    /// A new one is judged by what the writer may read before the object store is
    /// asked, so the answer for it is one whatever the store holds. A demographic
    /// version keeps no notice, so the log says it instead.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] (`422`) for an image that is new to the
    /// object, that the write does not bring and that no document of the EHR the
    /// writer may read holds or that is not as long as the body declares, and as
    /// [`Self::missing_images`].
    pub(super) async fn judge_named(
        &self,
        engine: &MultimediaEngine,
        (kind, held): (Kind, Option<VoId>),
        Survey { named, sizes, .. }: &Survey,
        images: &Images,
    ) -> Result<Vec<Notice>, ServiceError> {
        if named.is_empty() {
            return Ok(Vec::new());
        }
        let carried = match held {
            Some(vo_id) => self.carried_images((kind, vo_id), images).await?,
            None => BTreeSet::new(),
        };
        let new: Vec<String> = named
            .iter()
            .map(|key| engine.store().uri_for(key))
            .filter(|uri| !carried.contains(uri) && !images.brought.contains(uri))
            .collect();
        if !new.is_empty() {
            let readable = self.readable_images(images, &new).await?;
            if let Some(uri) = new.iter().find(|uri| !readable.contains(*uri)) {
                return Err(not_taken(uri));
            }
        }
        let Asked { missing, lengths } = self.missing_images(engine, kind, named, &carried).await?;
        if let Some(uri) = missing.iter().find(|uri| !carried.contains(*uri)) {
            return Err(not_taken(uri));
        }
        for (key, declared) in sizes {
            let uri = engine.store().uri_for(key);
            if let Some(length) = lengths.get(&uri)
                && !carried.contains(&uri)
                && u64::try_from(*declared).ok() != Some(*length)
            {
                return Err(other_size(&uri, *declared, *length));
            }
        }
        if kind.is_demographic() {
            if let Some(party) = held.filter(|_| !missing.is_empty()) {
                tracing::warn!(
                    party = %party,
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
