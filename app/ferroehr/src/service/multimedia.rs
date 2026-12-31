// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the service hands `DV_MULTIMEDIA` content to the blob store: the
//! externalization every write runs before it holds a database connection, and
//! the expansion a read runs on request. No openEHR spec governs storage
//! movement; the stored and served canonical forms are RM `DV_MULTIMEDIA`
//! either way. Our own design (#5934).
//!
//! The upload runs first and the commit after it, so no pooled connection and
//! no transaction waits on the blob store. A commit that fails after its upload
//! leaves an unreferenced blob, which costs storage and never correctness. A blob
//! an erasure deletes between the two refuses the commit (#8703). The
//! commit transaction refuses a body that still holds a value to externalize,
//! so a write path that skips this fails loudly instead of uploading under a
//! lock.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): multimedia offload over stored fragments \
              (family 8): the body is the canonical JSON the commit stores"
)]

use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use crate::error::ServiceError;
#[cfg(feature = "multimedia")]
use crate::error::Violation;
#[cfg(feature = "multimedia")]
use crate::extensions::multimedia::sweep;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::response::Expanded;
use crate::storage::blob_ref;
#[cfg(feature = "multimedia")]
use crate::storage::blob_ref::Outcome;
use crate::versioning::Kind;
#[cfg(not(feature = "multimedia"))]
use crate::versioning::attestation::AttestationInput;
use crate::versioning::attestation::PendingAttest;
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::change::Change;
use crate::versioning::notice::Notice;

#[cfg(feature = "multimedia")]
mod named;
mod stored;

/// What the images are judged by that the bodies of one write name.
#[derive(Debug)]
#[cfg_attr(
    not(feature = "multimedia"),
    expect(dead_code, reason = "only the multimedia twin judges an image")
)]
pub(crate) struct Images {
    /// The EHR the write goes into; `None` for a party and for an EHR it creates.
    ehr_id: Option<EhrId>,
    /// The URIs of the images its bodies brought so far.
    brought: BTreeSet<String>,
}

impl Images {
    /// Those of a write into `ehr_id` that brought none yet.
    pub(crate) fn of(ehr_id: Option<EhrId>) -> Self {
        Self {
            ehr_id,
            brought: BTreeSet::new(),
        }
    }
}

impl FerroEhrService {
    /// Removes, in both domains, the notes on deleted blobs that are older than a day
    /// (GDPR Art. 5(1)(e)), and answers how many (#8703).
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when a domain cannot be written.
    pub async fn expire_collected_blobs(&self) -> Result<u64, ServiceError> {
        let clinical = blob_ref::expire(&self.pool).await?;
        Ok(clinical + blob_ref::expire(&self.demographic_pool).await?)
    }

    /// Goes on with the collections of blobs nobody finished ([`sweep::unfinished`]), and
    /// answers how many blobs went; none without an object store.
    ///
    /// # Errors
    /// [`SweepError`](sweep::SweepError) when a domain or the store fails.
    #[cfg(feature = "multimedia")]
    pub async fn finish_collections(&self) -> Result<usize, sweep::SweepError> {
        let Some(engine) = &self.multimedia else {
            return Ok(0);
        };
        sweep::unfinished(engine.store(), (&self.pool, &self.demographic_pool)).await
    }

    /// Runs [`Self::expire_collected_blobs`], and goes on with the unfinished collections,
    /// at once and then every `every`, whether or not this server still externalizes.
    pub fn spawn_collected_blobs(self: &Arc<Self>, every: Duration) {
        tokio::spawn(collected_blobs(Arc::clone(self), every));
    }

    /// A reader that spools the large multimedia data of a canonical JSON
    /// COMPOSITION body of `content_length` bytes as it streams in, for the
    /// commit's externalization to take (#5955); `None` without a multimedia
    /// engine that offloads.
    #[cfg(feature = "multimedia")]
    #[must_use]
    pub fn body_spool(
        &self,
        content_length: Option<u64>,
    ) -> Option<ferroehr_ext::multimedia::spool::BodySpool> {
        self.multimedia.as_ref()?.body_spool(content_length)
    }

