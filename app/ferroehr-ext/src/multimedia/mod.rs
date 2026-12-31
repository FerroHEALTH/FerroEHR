// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `DV_MULTIMEDIA` externalization to S3-compatible object storage.
//!
//! No openEHR spec governs server-side blob storage: our own design, gated by
//! the platform's `multimedia.enabled` switch and the `multimedia` cargo
//! feature. With the switch off nothing here is constructed.
//!
//! On commit, an inline `DV_MULTIMEDIA.data` larger than the threshold goes to
//! a content-addressed blob store keyed by its SHA-256, and the canonical JSON
//! references it by `uri` with the RM integrity fields and the mandatory
//! unencoded `size` (RM 1.2.0 `DV_MULTIMEDIA`). On read it can be re-inlined
//! (`?expand_multimedia=true`) after its SHA-256 is verified.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): external FHIR resources, tenancy/event CRUD rows, \
              multimedia offload over stored fragments (families 3/6/8)"
)]

use std::collections::BTreeMap;

use serde_json::Value;

pub mod blob;
mod offload;
pub mod spool;
mod text;

use crate::multimedia::blob::{BlobError, BlobKey, BlobStore, BlobStoreParams};
use crate::multimedia::offload::DV_MULTIMEDIA;
use crate::multimedia::text::Base64Text;
use openehr_rm::v1_2::access::RmObject;

/// A failure in the multimedia externalization path.
#[derive(Debug, thiserror::Error)]
pub enum MultimediaError {
    /// The blob store failed an operation; the error names the operation and
    /// the key, with the backend's error as its source.
    #[error(transparent)]
    Store(#[from] BlobError),
    /// A blob's bytes do not hash to the key that names them: the integrity
    /// check failed, and nothing was stored or inlined.
    #[error("multimedia integrity check failed: blob {expected} holds bytes that hash to {actual}")]
    Integrity {
        /// The key, the SHA-256 the bytes should have.
        expected: BlobKey,
        /// The SHA-256 of the bytes actually seen.
        actual: BlobKey,
    },
    /// A `DV_MULTIMEDIA` holds `data` beside the URI of another blob of this
    /// store, so the two name different images; nothing was stored.
    #[error("a DV_MULTIMEDIA names blob {named} by its uri, and its data hashes to {actual}")]
    OtherImage {
        /// The blob the `uri` names.
        named: BlobKey,
        /// The SHA-256 of the `data`.
        actual: BlobKey,
    },
    /// A blob is not the length its record declares (`DV_MULTIMEDIA.size`,
    /// RM `Size_valid`), and nothing was stored or inlined.
    #[error("multimedia blob {key} is {actual} bytes, but its record declares {declared}")]
    Size {
        /// The blob.
        key: BlobKey,
        /// The length the record or the caller declared.
        declared: u64,
        /// The length of the bytes actually seen.
        actual: u64,
    },
    /// A `DV_MULTIMEDIA` value was structurally malformed (e.g. `data` not
    /// base64, or size out of range).
    #[error("malformed multimedia value: {0}")]
    Malformed(String),
    /// The blob store could not be built from its configuration.
    #[error("multimedia store configuration: {0}")]
    Config(String),
    /// The blob store's HTTP client or backend would not build, with the cause
    /// as the source (RFC 0201).
    #[error("the multimedia store client could not be built from its configuration")]
    ConfigFailed(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The platform's validation refused the configured endpoint; the cause is
    /// the platform's own error type, and its message masks any `userinfo`.
    #[error("the multimedia store endpoint is not valid")]
    Endpoint(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// A commit reached its transaction with an inline value that should have
    /// been externalized before it: a write path skipped
    /// [`MultimediaEngine::offload`].
    #[error(
        "a DV_MULTIMEDIA value above the offload threshold reached the commit transaction \
         inline; externalization must run before the transaction opens"
    )]
    NotExternalized,
}

/// What a walk over a body finds of the media a commit deals with.
#[derive(Debug, Default)]
pub struct Survey {
    /// Whether an inline value is still to be externalized.
    pub inline: bool,
    /// The *own* blobs the body names without their `data`, sorted and each
    /// once.
    pub named: Vec<BlobKey>,
    /// The `size` each value of `named` declares, sorted and each once.
    pub sizes: Vec<(BlobKey, i64)>,
}

/// The blobs [`MultimediaEngine::plan`] left to upload: their values already
/// rewritten into references, their bytes still held.
pub struct Planned(Vec<offload::Pending>);

impl Planned {
    /// How many blobs are left to upload.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The key of each blob left to upload.
    pub fn keys(&self) -> impl Iterator<Item = BlobKey> {
        self.0.iter().map(|pending| pending.key)
    }

