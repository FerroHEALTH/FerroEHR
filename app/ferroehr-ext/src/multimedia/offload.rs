// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The canonical-JSON transforms: externalizing large inline
//! `DV_MULTIMEDIA.data` on the commit path and re-inlining externalized blobs
//! on the read path.
//!
//! Synchronous functions over `serde_json::Value`;
//! [`MultimediaEngine`](super::MultimediaEngine) drives the blob I/O. No
//! openEHR spec governs the blob-storage mechanism: our own design.
//!
//! Per RM 1.2.0 `DV_MULTIMEDIA`
//! (`RM/docs/UML/classes/org.openehr.rm.data_types.dv_multimedia.adoc`), an
//! externalized value drops inline `data`, gains a `uri` (`is_external`),
//! carries the mandatory unencoded `size`, and, setting `integrity_check`,
//! must also set `integrity_check_algorithm` from the openEHR `Integrity check
//! algorithms` code set (`Not_empty`, `Integrity_check_validity`,
//! `Integrity_check_algorithm_validity`, `Size_valid`). The algorithm code is
//! `SHA-256`.
//!
//! The inline base64 `data` is decoded in fixed windows, never into one buffer
//! the size of the blob.

#![expect(
    clippy::doc_markdown,
    reason = "openEHR identifiers (CODE_PHRASE, DV_URI, …) read as prose in this \
              module's docs"
)]
#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): external FHIR resources, tenancy/event CRUD rows, \
              multimedia offload over stored fragments (families 3/6/8)"
)]

use std::collections::BTreeMap;

use base64::Engine as _;
use bytes::Bytes;
use openehr_base::prelude::TerminologyId;
use openehr_rm::prelude::{CodePhrase, DvMultimedia, DvUri, DvUriData};
use openehr_rm::v1_2::access::RmObject;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use super::blob::{BlobKey, BlobStore};
use super::spool::Spools;
use super::{MultimediaError, Survey};

/// The `_type` of the node we externalize.
pub(super) const DV_MULTIMEDIA: &str = "DV_MULTIMEDIA";
/// openEHR `Integrity check algorithms` code-set id (TERM 3.1.0).
const INTEGRITY_ALGORITHM_TERMINOLOGY_ID: &str = "openehr_integrity_check_algorithms";
/// The integrity-check algorithm we compute (openEHR code-set entry).
pub(super) const SHA256_CODE: &str = "SHA-256";
/// How many base64 characters one decode window holds: a multiple of 4, so
/// every window but the last decodes on its own.
const DECODE_WINDOW: usize = 64 * 1024;

/// The base64 (standard, padded) engine openEHR canonical JSON uses for
/// `Array<Octet>` fields (`data`, `integrity_check`).
pub(super) fn b64() -> &'static base64::engine::general_purpose::GeneralPurpose {
    &base64::engine::general_purpose::STANDARD
}

/// The `integrity_check_algorithm` CODE_PHRASE for SHA-256, in canonical JSON.
fn integrity_algorithm_code_phrase() -> Value {
    openehr_its::json::to_canonical_value(&integrity_algorithm())
}

/// The `integrity_check_algorithm` CODE_PHRASE for SHA-256.
fn integrity_algorithm() -> CodePhrase {
    CodePhrase {
        terminology_id: TerminologyId {
            value: INTEGRITY_ALGORITHM_TERMINOLOGY_ID.to_owned(),
        },
        code_string: SHA256_CODE.to_owned(),
        preferred_term: None,
    }
}

/// The decoded length of a padded base64 text, read off its length and
/// padding alone; `None` when the length is not a multiple of 4.
fn decoded_len(data: &str) -> Option<usize> {
    if !data.len().is_multiple_of(4) {
        return None;
    }
    let padding = data.bytes().rev().take(2).filter(|&b| b == b'=').count();
    // Every 4 characters carry 3 bytes, less one per padding character.
    data.len()
        .div_euclid(4)
        .checked_mul(3)?
        .checked_sub(padding)
}

/// The bytes of a base64 text, decoded one window at a time.
pub(super) fn decoded_chunks(
    data: &str,
) -> impl Iterator<Item = Result<Bytes, MultimediaError>> + '_ {
    data.as_bytes().chunks(DECODE_WINDOW).map(|window| {
        b64().decode(window).map(Bytes::from).map_err(|e| {
            MultimediaError::Malformed(format!("DV_MULTIMEDIA.data is not base64: {e}"))
        })
    })
}