    /// Externalizes every large inline `DV_MULTIMEDIA` in `body`, uploading the
    /// blobs, before the write that stores it takes a connection, and answers
    /// what the write tells of the images it names without bringing them.
    /// `held` is the object the write is a new version of, and `images` is one for
    /// all bodies of the write.
    ///
    /// # Errors
    /// [`ServiceError`] when an inline value is malformed, an upload fails or the
    /// body names a new image it may not ([`Self::judge_named`]); the write is then
    /// refused and nothing is committed.
    #[cfg(feature = "multimedia")]
    pub(crate) async fn externalize(
        &self,
        kind: Kind,
        held: Option<VoId>,
        body: &mut Value,
        images: &mut Images,
    ) -> Result<Vec<Notice>, ServiceError> {
        let Some(engine) = &self.multimedia else {
            return Ok(Vec::new());
        };
        let found = engine.survey(body).map_err(refused)?;
        if !found.inline {
            return self.judge_named(engine, (kind, held), &found, images).await;
        }
        self.offload(engine, kind, body, images).await?;
        // NOTE: our own design (#8712), a body may name an image it brings elsewhere, so the
        // object store is asked after the upload.
        self.judge_named(engine, (kind, held), &found, images).await
    }

    /// Uploads the large inline images of `body` and names them in it.
    ///
    /// # Errors
    /// As [`Self::externalize`], which judges the images a body names too.
    #[cfg(feature = "multimedia")]
    async fn offload(
        &self,
        engine: &Arc<ferroehr_ext::multimedia::MultimediaEngine>,
        kind: Kind,
        body: &mut Value,
        images: &mut Images,
    ) -> Result<(), ServiceError> {
        let owned = std::mem::take(body);
        let shared = Arc::clone(engine);
        let (owned, planned) = on_the_pool(move || {
            let mut owned = owned;
            let planned = shared.plan(&mut owned);
            (owned, planned)
        })
        .await?;
        *body = owned;
        self.upload(engine, kind, planned.map_err(refused)?, images)
            .await
    }