    /// Whether no blob is left to upload.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

// NOTE: our own design, a planned blob's bytes are clinical content, so its `Debug` names only
// how many blobs it holds.
impl std::fmt::Debug for Planned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Planned")
            .field("blobs", &self.0.len())
            .finish()
    }
}

/// Whether the tree references any externalized blob (`s3://…`), in any bucket.
///
/// Bucket-blind because its caller has no store to compare against. A foreign
/// `https://` reference was never expandable, so it does not count.
#[must_use]
pub fn references_external_blob(root: &Value) -> bool {
    match root {
        Value::Object(map) => {
            if map.get("_type").and_then(Value::as_str) == Some(DV_MULTIMEDIA)
                && map
                    .get("uri")
                    .and_then(|u| u.get("value"))
                    .and_then(Value::as_str)
                    .is_some_and(|uri| uri.starts_with("s3://"))
            {
                return true;
            }
            map.values().any(references_external_blob)
        }
        Value::Array(items) => items.iter().any(references_external_blob),
        _ => false,
    }
}

/// The runtime engine: the blob store with its offload threshold.
///
/// Held whenever a store is reachable. `offload_enabled` governs only whether
/// new blobs leave the database; expansion stays available, so a record that
/// already references a blob is always served.
#[derive(Debug, Clone)]
pub struct MultimediaEngine {
    store: BlobStore,
    threshold: usize,
    offload_enabled: bool,
    spools: spool::Spools,
}

impl MultimediaEngine {
    /// Build the engine from the store's parameters and the offload threshold.
    ///
    /// # Errors
    /// [`MultimediaError::Config`] or [`MultimediaError::ConfigFailed`] when
    /// the blob store cannot be built.
    pub fn from_params(params: BlobStoreParams, threshold: usize) -> Result<Self, MultimediaError> {
        Ok(Self::from_parts(BlobStore::from_params(params)?, threshold))
    }

    /// Sets whether NEW content may be externalized. `false` leaves the expand
    /// path fully functional, which is what keeps already-offloaded records
    /// readable after the integration is switched off.
    #[must_use]
    pub const fn with_offload_enabled(mut self, enabled: bool) -> Self {
        self.offload_enabled = enabled;
        self
    }

    /// Whether new content may be externalized.
    #[must_use]
    pub const fn offload_enabled(&self) -> bool {
        self.offload_enabled
    }

    /// The engine over an already-built store, with offload on.
    #[must_use]
    pub fn from_parts(store: BlobStore, threshold: usize) -> Self {
        Self {
            store,
            threshold,
            offload_enabled: true,
            spools: spool::Spools::default(),
        }
    }

    /// A reader for a canonical JSON commit body of `content_length` bytes
    /// that spools its large `data` as it streams in ([`spool::BodySpool`]),
    /// for [`Self::plan_typed`] to take; `None` when offload is off or the
    /// body is too short to carry a value past the threshold.
    #[must_use]
    pub fn body_spool(&self, content_length: Option<u64>) -> Option<spool::BodySpool> {
        let threshold = u64::try_from(self.threshold).unwrap_or(u64::MAX);
        if !self.offload_enabled || content_length.is_some_and(|n| n <= threshold) {
            return None;
        }
        Some(spool::BodySpool::new(
            self.spools.clone(),
            self.threshold,
            spool::REWRITTEN_CAPACITY,
        ))
    }