/// A blob the commit has to upload: its key, its unencoded length, and the
/// base64 text it was inline as, moved out of the record.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pending {
    pub(super) key: BlobKey,
    pub(super) size: u64,
    pub(super) data: Source,
}

/// Where a pending blob's bytes are: the base64 text it was inline as, or the
/// bytes its request body was decoded to as it streamed in.
#[derive(PartialEq, Eq)]
pub(super) enum Source {
    /// The base64 text.
    Text(String),
    /// The decoded bytes, in order.
    Spooled(Vec<Bytes>),
}

// NOTE: our own design, a blob's bytes are clinical content, so its `Debug` names only its kind.
impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text",
            Self::Spooled(_) => "Spooled",
        })
    }
}

impl Source {
    /// The blob's decoded bytes, in chunks.
    pub(super) fn chunks(
        &self,
    ) -> Box<dyn Iterator<Item = Result<Bytes, MultimediaError>> + Send + '_> {
        match self {
            Self::Text(text) => Box::new(decoded_chunks(text)),
            Self::Spooled(chunks) => Box::new(chunks.iter().cloned().map(Ok)),
        }
    }
}

/// Declares `$name`, which visits every `DV_MULTIMEDIA` object in a tree and
/// calls `f` on its map, through the whole tree, a node's own `thumbnail` (a
/// nested `DV_MULTIMEDIA`) included; `$values` reads a map's members.
macro_rules! multimedia_walk {
    ($(#[$doc:meta])* $name:ident, $value:ty, $map:ty, $values:ident) => {
        $(#[$doc])*
        fn $name<F: FnMut($map)>(v: $value, f: &mut F) {
            match v {
                Value::Object(map) => {
                    if map.get("_type").and_then(Value::as_str) == Some(DV_MULTIMEDIA) {
                        f(map);
                    }
                    for child in map.$values() {
                        $name(child, f);
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        $name(item, f);
                    }
                }
                _ => {}
            }
        }
    };
}

multimedia_walk!(
    /// Every `DV_MULTIMEDIA` map of the tree, to change in place.
    walk_multimedia,
    &mut Value,
    &mut Map<String, Value>,
    values_mut
);
multimedia_walk!(
    /// Every `DV_MULTIMEDIA` map of the tree.
    visit_multimedia,
    &Value,
    &Map<String, Value>,
    values
);

/// The URI a `DV_MULTIMEDIA` map references, if any.
fn uri_of(map: &Map<String, Value>) -> Option<&str> {
    map.get("uri")
        .and_then(|u| u.get("value"))
        .and_then(Value::as_str)
}

/// The keys of *our* externalized blobs referenced anywhere in the tree, sorted
/// and each once. Used by GC and dump/load.
#[must_use]
pub(super) fn referenced_keys(root: &Value, store: &BlobStore) -> Vec<BlobKey> {
    let mut out = Vec::new();
    visit_multimedia(root, &mut |map| {
        if let Some(key) = uri_of(map).and_then(|uri| store.key_from_uri(uri)) {
            out.push(key);
        }
    });
    out.sort_unstable();
    out.dedup();
    out
}

/// The blob a `DV_MULTIMEDIA` map names by one of *our* URIs, if any.
fn named(map: &Map<String, Value>, store: &BlobStore) -> Option<BlobKey> {
    uri_of(map).and_then(|uri| store.key_from_uri(uri))
}

/// Whether a `DV_MULTIMEDIA` map holds inline `data` a commit externalizes:
/// `data` larger than `threshold` with no `uri`, or `data` of any size beside
/// one of *our* URIs, as an expanded read returns it. A value of a foreign URI
/// is client-managed.
fn qualifies(
    map: &Map<String, Value>,
    threshold: usize,
    store: &BlobStore,
) -> Result<bool, MultimediaError> {
    let Some(data) = map.get("data").and_then(Value::as_str) else {
        return Ok(false);
    };
    if map.get("uri").is_some_and(|u| !u.is_null()) {
        return Ok(named(map, store).is_some());
    }
    let length = decoded_len(data).ok_or_else(|| {
        MultimediaError::Malformed(
            "DV_MULTIMEDIA.data is not base64: its length is not a multiple of 4".to_owned(),
        )
    })?;
    Ok(length > threshold)
}

/// `found` with each named blob once, in order.
pub(super) fn settled(mut found: Survey) -> Survey {
    found.named.sort_unstable();
    found.named.dedup();
    found
}

/// Surveys the `DV_MULTIMEDIA` values in the tree.
///
/// # Errors
/// [`MultimediaError::Malformed`] when an inline `data` is not padded base64.
pub(super) fn survey(
    root: &Value,
    threshold: usize,
    store: &BlobStore,
) -> Result<Survey, MultimediaError> {
    let mut found = Survey::default();
    let mut error = None;
    visit_multimedia(root, &mut |map| match qualifies(map, threshold, store) {
        Ok(inline) => {
            found.inline = found.inline || inline;
            if !inline {
                found.named.extend(expandable(map, store));
            }
        }
        Err(e) => error = error.take().or(Some(e)),
    });
    error.map_or_else(|| Ok(settled(found)), Err)
}

/// Refuses `data` of the digest `actual` beside the URI of the blob `named`.
///
/// # Errors
/// [`MultimediaError::OtherImage`] when the two differ.
fn of_its_uri(named: Option<BlobKey>, actual: BlobKey) -> Result<(), MultimediaError> {
    match named {
        Some(named) if named != actual => Err(MultimediaError::OtherImage { named, actual }),
        _ => Ok(()),
    }
}

/// The SHA-256 digest and the decoded byte length of the base64 `data`.
///
/// # Errors
/// [`MultimediaError::Malformed`] when `data` is not base64.
fn digest_of(data: &str) -> Result<([u8; 32], u64), MultimediaError> {
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    for chunk in decoded_chunks(data) {
        let chunk = chunk?;
        hasher.update(&chunk);
        size = size.saturating_add(super::blob::len64(chunk.len()));
    }
    Ok((hasher.finalize().into(), size))
}

/// Rewrites one `DV_MULTIMEDIA` map for externalization and returns the blob to
/// upload, or `None` when it does not qualify.
///
/// [`qualifies`] says which do; a value of a foreign `uri` is client-managed and
/// stored verbatim.
fn offload_one(
    map: &mut Map<String, Value>,
    threshold: usize,
    store: &BlobStore,
) -> Result<Option<Pending>, MultimediaError> {
    if !qualifies(map, threshold, store)? {
        return Ok(None);
    }
    let Some(Value::String(data)) = map.get("data") else {
        return Ok(None);
    };
    let (digest, size) = digest_of(data)?;
    let key = BlobKey::from_digest(digest);
    of_its_uri(named(map, store), key)?;
    let declared = i64::try_from(size).map_err(|e| {
        MultimediaError::Malformed(format!(
            "DV_MULTIMEDIA.data exceeds the i64 byte range: {e}"
        ))
    })?;

    // Drop inline data, become external, carry integrity and size: `Not_empty`
    // via `uri`, `Integrity_check_*`, `Size_valid`.
    let Some(Value::String(data)) = map.remove("data") else {
        return Ok(None);
    };
    map.insert(
        "uri".to_owned(),
        openehr_its::json::to_canonical_value(&DvUri::DvUri(DvUriData {
            value: store.uri_for(&key),
        })),
    );
    map.insert(
        "integrity_check".to_owned(),
        Value::String(b64().encode(digest)),
    );
    map.insert(
        "integrity_check_algorithm".to_owned(),
        integrity_algorithm_code_phrase(),
    );
    map.insert("size".to_owned(), Value::Number(declared.into()));
    Ok(Some(Pending {
        key,
        size,
        data: Source::Text(data),
    }))
}

/// Externalizes every qualifying inline `DV_MULTIMEDIA` under `root` in place
/// and returns the blobs the caller must upload, so a failed upload aborts the
/// commit before anything is stored.
pub(super) fn plan_offload(
    root: &mut Value,
    threshold: usize,
    store: &BlobStore,
) -> Result<Vec<Pending>, MultimediaError> {
    let mut pending: Vec<Pending> = Vec::new();
    let mut error: Option<MultimediaError> = None;
    walk_multimedia(root, &mut |map| {
        if error.is_some() {
            return;
        }
        match offload_one(map, threshold, store) {
            Ok(Some(blob)) => pending.push(blob),
            Ok(None) => {}
            Err(e) => error = Some(e),
        }
    });
    match error {
        Some(e) => Err(e),
        None => Ok(pending),
    }
}

/// Every `DV_MULTIMEDIA` of a typed RM value, its thumbnails included, in
/// attribute order.
fn walk_multimedia_typed(
    node: &mut dyn RmObject,
    f: &mut dyn FnMut(&mut DvMultimedia) -> Result<(), MultimediaError>,
) -> Result<(), MultimediaError> {
    if let Some(multimedia) = node.as_any_mut().downcast_mut::<DvMultimedia>() {
        f(multimedia)?;
    }
    for (_, child) in node.children_mut() {
        walk_multimedia_typed(child, f)?;
    }
    Ok(())
}

/// The read-only twin of [`walk_multimedia_typed`].
fn visit_multimedia_typed(
    node: &dyn RmObject,
    f: &mut dyn FnMut(&DvMultimedia) -> Result<(), MultimediaError>,
) -> Result<(), MultimediaError> {
    if let Some(multimedia) = node.as_any().downcast_ref::<DvMultimedia>() {
        f(multimedia)?;
    }
    for (_, _, child) in node.children() {
        visit_multimedia_typed(child, f)?;
    }
    Ok(())
}

/// Puts into `found` the blob of each `DV_MULTIMEDIA` under `node` that names one of
/// *ours* and holds no `data`.
pub(super) fn collect_named_typed(
    node: &dyn RmObject,
    store: &BlobStore,
    found: &mut Vec<BlobKey>,
) {
    if let Some(value) = node.as_any().downcast_ref::<DvMultimedia>()
        && value.data.is_none()
    {
        found.extend(named_typed(value, store));
    }
    for (_, _, child) in node.children() {
        collect_named_typed(child, store, found);
    }
}

/// The blob a typed `DV_MULTIMEDIA` names by one of *our* URIs, if any.
fn named_typed(value: &DvMultimedia, store: &BlobStore) -> Option<BlobKey> {
    let uri = match value.uri.as_ref()? {
        DvUri::DvUri(uri) => &uri.value,
        DvUri::DvEhrUri(uri) => &uri.value,
    };
    store.key_from_uri(uri)
}

/// [`qualifies`] over a typed `DV_MULTIMEDIA`.
fn qualifies_typed(
    value: &DvMultimedia,
    threshold: usize,
    store: &BlobStore,
    spools: &Spools,
) -> Result<bool, MultimediaError> {
    let Some(data) = value.data.as_deref() else {
        return Ok(false);
    };
    if value.uri.is_some() {
        return Ok(named_typed(value, store).is_some());
    }
    if spools.size_of(data).is_some() {
        return Ok(true);
    }
    let length = decoded_len(data).ok_or_else(|| {
        MultimediaError::Malformed(
            "DV_MULTIMEDIA.data is not base64: its length is not a multiple of 4".to_owned(),
        )
    })?;
    Ok(length > threshold)
}

/// [`survey`] over a typed RM value.
///
/// # Errors
/// [`MultimediaError::Malformed`] when an inline `data` is not padded base64.
pub(super) fn survey_typed(
    root: &dyn RmObject,
    threshold: usize,
    store: &BlobStore,
    spools: &Spools,
) -> Result<Survey, MultimediaError> {
    let mut found = Survey::default();
    visit_multimedia_typed(root, &mut |value| {
        // A spooled `data` beside a foreign `uri` still waits for the plan, which
        // gives it back as its text.
        let spooled = value.data.as_deref().and_then(|d| spools.size_of(d));
        found.inline =
            found.inline || spooled.is_some() || qualifies_typed(value, threshold, store, spools)?;
        if value.data.is_none() {
            found.named.extend(named_typed(value, store));
        }
        Ok(())
    })?;
    Ok(settled(found))
}

/// [`plan_offload`] over a typed RM value: every qualifying inline
/// `DV_MULTIMEDIA` becomes external in place, with the same `uri`,
/// `integrity_check`, `integrity_check_algorithm` and `size` the canonical
/// rewrite writes.
///
/// # Errors
/// [`MultimediaError::Malformed`] when an inline `data` is not base64, or
/// decodes past the `Integer` range RM `DV_MULTIMEDIA.size` holds.
pub(super) fn plan_offload_typed(
    root: &mut dyn RmObject,
    threshold: usize,
    store: &BlobStore,
    spools: &Spools,
) -> Result<Vec<Pending>, MultimediaError> {
    let mut pending: Vec<Pending> = Vec::new();
    walk_multimedia_typed(root, &mut |value| {
        // A value with a foreign `uri` is stored as it came, so a spooled `data`
        // of one becomes its text again.
        let named = named_typed(value, store);
        if value.uri.is_some()
            && named.is_none()
            && let Some(text) = value.data.as_deref().and_then(|d| spools.text_of(d))
        {
            value.data = Some(text);
        }
        if !qualifies_typed(value, threshold, store, spools)? {
            return Ok(());
        }
        let Some(data) = value.data.take() else {
            return Ok(());
        };
        let (digest, size, data) = if let Some(spooled) = spools.spooled(&data) {
            (
                spooled.digest,
                spooled.size,
                Source::Spooled(spooled.chunks),
            )
        } else {
            let (digest, size) = digest_of(&data)?;
            (digest, size, Source::Text(data))
        };
        let key = BlobKey::from_digest(digest);
        of_its_uri(named, key)?;
        value.size = i32::try_from(size).map_err(|e| {
            MultimediaError::Malformed(format!(
                "DV_MULTIMEDIA.data exceeds the Integer range of DV_MULTIMEDIA.size: {e}"
            ))
        })?;
        value.uri = Some(DvUri::DvUri(DvUriData {
            value: store.uri_for(&key),
        }));
        value.integrity_check = Some(b64().encode(digest));
        value.integrity_check_algorithm = Some(Box::new(integrity_algorithm()));
        pending.push(Pending { key, size, data });
        Ok(())
    })?;
    Ok(pending)
}

/// The keys the read-path expansion must fetch, sorted and each once, with the
/// unencoded size its record declares (0 when it declares none): every
/// `DV_MULTIMEDIA` that references one of *our* blobs and is not already
/// inline.
pub(super) fn collect_expand_keys(root: &Value, store: &BlobStore) -> Vec<(BlobKey, u64)> {
    let mut out = Vec::new();
    visit_multimedia(root, &mut |map| {
        if map.get("data").and_then(Value::as_str).is_none()
            && let Some(key) = uri_of(map).and_then(|uri| store.key_from_uri(uri))
        {
            // NOTE: our own design (#7226), the size only sizes a buffer, and the read proves
            // the length, so a record that declares none reserves nothing.
            out.push((key, map.get("size").and_then(Value::as_u64).unwrap_or(0)));
        }
    });
    out.sort_unstable();
    out.dedup_by_key(|(key, _)| *key);
    out
}

/// A fetched, verified blob: its base64 text and its unencoded length.
#[derive(Debug)]
pub(super) struct Fetched {
    pub(super) data: String,
    pub(super) size: u64,
}

/// The key of our blob a `DV_MULTIMEDIA` map references while it holds no
/// inline `data`: the one an expansion inlines.
fn expandable(map: &Map<String, Value>, store: &BlobStore) -> Option<BlobKey> {
    if map.get("data").and_then(Value::as_str).is_some() {
        return None;
    }
    named(map, store)
}

/// Re-inlines externalized `DV_MULTIMEDIA` values in place from the verified
/// blobs the caller fetched. The `uri` and integrity fields are kept (both
/// `is_inline` and `is_external`, which the RM allows), so a later commit of
/// the same body externalizes it again.
///
/// Each blob's text moves into the last value that references it, and only
/// a blob referenced more than once is copied, so a 32 MiB blob is not held
/// twice while it is inlined (#7226).
///
/// # Errors
/// [`MultimediaError::Size`] when a value's declared `size` is not the length
/// of the blob it references (`Size_valid`); nothing is inlined then.
pub(super) fn apply_expand(
    root: &mut Value,
    mut fetched: BTreeMap<BlobKey, Fetched>,
    store: &BlobStore,
) -> Result<(), MultimediaError> {
    let mut error: Option<MultimediaError> = None;
    let mut uses: BTreeMap<BlobKey, usize> = BTreeMap::new();
    visit_multimedia(root, &mut |map| {
        if error.is_some() {
            return;
        }
        let Some(key) = expandable(map, store) else {
            return;
        };
        let Some(blob) = fetched.get(&key) else {
            return;
        };
        let counted = uses.entry(key).or_insert(0);
        *counted = counted.saturating_add(1);
        if let Some(declared) = map.get("size").and_then(Value::as_u64)
            && declared != blob.size
        {
            error = Some(MultimediaError::Size {
                key,
                declared,
                actual: blob.size,
            });
        }
    });
    if let Some(e) = error {
        return Err(e);
    }
    walk_multimedia(root, &mut |map| {
        let Some(key) = expandable(map, store) else {
            return;
        };
        let last = uses.get_mut(&key).is_some_and(|left| {
            *left = left.saturating_sub(1);
            *left == 0
        });
        let data = if last {
            fetched.remove(&key).map(|blob| blob.data)
        } else {
            fetched.get(&key).map(|blob| blob.data.clone())
        };
        if let Some(data) = data {
            map.insert("data".to_owned(), Value::String(data));
        }
    });
    Ok(())
}

#[cfg(test)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "the test helpers take an owned Value so call sites can pass a \
              json! literal directly"
)]
#[path = "offload/tests.rs"]
mod tests;