    /// The slim twin: without an object store of this server no view names an
    /// image in one.
    ///
    /// # Errors
    /// None: the signature is the multimedia twin's.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "signature parity with the multimedia twin, which awaits"
    )]
    async fn judge_attested(
        &self,
        _attested: (Kind, Option<VoId>),
        _attestations: &[AttestationInput],
        _images: &Images,
    ) -> Result<(), ServiceError> {
        Ok(())
    }

    /// The slim twin: externalization is compiled out, so a body is stored as
    /// it came.
    ///
    /// # Errors
    /// Infallible in this configuration.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "signature parity with the multimedia twin, which awaits"
    )]
    pub(crate) async fn externalize(
        &self,
        _kind: Kind,
        _held: Option<VoId>,
        _body: &mut Value,
        _images: &mut Images,
    ) -> Result<Vec<Notice>, ServiceError> {
        Ok(Vec::new())
    }

    /// [`Self::externalize`] over the content a change carries, with what it
    /// tells among the change's notices, and judges the images its attestations name;
    /// a delete carries no content.
    ///
    /// # Errors
    /// The [`Self::externalize`] failure.
    pub(crate) async fn externalize_change(
        &self,
        change: &mut Change,
        images: &mut Images,
    ) -> Result<(), ServiceError> {
        let kind = change.kind();
        let held = change.target_vo_id();
        let attestations = match change {
            Change::Create {
                body,
                notices,
                attestations,
                ..
            }
            | Change::Modify {
                body,
                notices,
                attestations,
                ..
            } => {
                notices.extend(self.externalize_body(kind, held, body, images).await?);
                attestations
            }
            Change::Delete { attestations, .. } => attestations,
        };
        self.judge_attested((kind, held), attestations, images)
            .await
    }

    /// Externalizes the bodies of the set `changes`, which goes into `ehr_id`, `None`
    /// for one of parties, and judges the images the attestations `attests` of stored
    /// versions name.
    ///
    /// # Errors
    /// The [`Self::externalize_change`] failure.
    pub(crate) async fn externalize_set(
        &self,
        ehr_id: Option<EhrId>,
        changes: &mut [(AuditInput, Change)],
        attests: &[PendingAttest],
    ) -> Result<(), ServiceError> {
        let mut images = Images::of(ehr_id);
        for (_, change) in changes {
            self.externalize_change(change, &mut images).await?;
        }
        for attest in attests {
            let (attested, views) = (
                (attest.kind, Some(attest.vo_id)),
                std::slice::from_ref(&attest.partial),
            );
            self.judge_attested(attested, views, &images).await?;
        }
        Ok(())
    }

    /// [`Self::externalize`] over a commit body: a typed COMPOSITION is
    /// offloaded in place, with no canonical value built.
    ///
    /// # Errors
    /// The offload's failure.
    pub(crate) async fn externalize_body(
        &self,
        kind: Kind,
        held: Option<VoId>,
        body: &mut Body,
        images: &mut Images,
    ) -> Result<Vec<Notice>, ServiceError> {
        match body {
            Body::Canonical(canonical) => self.externalize(kind, held, canonical, images).await,
            typed => self.externalize_typed(kind, held, typed, images).await,
        }
    }

    /// [`Self::externalize`] over a typed body, which is rewritten in place.
    ///
    /// # Errors
    /// As [`Self::externalize`].
    #[cfg(feature = "multimedia")]
    async fn externalize_typed(
        &self,
        kind: Kind,
        held: Option<VoId>,
        body: &mut Body,
        images: &mut Images,
    ) -> Result<Vec<Notice>, ServiceError> {
        let Some(engine) = &self.multimedia else {
            return Ok(Vec::new());
        };
        let Some(rm) = body.as_rm_mut() else {
            return Ok(Vec::new());
        };
        let found = engine.survey_typed(rm).map_err(refused)?;
        if !found.inline {
            return self.judge_named(engine, (kind, held), &found, images).await;
        }
        let owned = std::mem::replace(body, Body::Canonical(Value::Null));
        let shared = Arc::clone(engine);
        let (owned, planned) = on_the_pool(move || {
            let mut owned = owned;
            let planned = owned.as_rm_mut().map(|rm| shared.plan_typed(rm));
            (owned, planned)
        })
        .await?;
        *body = owned;
        if let Some(planned) = planned {
            self.upload(engine, kind, planned.map_err(refused)?, images)
                .await?;
        }
        self.judge_named(engine, (kind, held), &found, images).await
    }

    /// The pool of the domain that notes the blobs of `kind`.
    #[cfg(feature = "multimedia")]
    fn blob_pool(&self, kind: Kind) -> &sqlx::PgPool {
        if kind.is_demographic() {
            &self.demographic_pool
        } else {
            &self.pool
        }
    }

    /// Uploads the blobs `planned` names, which versions of `kind` will, puts them
    /// among those `images` brought, and lifts the note on each that an erasure had
    /// deleted (#8703).
    ///
    /// # Errors
    /// `503` while the deletion of one runs; [`ServiceError`] when an upload fails
    /// or the notes cannot be read.
    #[cfg(feature = "multimedia")]
    async fn upload(
        &self,
        engine: &ferroehr_ext::multimedia::MultimediaEngine,
        kind: Kind,
        planned: ferroehr_ext::multimedia::Planned,
        images: &mut Images,
    ) -> Result<(), ServiceError> {
        if planned.is_empty() {
            return Ok(());
        }
        let pool = self.blob_pool(kind);
        let uris: Vec<String> = planned
            .keys()
            .map(|key| engine.store().uri_for(&key))
            .collect();
        let noted = blob_ref::noted(pool, &uris).await?;
        named::refuse_deleting(&noted)?;
        // NOTE: our own design (#5774), an upload waits on the blob store, so the request gives
        // back the connections it keeps.
        crate::db::acquire::awaiting(engine.write(planned))
            .await
            .map_err(|e| ServiceError::internal("externalize multimedia", e))?;
        images.brought.extend(uris);
        let ended: Vec<uuid::Uuid> = noted.into_iter().map(|note| note.id).collect();
        Ok(blob_ref::settle(pool, Outcome::Kept, &ended).await?)
    }

    /// The slim twin: externalization is compiled out.
    ///
    /// # Errors
    /// Infallible in this configuration.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "signature parity with the multimedia twin, which awaits"
    )]
    async fn externalize_typed(
        &self,
        _kind: Kind,
        _held: Option<VoId>,
        _body: &mut Body,
        _images: &mut Images,
    ) -> Result<Vec<Notice>, ServiceError> {
        Ok(Vec::new())
    }
}

/// The refusal of a body whose media do not externalize: `422` for `data` beside
/// the URI of another image, else a fault.
#[cfg(feature = "multimedia")]
fn refused(error: ferroehr_ext::multimedia::MultimediaError) -> ServiceError {
    match error {
        ferroehr_ext::multimedia::MultimediaError::OtherImage { .. } => {
            ServiceError::content_invalid(
                Violation::new(
                    "holds `data` beside a `uri` that names another image; send the image as \
                     `data` without `uri`",
                )
                .with_path("DV_MULTIMEDIA.uri"),
            )
        }
        other => ServiceError::internal("externalize multimedia", other),
    }
}