    /// The underlying content-addressed blob store.
    #[must_use]
    pub const fn store(&self) -> &BlobStore {
        &self.store
    }

    /// Externalize every qualifying inline `DV_MULTIMEDIA` in `canonical`,
    /// uploading the blobs. Rewrites `canonical` in place; a below-threshold or
    /// already-external value is left untouched.
    ///
    /// Runs before the commit's transaction opens, so no database connection
    /// waits on an upload; a commit that fails after it leaves an unreferenced
    /// blob, which costs storage and never correctness.
    ///
    /// # Errors
    /// [`MultimediaError::Malformed`] when an inline `data` is not base64 or
    /// exceeds the i64 byte range, or [`MultimediaError::Store`] on an upload
    /// failure (the caller aborts the commit, so nothing is persisted on
    /// error).
    pub async fn offload(&self, canonical: &mut Value) -> Result<(), MultimediaError> {
        let planned = self.plan(canonical)?;
        self.write(planned).await
    }

    /// The first half of [`Self::offload`]: rewrites each qualifying inline
    /// value of `canonical` into its reference and returns the blobs still to
    /// upload, with no I/O. Its digests run over every byte of every blob, so a
    /// caller on an async worker runs it off the worker when
    /// [`Self::survey`] says it has a blob to plan.
    ///
    /// # Errors
    /// [`MultimediaError::Malformed`] as [`Self::offload`], and
    /// [`MultimediaError::OtherImage`].
    pub fn plan(&self, canonical: &mut Value) -> Result<Planned, MultimediaError> {
        if !self.offload_enabled {
            return Ok(Planned(Vec::new()));
        }
        offload::plan_offload(canonical, self.threshold, &self.store).map(Planned)
    }

    /// [`Self::plan`] over a typed RM value.
    ///
    /// # Errors
    /// As [`Self::plan`].
    pub fn plan_typed(&self, value: &mut dyn RmObject) -> Result<Planned, MultimediaError> {
        if !self.offload_enabled {
            return Ok(Planned(Vec::new()));
        }
        offload::plan_offload_typed(value, self.threshold, &self.store, &self.spools).map(Planned)
    }

    /// What [`Self::plan`] has to externalize in `canonical`, and the blobs it
    /// names without bringing them: a check of lengths and URIs alone, with no
    /// byte decoded.
    ///
    /// # Errors
    /// [`MultimediaError::Malformed`] when an inline `data` is not padded base64.
    pub fn survey(&self, canonical: &Value) -> Result<Survey, MultimediaError> {
        offload::survey(canonical, self.threshold, &self.store).map(|found| self.allowed(found))
    }

    /// [`Self::survey`] over a typed RM value.
    ///
    /// # Errors
    /// As [`Self::survey`].
    pub fn survey_typed(&self, value: &dyn RmObject) -> Result<Survey, MultimediaError> {
        offload::survey_typed(value, self.threshold, &self.store, &self.spools)
            .map(|found| self.allowed(found))
    }

    /// The *own* blobs the typed RM value `value` names without their `data`, as
    /// [`Self::survey`] finds them; it does not look for inline values.
    #[must_use]
    pub fn named_typed(&self, value: &dyn RmObject) -> Survey {
        let mut found = Survey::default();
        offload::collect_named_typed(value, &self.store, &mut found);
        offload::settled(found)
    }

    /// `found` with nothing to externalize where the offload is disabled.
    fn allowed(&self, mut found: Survey) -> Survey {
        found.inline = found.inline && self.offload_enabled;
        found
    }

    /// The second half of [`Self::offload`]: writes each blob `planned` names
    /// to the store, once.
    ///
    /// # Errors
    /// The store's failure.
    pub async fn write(&self, planned: Planned) -> Result<(), MultimediaError> {
        for blob in planned.0 {
            self.store
                .write_if_absent(&blob.key, blob.size, blob.data.chunks())
                .await?;
        }
        Ok(())
    }