/// Runs `plan`, the offload's digest of every blob it externalizes, on the
/// bounded CPU pool, with the request's connections given back first: the
/// digest reads every byte, which holds a thread for tens of milliseconds at
/// 32 MiB, and neither it nor the requests beside it need a connection held
/// through it (#7225). Our own design.
///
/// # Errors
/// [`ServiceError`] when the runtime shuts down first.
#[cfg(feature = "multimedia")]
async fn on_the_pool<T: Send + 'static>(
    plan: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ServiceError> {
    crate::db::acquire::release_held();
    crate::cpu_pool::run(plan)
        .await
        .map_err(|e| ServiceError::internal("plan the multimedia offload", e))
}

/// Says of each image of `lost`, which a read asked for, that `store` does not hold it:
/// a line in the log and the counter.
#[cfg(feature = "multimedia")]
fn tell_lost(
    store: &ferroehr_ext::multimedia::blob::BlobStore,
    lost: &[ferroehr_ext::multimedia::blob::BlobKey],
) {
    for key in lost {
        tracing::warn!(
            uri = %store.uri_for(key),
            "the object store does not hold an image a stored document names, so the document \
             was served without it; when every image is missing, look at the bucket this server \
             is configured with"
        );
        crate::telemetry::metrics::metrics()
            .multimedia_images_lost
            .add(1, &[]);
    }
}

impl FerroEhrService {
    /// Re-inline externalized multimedia content into a canonical body before
    /// it is served (the S3/object-store externalization extension — no
    /// openEHR spec governs storage movement; the served canonical form is
    /// unchanged). With no engine configured the stored form is served
    /// unchanged.
    ///
    /// An image the object store has lost stays as it is stored and is counted, so
    /// it never takes the rest of the document with it (#8826).
    ///
    /// # Errors
    /// [`ServiceError`] when the object store does not say whether it holds an
    /// image, or gives other bytes than the image's digest names.
    #[cfg(feature = "multimedia")]
    pub async fn expand_multimedia(&self, body: Value) -> Result<Expanded, ServiceError> {
        let Some(engine) = &self.multimedia else {
            // With no store reachable, serving the stored form is correct only
            // when there is nothing to expand: answering 200 with a compact
            // reference would silently withhold clinical content this server
            // externalized.
            if ferroehr_ext::multimedia::references_external_blob(&body) {
                return Err(ServiceError::exception(
                    "expand a multimedia reference: this record references externalized \
                     multimedia but no object store is configured, so the content cannot be \
                     re-inlined (configure the backend's url, or re-enable multimedia, to \
                     serve it)",
                ));
            }
            return Ok(Expanded { body, missing: 0 });
        };
        let mut body = body;
        let lost = engine
            .expand(&mut body)
            .await
            .map_err(|e| ServiceError::internal("expand a multimedia reference", e))?;
        tell_lost(engine.store(), &lost);
        Ok(Expanded {
            body,
            missing: lost.len(),
        })
    }

    /// [`Self::expand_multimedia`] of the content of `version`, a `VERSION`: its
    /// `data`, or that of the version it wraps when it is imported. What the commit
    /// says of itself, its audit and its attestations, is served as it is stored.
    ///
    /// # Errors
    /// As [`Self::expand_multimedia`].
    pub async fn expand_version(&self, mut version: Value) -> Result<Expanded, ServiceError> {
        let place = if version.get("data").is_some() {
            "/data"
        } else {
            "/item/data"
        };
        let mut missing = 0;
        if let Some(content) = version.pointer_mut(place) {
            let expanded = self.expand_multimedia(std::mem::take(content)).await?;
            *content = expanded.body;
            missing = expanded.missing;
        }
        Ok(Expanded {
            body: version,
            missing,
        })
    }

    /// Serves the stored canonical form unchanged: externalization is compiled
    /// out of this build, so nothing was ever moved out of a body.
    ///
    /// # Errors
    /// Infallible in this configuration; the `Result` mirrors the multimedia
    /// twin so callers are configuration-independent.
    ///
    /// The `async` is the twin's signature, not this body's need: the one
    /// caller lives in `ferroehr-rest` and awaits this method however the
    /// binary was built.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "signature parity with the multimedia twin, which awaits"
    )]
    pub async fn expand_multimedia(&self, body: Value) -> Result<Expanded, ServiceError> {
        Ok(Expanded { body, missing: 0 })
    }
}

/// The detached loop behind [`FerroEhrService::spawn_collected_blobs`].
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the \
              runtime drops it, and `-> !` cannot be spawned on stable"
)]
async fn collected_blobs(service: Arc<FerroEhrService>, every: Duration) {
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        if let Err(error) = service.expire_collected_blobs().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "removing the notes on deleted images failed; retried next tick"
            );
        }
        #[cfg(feature = "multimedia")]
        if let Err(error) = service.finish_collections().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "images of erased records are still in the object store; retried next tick"
            );
        }
    }
}

#[cfg(test)]
#[cfg(feature = "multimedia")]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use ferroehr_ext::multimedia::MultimediaEngine;
    use ferroehr_ext::multimedia::blob::BlobStore;

    use super::on_the_pool;
    use crate::cpu_pool::probe::{ereferral_with_blob, small_delay_beside};
    use crate::versioning::body::Body;

    /// The engine over an in-memory store, with the server's default threshold.
    fn engine() -> Arc<MultimediaEngine> {
        Arc::new(MultimediaEngine::from_parts(
            BlobStore::in_memory("media"),
            256 * 1024,
        ))
    }

    /// A commit body carrying one 32 MiB `DV_MULTIMEDIA` inline, or the
    /// fixture's decode failure.
    fn large_body() -> Result<Body, openehr_its::json::JsonParseError> {
        openehr_its::json::from_canonical_json(&ereferral_with_blob(32 * 1024 * 1024))
            .map(|composition| Body::Composition(Box::new(composition)))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_offload_plan_of_a_32_mib_blob_leaves_the_worker_to_small_requests() {
        let (engine, body) = (engine(), large_body().expect("the fixture should decode"));
        let (delay, took) = small_delay_beside(async move {
            let (_body, planned) = on_the_pool(move || {
                let mut body = body;
                let planned = body.as_rm_mut().map(|rm| engine.plan_typed(rm));
                (body, planned)
            })
            .await
            .expect("the pool should answer");
            let planned = planned
                .expect("a COMPOSITION is typed")
                .expect("the plan should hold");
            assert_eq!(planned.len(), 1, "the one blob is planned");
        })
        .await
        .expect("the probe should finish");
        assert!(
            took >= Duration::from_millis(10),
            "the plan ran for {took:?}"
        );
        assert!(
            delay * 4 < took,
            "a small request waited {delay:?} while the plan ran for {took:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_expansion_of_a_32_mib_blob_yields_to_small_requests() {
        let engine = engine();
        let mut stored: serde_json::Value =
            serde_json::from_str(&ereferral_with_blob(32 * 1024 * 1024))
                .expect("the fixture is JSON");
        engine
            .offload(&mut stored)
            .await
            .expect("the blob should go to the store");
        let (delay, took) = small_delay_beside(async move {
            let mut read = stored;
            engine
                .expand(&mut read)
                .await
                .expect("the blob should come back");
            let data = read
                .pointer("/content/3/items/0/data/events/0/data/items/5/value/data")
                .and_then(serde_json::Value::as_str)
                .map_or(0, str::len);
            assert!(data > 32 * 1024 * 1024, "the blob is inline again");
        })
        .await
        .expect("the probe should finish");
        assert!(
            took >= Duration::from_millis(10),
            "the expansion ran for {took:?}"
        );
        assert!(
            delay * 4 < took,
            "a small request waited {delay:?} while the expansion ran for {took:?}"
        );
    }

    /// The bytes one commit of a 32 MiB `DV_MULTIMEDIA` allocates at most, from
    /// its body's first frame to its blob in the store: the body read through
    /// `spooled` frame by frame, or else whole.
    fn commit_peak(spooled: bool) -> (usize, usize) {
        // One thread runs the whole commit, so the counter, which counts the
        // allocations of its own thread, sees all of it.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let engine = engine();
        let sent = ereferral_with_blob(32 * 1024 * 1024);
        let length = u64::try_from(sent.len()).expect("the length fits");
        let commit = allocation_counter::measure(|| {
            let (body, guard) = if spooled {
                let mut spool = engine.body_spool(Some(length)).expect("offload is on");
                for frame in sent.as_bytes().chunks(16 * 1024) {
                    spool.feed(frame);
                }
                let (body, guard) = spool.finish();
                (body, Some(guard))
            } else {
                (bytes::Bytes::copy_from_slice(sent.as_bytes()), None)
            };
            let text = std::str::from_utf8(&body).expect("the body is UTF-8");
            let mut composition = Body::Composition(Box::new(
                openehr_its::json::from_canonical_json(text).expect("the body should decode"),
            ));
            drop(body);
            let planned = composition
                .as_rm_mut()
                .map(|rm| engine.plan_typed(rm))
                .expect("a COMPOSITION is typed")
                .expect("the plan should hold");
            runtime
                .block_on(engine.write(planned))
                .expect("the blob should go to the store");
            drop((guard, composition));
        });
        let peak = usize::try_from(commit.bytes_max).expect("the peak fits");
        let stored = usize::try_from(commit.bytes_current).expect("the store holds the blob");
        (peak, stored)
    }

    #[test]
    fn a_streamed_commit_of_a_32_mib_blob_holds_it_once() {
        let blob = 32 * 1024 * 1024_usize;
        let (peak, stored) = commit_peak(true);
        let (whole, _) = commit_peak(false);
        // The in-memory store keeps what it was given; a real store holds none
        // of it once the upload returns.
        let held = peak.saturating_sub(stored);
        assert!(
            held * 2 < blob && peak * 4 < blob * 5,
            "the streamed commit peaked at {peak} bytes ({held} beside the {stored} stored) \
             for a {blob}-byte blob; read whole, {whole}"
        );
    }

    #[test]
    fn a_body_in_one_frame_is_spooled_in_one_pass() {
        let engine = engine();
        let sent = ereferral_with_blob(8 * 1024 * 1024);
        let length = u64::try_from(sent.len()).expect("the length fits");
        let read = allocation_counter::measure(|| {
            let mut spool = engine.body_spool(Some(length)).expect("offload is on");
            spool.feed(sent.as_bytes());
            drop(spool.finish());
        });
        let allocated = usize::try_from(read.bytes_total).expect("the total fits");
        assert!(
            allocated < 3 * sent.len(),
            "spooling a {}-byte body sent as one frame allocated {allocated} bytes",
            sent.len()
        );
    }

    #[test]
    fn expanding_a_32_mib_blob_holds_its_text_once() {
        // One thread runs the whole expansion, so the counter, which counts the
        // allocations of its own thread, sees all of it.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let engine = engine();
        let raw: Vec<u8> = (0..32 * 1024 * 1024_u32)
            .map(|i| i.to_le_bytes()[0] ^ 0x5a)
            .collect();
        let key = ferroehr_ext::multimedia::blob::BlobKey::of(&raw);
        let size = u64::try_from(raw.len()).expect("the length fits");
        runtime
            .block_on(engine.store().write_if_absent(
                &key,
                size,
                std::iter::once(Ok(bytes::Bytes::from(raw))),
            ))
            .expect("the blob should go to the store");
        let mut stored = serde_json::json!({
            "_type": "COMPOSITION",
            "content": [{ "_type": "ELEMENT", "value": {
                "_type": "DV_MULTIMEDIA",
                "uri": { "_type": "DV_URI", "value": engine.store().uri_for(&key) },
                "size": size
            }}]
        });
        let expansion = allocation_counter::measure(|| {
            runtime
                .block_on(engine.expand(&mut stored))
                .expect("the blob should come back");
        });
        let held = usize::try_from(expansion.bytes_current).expect("the expansion holds its text");
        let above = usize::try_from(expansion.bytes_max).expect("the peak fits");
        let text = (32 * 1024 * 1024_usize).div_ceil(3) * 4;
        assert!(
            held * 16 < text * 17 && above * 2 < text * 3,
            "the expansion holds {held} bytes, at most {above} at once, for {text} bytes of base64 text"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_same_plan_on_the_worker_holds_small_requests_for_its_whole_length() {
        // The control: planned on the worker, the digest holds the one worker.
        let (engine, mut body) = (engine(), large_body().expect("the fixture should decode"));
        let (delay, took) = small_delay_beside(async move {
            tokio::task::yield_now().await;
            let planned = body.as_rm_mut().map(|rm| engine.plan_typed(rm));
            assert!(planned.is_some_and(|p| p.is_ok_and(|p| p.len() == 1)));
        })
        .await
        .expect("the probe should finish");
        assert!(
            delay * 2 > took,
            "the inline plan should have held the worker: a small request waited {delay:?} of {took:?}"
        );
    }
}