    /// [`Self::ensure_externalized`] over a typed RM value.
    ///
    /// # Errors
    /// As [`Self::ensure_externalized`].
    pub fn ensure_externalized_typed(&self, value: &dyn RmObject) -> Result<(), MultimediaError> {
        if self.survey_typed(value)?.inline {
            return Err(MultimediaError::NotExternalized);
        }
        Ok(())
    }

    /// Refuses a body that still holds a value [`Self::offload`] would have
    /// externalized: the commit transaction's check that externalization ran
    /// before it.
    ///
    /// # Errors
    /// [`MultimediaError::NotExternalized`] for such a body, and
    /// [`MultimediaError::Malformed`] when an inline `data` is not base64.
    pub fn ensure_externalized(&self, canonical: &Value) -> Result<(), MultimediaError> {
        if self.survey(canonical)?.inline {
            return Err(MultimediaError::NotExternalized);
        }
        Ok(())
    }

    /// Re-inline every externalized `DV_MULTIMEDIA` (of *our* blobs) in
    /// `canonical`, each blob streamed from the store and proven against its
    /// key before anything is inlined. A value already inline, or referencing a
    /// foreign URI, is left as-is.
    ///
    /// Answers the blobs the store has lost, sorted; their values stay as they
    /// are stored. The key proves the bytes, so a value whose declared `size` is
    /// wrong is inlined.
    ///
    /// # Errors
    /// [`MultimediaError::Integrity`] when a blob is not what its key says, or
    /// [`MultimediaError::Store`] when the backend fails, its bucket missing
    /// included.
    pub async fn expand(&self, canonical: &mut Value) -> Result<Vec<BlobKey>, MultimediaError> {
        let keys = offload::collect_expand_keys(canonical, &self.store);
        let mut lost = Vec::new();
        let mut fetched = BTreeMap::new();
        for (key, declared) in keys {
            let mut text = Base64Text::for_size(declared);
            let read = self
                .store
                .read_verified(&key, |chunk| {
                    text.push(chunk);
                    Ok::<(), MultimediaError>(())
                })
                .await;
            match read {
                Ok(_) => {
                    fetched.insert(key, text.finish());
                }
                Err(MultimediaError::Store(error))
                    if error.is_not_found() && !self.store.exists(&key).await? =>
                {
                    lost.push(key);
                }
                Err(error) => return Err(error),
            }
        }
        offload::apply_expand(canonical, fetched, &self.store);
        Ok(lost)
    }

    /// The keys of *our* externalized media referenced anywhere in
    /// `canonical`, sorted and each once (for GC and dump/load).
    #[must_use]
    pub fn referenced_keys(&self, canonical: &Value) -> Vec<BlobKey> {
        offload::referenced_keys(canonical, &self.store)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::multimedia::references_external_blob;

    /// The bucket-blind detector answers the question its one caller asks:
    /// "would an expansion request have had work to do here?"
    #[test]
    fn detects_only_externalized_references() {
        let inline = json!({
            "_type": "DV_MULTIMEDIA",
            "data": "AAEC",
            "size": 3
        });
        assert!(
            !references_external_blob(&inline),
            "inline content needs no expansion"
        );

        // A foreign URI was never expandable, so its presence is not a failure.
        let foreign = json!({
            "_type": "DV_MULTIMEDIA",
            "uri": {"_type": "DV_URI", "value": "https://example.test/scan.png"},
            "size": 3
        });
        assert!(!references_external_blob(&foreign));

        // Nested arbitrarily deep, because a composition is a tree.
        let external = json!({
            "_type": "COMPOSITION",
            "content": [{"items": [{
                "_type": "DV_MULTIMEDIA",
                "uri": {"_type": "DV_URI", "value": "s3://openehr-multimedia/abc123"},
                "size": 3
            }]}]
        });
        assert!(references_external_blob(&external));

        // A non-DV_MULTIMEDIA node carrying an s3 URI is not a blob reference.
        let decoy = json!({"_type": "DV_URI", "value": "s3://openehr-multimedia/abc123"});
        assert!(!references_external_blob(&decoy));
    }
}
