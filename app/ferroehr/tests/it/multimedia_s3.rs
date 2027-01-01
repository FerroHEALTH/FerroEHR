// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end tests for `DV_MULTIMEDIA` externalization against a real
//! S3 backend — a `SeaweedFS` S3 gateway in a testcontainer — plus a real
//! `PostgreSQL` 18.
//!
//! Spec basis: RM 1.2.0 `DV_MULTIMEDIA`
//! (`docs/specs/openehr/RM/docs/UML/classes/org.openehr.rm.data_types.dv_multimedia.adoc`):
//! `uri`/`data` are alternatives under `is_inline or is_external`; an
//! externalized value carries `integrity_check` + `integrity_check_algorithm`
//! (openEHR `Integrity check algorithms` code set, code `SHA-256`) and the
//! mandatory unencoded `size`. Server-side blob storage is spec-silent — this
//! is our design, and these tests are its acceptance instrument.

use ferroehr::service::ehr::object::EhrObject;
use ferroehr::service::version_update::WriteRequest;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use testcontainers::core::IntoContainerPort;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};
use uuid::Uuid;

use crate::erasure_beside_commit::COMMIT_OF_AN_EHR;
use crate::whole_repository::WholeRepository as _;
use bytes::Bytes;
use ferroehr::extensions::multimedia::config::{MultimediaConfig, S3Config};
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::types::ExportSpec;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::MultimediaError;
use ferroehr_ext::multimedia::blob::backend::{BackendSettings, S3Settings};
use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore, BlobStoreParams, Limits};

const BUCKET: &str = "openehr-multimedia";
/// `SeaweedFS`, by release tag and index digest, from the mirror of Docker Hub.
const SEAWEED_IMAGE: &str = "mirror.gcr.io/chrislusf/seaweedfs";
const SEAWEED_TAG: &str =
    "4.40@sha256:52194fba4fecd0083c842158b3a902ba6e04a63619b2b0efcd08007bdb6a4602";
/// S3-gateway port `SeaweedFS` listens on.
const S3_PORT: u16 = 8333;

// ── containers ───────────────────────────────────────────────────────────────

struct Seaweed {
    _container: ContainerAsync<GenericImage>,
    endpoint: String,
}

impl Seaweed {
    async fn start() -> Self {
        // `weed server -s3` brings up master+volume+filer+S3. testcontainers'
        // `http` wait is feature-gated, so readiness is gated by the
        // bucket-create retry loop below (it polls until the S3 gateway answers)
        // rather than a WaitFor.
        let container = GenericImage::new(SEAWEED_IMAGE, SEAWEED_TAG)
            .with_exposed_port(S3_PORT.tcp())
            .with_cmd(["server", "-s3", "-dir=/data"])
            .with_startup_timeout(Duration::from_secs(90))
            .start()
            .await
            .expect("start seaweedfs (is Docker running?)");
        let host = container.get_host().await.expect("host").to_string();
        let port = container
            .get_host_port_ipv4(S3_PORT)
            .await
            .expect("mapped s3 port");
        let endpoint = format!("http://{host}:{port}");
        // The gateway is up but the filer may need a moment; create the bucket
        // with a short retry (S3 CreateBucket = PUT /<bucket>).
        create_bucket(&endpoint, BUCKET).await;
        // CreateBucket succeeding proves only FILER metadata readiness —
        // object writes additionally need a VOLUME server registered with the
        // master, which lags behind on a loaded host ("no writable volumes").
        // That gap was the #541 flake: the first offload write of the test
        // proper failed the commit, and the nextest retry masked it. Gate on
        // the capability the tests actually use: a probe object round-trip.
        probe_object_write(&endpoint, BUCKET).await;
        Self {
            _container: container,
            endpoint,
        }
    }

    fn config(&self) -> MultimediaConfig {
        MultimediaConfig {
            enabled: true,
            threshold: ferrohealth_config::units::ByteSize::from_bytes(256),
            s3: S3Config {
                url: Some(ferrohealth_secret::secret_url::SecretUrl::new(
                    self.endpoint.clone(),
                )),
                bucket: BUCKET.to_owned(),
                region: "us-east-1".to_owned(),
                access_key_id: None,
                secret_access_key: None,
                secret_access_key_file: None,
            },
            ..MultimediaConfig::default()
        }
    }

    fn engine(&self) -> Arc<MultimediaEngine> {
        Arc::new(
            ferroehr::extensions::multimedia::engine_from_config(&self.config())
                .expect("build engine")
                .expect("engine enabled"),
        )
    }
}

/// Create the bucket via an anonymous S3 `CreateBucket` (PUT /<bucket>), retrying
/// briefly while the filer finishes coming up.
async fn create_bucket(endpoint: &str, bucket: &str) {
    let client = reqwest::Client::new();
    let url = format!("{endpoint}/{bucket}");
    for attempt in 0..90 {
        match client.put(&url).send().await {
            Ok(resp)
                if resp.status().is_success() || resp.status() == reqwest::StatusCode::CONFLICT =>
            {
                return;
            }
            _ => tokio::time::sleep(Duration::from_millis(500)).await,
        }
        assert!(attempt < 89, "seaweedfs bucket creation never succeeded");
    }
}

/// Gate on OBJECT-write readiness: PUT a probe object until the write (and its
/// read-back) succeeds, then delete it. Bucket creation alone only proves the
/// filer is up; the first object write needs a volume server registered with
/// the master, which arrives later under host contention (#541).
async fn probe_object_write(endpoint: &str, bucket: &str) {
    let client = reqwest::Client::new();
    let url = format!("{endpoint}/{bucket}/.readiness-probe");
    for attempt in 0..90 {
        let wrote = matches!(
            client.put(&url).body("probe").send().await,
            Ok(resp) if resp.status().is_success()
        );
        if wrote
            && matches!(
                client.get(&url).send().await,
                Ok(resp) if resp.status().is_success()
            )
        {
            let _deleted = client.delete(&url).send().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(attempt < 89, "seaweedfs object writes never became ready");
    }
}

// ── fixtures ───────────────────────────────────────────────────────────────

/// A canonical `DV_MULTIMEDIA` node with `n` bytes of inline data.
pub(crate) fn multimedia(n: usize) -> Value {
    let payload = vec![0x42u8; n];
    json!({
        "_type": "DV_MULTIMEDIA",
        "media_type": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_media-types" },
            "code_string": "application/octet-stream"
        },
        "size": n,
        "data": base64::engine::general_purpose::STANDARD.encode(&payload),
    })
}

/// A demographic `PERSON` carrying `media` as the value of an identity ELEMENT.
fn person_with_media(name: &str, media: &Value) -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": name },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "legal name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0002",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0003",
                    "name": { "_type": "DV_TEXT", "value": "portrait" },
                    "value": media.clone()
                }]
            }
        }]
    })
}

/// Create a PERSON and return its bare versioned-object id.
async fn make_person_with_media(svc: &FerroEhrService, name: &str, media: &Value) -> String {
    let created = svc
        .party_create(
            PartyKind::Person,
            WriteRequest::new(
                openehr_its::json::from_canonical_value(&person_with_media(name, media))
                    .expect("the PERSON decodes"),
            ),
        )
        .await
        .expect("create person");
    created
        .body
        .pointer("/uid/value")
        .and_then(Value::as_str)
        .expect("uid")
        .split("::")
        .next()
        .expect("vo uuid")
        .to_owned()
}

/// The blob key referenced by a stored PERSON's identity ELEMENT.
fn party_blob_key(person: &Value) -> BlobKey {
    let uri = person
        .pointer("/identities/0/details/items/0/value/uri/value")
        .and_then(Value::as_str)
        .expect("the externalized media carries a uri");
    uri.rsplit('/')
        .next()
        .expect("hex")
        .parse()
        .expect("a blob key")
}

/// A valid `EHR_STATUS` carrying `media` inside `other_details` (an ELEMENT value).
#[expect(
    clippy::needless_pass_by_value,
    reason = "the helper takes an owned Value so call sites can pass a json! \
              literal directly"
)]
pub(crate) fn status_with_media(media: Value) -> openehr_rm::prelude::EhrStatus {
    openehr_its::json::from_canonical_value(&status_with_media_value(&media))
        .expect("the fixture EHR_STATUS decodes")
}

/// The same fixture as its canonical JSON (what a client would post).
fn status_with_media_value(media: &Value) -> Value {
    json!({
        "_type": "EHR_STATUS",
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        // Roots carry ARCHETYPED (LOCATABLE.Archetyped_valid).
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "subject": { "_type": "PARTY_SELF" },
        "is_queryable": true,
        "is_modifiable": true,
        "other_details": {
            "_type": "ITEM_TREE",
            "name": { "_type": "DV_TEXT", "value": "tree" },
            "archetype_node_id": "at0001",
            "items": [ {
                "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": "media" },
                "archetype_node_id": "at0002",
                "value": media
            } ]
        }
    })
}

/// The `DV_MULTIMEDIA` node inside an `EHR_STATUS`'s `other_details`.
fn media_node(status: &Value) -> &Value {
    status
        .pointer("/other_details/items/0/value")
        .expect("multimedia node in other_details")
}

/// The blob key referenced by an externalized `DV_MULTIMEDIA` node.
fn blob_key(status: &Value) -> BlobKey {
    let uri = media_node(status)
        .pointer("/uri/value")
        .and_then(Value::as_str)
        .expect("uri.value");
    uri.rsplit('/')
        .next()
        .expect("hex")
        .parse()
        .expect("a blob key")
}

/// The bytes the store holds under `key`, read through the verified stream.
async fn stored_bytes(store: &BlobStore, key: &BlobKey) -> Vec<u8> {
    let mut out = Vec::new();
    store
        .read_verified(key, |chunk| {
            out.extend_from_slice(chunk);
            Ok::<(), MultimediaError>(())
        })
        .await
        .expect("stored bytes");
    out
}

// ── tests ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn blob_store_round_trips_against_seaweedfs() {
    let sw = Seaweed::start().await;
    let store = s3_store(&sw, Limits::default());
    let k1 = BlobKey::of(b"hello");

    assert!(!store.exists(&k1).await.unwrap());
    store
        .write_if_absent(&k1, 5, [Ok(Bytes::from_static(b"hello"))])
        .await
        .unwrap();
    assert!(store.exists(&k1).await.unwrap());
    assert_eq!(stored_bytes(&store, &k1).await, b"hello");
    // write_if_absent on an existing key is a no-op (content-addressed dedup).
    store
        .write_if_absent(&k1, 5, [Ok(Bytes::from_static(b"hello"))])
        .await
        .unwrap();
    store.delete(&k1).await.unwrap();
    assert!(!store.exists(&k1).await.unwrap());
    // delete of an absent key is idempotent.
    store.delete(&k1).await.unwrap();
}

/// A blob over the part size goes up as a multipart upload with its parts sent
/// concurrently, and comes back through ranged reads byte for byte; one whose
/// bytes do not hash to its key leaves nothing behind.
#[tokio::test]
async fn a_blob_over_the_part_size_round_trips_as_a_multipart_upload() {
    let sw = Seaweed::start().await;
    let part = 5 * 1024 * 1024;
    let store = s3_store(
        &sw,
        Limits {
            part_size: part,
            part_concurrency: 3,
            ..Limits::default()
        },
    );
    let blob: Vec<u8> = (0..(2 * part + 12_345))
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let key = BlobKey::of(&blob);
    let size = u64::try_from(blob.len()).unwrap();
    let chunks = blob
        .chunks(64 * 1024)
        .map(|c| Ok(Bytes::copy_from_slice(c)));
    store
        .write_if_absent(&key, size, chunks)
        .await
        .expect("multipart write");
    assert_eq!(stored_bytes(&store, &key).await, blob);

    let wrong = BlobKey::of(b"not these bytes");
    let refused = store
        .write_if_absent(
            &wrong,
            size,
            blob.chunks(64 * 1024)
                .map(|c| Ok(Bytes::copy_from_slice(c))),
        )
        .await
        .expect_err("bytes that do not hash to the key are refused");
    assert!(
        matches!(refused, MultimediaError::Integrity { .. }),
        "{refused:?}"
    );
    assert!(
        !store.exists(&wrong).await.unwrap(),
        "the aborted upload left no object"
    );
}

/// The S3 store the platform would build for `sw`, with `limits`.
fn s3_store(sw: &Seaweed, limits: Limits) -> BlobStore {
    BlobStore::from_params(BlobStoreParams {
        backend: BackendSettings::S3(S3Settings {
            endpoint: sw.config().s3.endpoint_url().expect("endpoint"),
            bucket: BUCKET.to_owned(),
            region: "us-east-1".to_owned(),
            access_key_id: None,
            secret_access_key: None,
            allow_http: true,
        }),
        limits,
    })
    .expect("store")
}

#[tokio::test]
async fn commit_offloads_large_multimedia_and_expands() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_multimedia(sw.engine());

    // Commit an EHR whose EHR_STATUS carries a >threshold inline multimedia.
    let ehr =
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))))
            .await
            .map(|(id, _)| id)
            .expect("create ehr");

    // The stored/served form is externalized: data gone, uri + integrity + size
    // present (RM invariants honoured), and the blob exists in the store.
    let stored = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read status");
    let node = media_node(&stored);
    assert!(node.get("data").is_none(), "inline data must be gone");
    assert_eq!(
        node.pointer("/uri/value").unwrap(),
        &json!(format!("s3://{BUCKET}/{}", blob_key(&stored)))
    );
    assert!(node.get("integrity_check").unwrap().is_string());
    assert_eq!(
        node.pointer("/integrity_check_algorithm/code_string")
            .unwrap(),
        "SHA-256"
    );
    assert_eq!(
        node.pointer("/integrity_check_algorithm/terminology_id/value")
            .unwrap(),
        "openehr_integrity_check_algorithms"
    );
    assert_eq!(node.get("size").unwrap(), &json!(1000));

    let key = blob_key(&stored);
    assert!(
        sw.engine().store().exists(&key).await.unwrap(),
        "blob must exist in the store"
    );

    // expand_multimedia re-inlines the verified bytes.
    let expanded = svc
        .expand_multimedia(stored.clone())
        .await
        .expect("expand")
        .body;
    let enode = media_node(&expanded);
    let data = enode
        .get("data")
        .and_then(Value::as_str)
        .expect("inline data");
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap(),
        vec![0x42u8; 1000]
    );

    // Without the flag the default read keeps the externalized form untouched.
    let unexpanded = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read again");
    assert!(media_node(&unexpanded).get("data").is_none());
}

#[tokio::test]
async fn small_multimedia_stays_inline() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_multimedia(sw.engine());

    let media = multimedia(100); // below the 256-byte threshold
    let inline_data = media.get("data").cloned();
    let ehr = Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(media)))))
        .await
        .map(|(id, _)| id)
        .expect("create ehr");
    let stored = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read status");
    let node = media_node(&stored);
    assert_eq!(
        node.get("data").cloned(),
        inline_data,
        "below-threshold media must stay inline byte-identical"
    );
    assert!(
        node.get("uri").is_none(),
        "no externalization for small media"
    );
}

#[tokio::test]
async fn corrupted_blob_fails_integrity_on_expand() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_multimedia(sw.engine());

    let ehr =
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))))
            .await
            .map(|(id, _)| id)
            .expect("create ehr");
    let stored = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read");
    let key = blob_key(&stored);

    // Tamper with the stored bytes directly (overwrite the object at its key).
    // SeaweedFS with no credentials accepts an anonymous S3 `PutObject`.
    let overwrite = reqwest::Client::new()
        .put(format!("{}/{BUCKET}/{key}", sw.endpoint))
        .body("tampered bytes")
        .send()
        .await
        .expect("overwrite");
    assert!(overwrite.status().is_success(), "{}", overwrite.status());

    // Expansion recomputes the SHA-256, detects the mismatch, and errors (500),
    // never serving corrupted data.
    let err = svc.expand_multimedia(stored).await.expect_err("must fail");
    assert!(
        matches!(err, ferroehr::error::ServiceError::Internal(_)),
        "integrity failure maps to a server fault (500)"
    );
}

/// A bucket that is not there answers for an image as for a lost one, and the read
/// refuses: nobody knows then whether the image is there.
#[tokio::test]
async fn a_missing_bucket_refuses_the_expanded_read() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_multimedia(sw.engine());
    let ehr =
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))))
            .await
            .map(|(id, _)| id)
            .expect("create ehr");
    let stored = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read");
    let key = blob_key(&stored);
    sw.engine().store().delete(&key).await.expect("the image");
    let lost = svc
        .expand_multimedia(stored.clone())
        .await
        .expect("a lost image refuses no read");
    assert_eq!((lost.missing, &lost.body), (1, &stored));

    let removed = reqwest::Client::new()
        .delete(format!("{}/{BUCKET}", sw.endpoint))
        .send()
        .await
        .expect("the bucket");
    assert!(removed.status().is_success(), "{}", removed.status());
    let err = svc.expand_multimedia(stored).await.expect_err("must fail");
    assert!(
        matches!(err, ferroehr::error::ServiceError::Internal(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn gc_removes_unreferenced_but_keeps_shared_blobs() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_multimedia(sw.engine());

    // Two EHRs carrying the *same* bytes → the same content-addressed blob.
    let ehr1 =
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))))
            .await
            .map(|(id, _)| id)
            .expect("ehr1");
    let ehr2 =
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))))
            .await
            .map(|(id, _)| id)
            .expect("ehr2");
    let s1 = svc
        .ehr_object(ehr1, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("s1");
    let s2 = svc
        .ehr_object(ehr2, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("s2");
    let key = blob_key(&s1);
    assert_eq!(key, blob_key(&s2), "identical media dedups to one blob");
    assert!(sw.engine().store().exists(&key).await.unwrap());

    // Deleting ehr1 leaves the blob (still referenced by ehr2).
    svc.admin_ehr_delete(ehr1).await.expect("delete ehr1");
    assert!(
        sw.engine().store().exists(&key).await.unwrap(),
        "a shared blob must survive while another EHR references it"
    );

    // Deleting ehr2 removes the last reference → the blob is GC'd.
    svc.admin_ehr_delete(ehr2).await.expect("delete ehr2");
    assert!(
        !sw.engine().store().exists(&key).await.unwrap(),
        "an unreferenced blob must be GC'd on physical delete"
    );
}

/// The blob of a commit under way when the erasure begins goes with the EHR.
#[tokio::test]
async fn a_blob_committed_beside_the_erasure_is_collected() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_multimedia(sw.engine());
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let first: String = sqlx::query_scalar(
        "SELECT vo_id::text || '::' || creating_system_id || '::' || trunk_version \
         FROM clinical.version WHERE ehr_id = $1 AND kind = 'EHR_STATUS'",
    )
    .bind(ehr)
    .fetch_one(&pool)
    .await
    .expect("its status");
    let photo = status_with_media_value(&multimedia(1300));
    let commit =
        Box::pin(svc.replace_ehr_status(ehr, crate::fixtures::uv(&photo, "251", Some(&first))));
    let (committed, erased) = crate::erasure_beside_commit::beside(
        &pool,
        COMMIT_OF_AN_EHR,
        commit,
        svc.admin_ehr_delete(ehr),
    )
    .await;
    committed.expect("committed before the erasure");
    erased.expect("erased");
    let left = sw.engine().store().content_listing().await;
    let left = left.expect("the listing");
    assert!(left.is_empty(), "{} left in the object store", left.len());
}

/// Whether a session comes to wait for a lock of `kind` before a minute is over.
pub(crate) async fn waits(pool: &sqlx::PgPool, kind: &str) -> bool {
    for _ in 0..1_200 {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pg_locks l JOIN pg_stat_activity a USING (pid) \
             WHERE a.datname = current_database() AND NOT l.granted AND l.locktype = $1)",
        )
        .bind(kind)
        .fetch_one(pool)
        .await
        .expect("the locks");
        if waiting {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// What deletes the image a commit under way has found in the object store.
#[derive(Clone, Copy)]
enum Deleter {
    /// The erasure of the EHR that has it.
    Ehr,
    /// The physical deletion of the PERSON that has it.
    Party,
    /// The sweep, which finds it named by nobody.
    Sweep,
}

/// A photo that is in the object store already: the commit for another patient uploads
/// nothing, `deleter` ends before that commit does, and the commit is refused with
/// nothing stored. Sent again it is stored, with its photo.
async fn a_photo_deleted_beside_a_commit(deleter: Deleter) {
    use ferroehr::extensions::multimedia::sweep::Sweep;

    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let pool = db.pool();
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools).with_multimedia(sw.engine());
    let photo = multimedia(1400);
    let key = BlobKey::of(&[0x42u8; 1400]);
    let owner = match deleter {
        Deleter::Ehr => {
            let status = Some(status_with_media(photo.clone()));
            let made = Box::pin(svc.create_ehr_meta(WriteRequest::new(status))).await;
            made.expect("an EHR with the photo").0.0
        }
        Deleter::Party => {
            let made = make_person_with_media(&svc, "Owner", &photo).await;
            Uuid::parse_str(&made).expect("its id")
        }
        Deleter::Sweep => {
            let bytes = [Ok(Bytes::from(vec![0x42u8; 1400]))];
            let store = sw.engine().store().clone();
            let written = store.write_if_absent(&key, 1400, bytes).await;
            written.expect("a photo nobody names");
            Uuid::nil()
        }
    };
    let other = crate::fixtures::create_ehr(&svc).await;
    let status = status_with_media_value(&photo);
    let first: String = sqlx::query_scalar(
        "SELECT vo_id::text || '::' || creating_system_id || '::' || trunk_version \
         FROM clinical.version WHERE ehr_id = $1 AND kind = 'EHR_STATUS'",
    )
    .bind(other)
    .fetch_one(&pool)
    .await
    .expect("its status");
    let send = || {
        Box::pin(svc.replace_ehr_status(other, crate::fixtures::uv(&status, "251", Some(&first))))
    };

    // The commit is past its upload and stands at the row of its EHR.
    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let mut held = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    sqlx::query("SELECT 1 FROM clinical.ehr WHERE id = $1 FOR UPDATE")
        .bind(other)
        .execute(&mut *held)
        .await
        .expect("the hold");
    let deletion = async {
        assert!(waits(&pool, "transactionid").await, "the commit is held");
        match deleter {
            Deleter::Ehr => {
                let done = svc.admin_ehr_delete(ferroehr::ids::EhrId(owner)).await;
                done.expect("erased");
            }
            Deleter::Party => {
                let done = svc.physical_party_delete(VoId(owner)).await;
                done.expect("deleted");
            }
            Deleter::Sweep => {
                let sweep = Sweep::new(sw.engine().store().clone(), &pools, Duration::ZERO);
                let swept = sweep.run().await.expect("the sweep").deleted;
                assert_eq!(swept, 1, "nobody names the photo");
            }
        }
        let there = sw.engine().store().exists(&key).await;
        assert!(!there.expect("the store"), "nobody names it, so it goes");
        held.rollback().await.expect("released");
    };
    let (refused, ()) = tokio::join!(send(), deletion);
    // As the REST layer answers it: 503 with a Retry-After.
    let refused = refused
        .expect_err("a commit whose photo is gone is refused")
        .classified();
    let ferroehr::error::ServiceError::Overloaded(said) = &refused else {
        panic!("it is to be sent again: {refused:?}");
    };
    assert!(said.message.contains("send the request again"), "{said:?}");

    send().await.expect("sent again it is stored");
    let stored = svc.ehr_object(other, EhrObject::Status, None).await;
    let body = stored.map(|r| r.body).expect("the status");
    assert_eq!(blob_key(&body), key, "the version names the photo");
    let bytes = stored_bytes(sw.engine().store(), &key).await;
    assert_eq!(1400, bytes.len(), "the photo is there");
}

#[tokio::test]
async fn a_photo_an_erasure_deletes_beside_a_commit_refuses_it_until_it_is_sent_again() {
    Box::pin(a_photo_deleted_beside_a_commit(Deleter::Ehr)).await;
}

#[tokio::test]
async fn a_photo_a_party_deletion_deletes_beside_a_commit_refuses_it_until_it_is_sent_again() {
    Box::pin(a_photo_deleted_beside_a_commit(Deleter::Party)).await;
}

#[tokio::test]
async fn a_photo_the_sweep_deletes_beside_a_commit_refuses_it_until_it_is_sent_again() {
    Box::pin(a_photo_deleted_beside_a_commit(Deleter::Sweep)).await;
}

/// #5957: the sweep deletes a blob no version references once it is older than
/// the grace period, and keeps every blob `blob_ref` names in either domain and
/// every blob still inside the grace period, which is what a commit in flight
/// has uploaded.
#[tokio::test]
async fn the_sweep_deletes_an_orphan_past_the_grace_and_nothing_a_version_references() {
    use ferroehr::extensions::multimedia::sweep::Sweep;

    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&db.pool());
    let svc = FerroEhrService::new(&pools).with_multimedia(sw.engine());
    let store = sw.engine().store().clone();

    // One blob a clinical version references, one a party version references,
    // and one nothing references: the bytes a commit that failed after its
    // upload leaves behind.
    let ehr =
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))))
            .await
            .map(|(id, _)| id)
            .expect("an EHR with media");
    let clinical = blob_key(
        &svc.ehr_object(ehr, EhrObject::Status, None)
            .await
            .map(|r| r.body)
            .expect("read the status"),
    );
    let person = make_person_with_media(&svc, "Swept", &multimedia(1100)).await;
    let party = party_blob_key(
        &svc.party_get(PartyKind::Person, crate::fixtures::at(person), None)
            .await
            .map(|(read, _)| read)
            .expect("read the person")
            .into_value_response()
            .expect("the stored body parses")
            .body,
    );
    let orphan_bytes = vec![0x17_u8; 2048];
    let orphan = BlobKey::of(&orphan_bytes);
    store
        .write_if_absent(&orphan, 2048, [Ok(Bytes::from(orphan_bytes))])
        .await
        .expect("write the orphan");

    // Inside the grace period nothing is an orphan yet, an applied sweep included.
    let young = Sweep::new(store.clone(), &pools, Duration::from_hours(1))
        .run()
        .await
        .expect("the sweep inside the grace period");
    assert_eq!(
        (3, 3, 0, 0),
        (
            young.listed,
            young.too_young,
            young.orphans.len(),
            young.deleted
        ),
        "{young:?}"
    );
    assert!(
        store.exists(&orphan).await.unwrap(),
        "an upload in flight is kept"
    );

    // Past it, the plan names the orphan alone and deletes nothing.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let sweep = Sweep::new(store.clone(), &pools, Duration::from_secs(1));
    let plan = sweep.plan().await.expect("the plan");
    assert_eq!(vec![orphan], plan.orphans, "{plan:?}");
    assert_eq!(
        (3, 0, 2, 0),
        (plan.listed, plan.too_young, plan.referenced, plan.deleted)
    );
    assert!(
        store.exists(&orphan).await.unwrap(),
        "a plan deletes nothing"
    );

    // The run deletes it, and both referenced blobs stay readable.
    let ran = sweep.run().await.expect("the sweep");
    assert_eq!((vec![orphan], 1), (ran.orphans.clone(), ran.deleted));
    assert!(!store.exists(&orphan).await.unwrap(), "the orphan is gone");
    assert_eq!(1000, stored_bytes(&store, &clinical).await.len());
    assert_eq!(1100, stored_bytes(&store, &party).await.len());
    let again = sweep.run().await.expect("a second sweep");
    assert_eq!((2, 2, 0), (again.listed, again.referenced, again.deleted));
}

/// #8703: an image that is gone from the object store is found by the sweep, which names
/// the version and the place, and changes nothing. The same image sent again brings it back.
#[tokio::test]
async fn the_sweep_names_the_versions_whose_image_is_gone() {
    use ferroehr::extensions::multimedia::sweep::Sweep;

    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&db.pool());
    let svc = FerroEhrService::new(&pools).with_multimedia(sw.engine());
    let store = sw.engine().store().clone();
    let photo = || WriteRequest::new(Some(status_with_media(multimedia(1600))));
    let (ehr, _) = Box::pin(svc.create_ehr_meta(photo()))
        .await
        .expect("an EHR");
    let person = make_person_with_media(&svc, "Pictured", &multimedia(1700)).await;
    let sweep = Sweep::new(store.clone(), &pools, Duration::from_hours(1));
    let whole = sweep.plan().await.expect("the sweep");
    assert_eq!(whole.missing, [], "both images are there");

    let (of_ehr, of_person) = (BlobKey::of(&[0x42u8; 1600]), BlobKey::of(&[0x42u8; 1700]));
    for key in [&of_ehr, &of_person] {
        store.delete(key).await.expect("the image is lost");
    }
    let found = sweep.run().await.expect("the sweep").missing;
    let [clinical, party] = found.as_slice() else {
        panic!("one version in each domain: {found:?}");
    };
    assert_eq!((clinical.ehr_id, clinical.key), (Some(ehr.0), of_ehr));
    assert!(clinical.version_uid.ends_with("::1"), "{clinical:?}");
    assert!(
        clinical.path.starts_with("/other_details/items[") && clinical.path.ends_with("]/value"),
        "{clinical:?}"
    );
    assert_eq!((party.ehr_id, party.key), (None, of_person));
    assert!(party.version_uid.starts_with(&person), "{party:?}");

    Box::pin(svc.create_ehr_meta(photo()))
        .await
        .expect("sent again");
    let left = sweep.plan().await.expect("the sweep").missing;
    assert_eq!(left.len(), 1, "the first one has its image again: {left:?}");
}

/// #5957: a write of bytes the store already holds renews a blob older than
/// `refresh_after`, half the sweep's grace period, so a commit that
/// deduplicates onto an old blob never loses it to the sweep; a younger blob is
/// left as it is.
#[tokio::test]
async fn a_write_of_stored_bytes_renews_a_blob_past_the_refresh_age() {
    let sw = Seaweed::start().await;
    let store_with = |refresh_after| {
        s3_store(
            &sw,
            Limits {
                refresh_after,
                ..Limits::default()
            },
        )
    };
    let patient = store_with(Duration::from_hours(1));
    let store = store_with(Duration::from_secs(1));
    let key = BlobKey::of(b"renewed");
    let bytes = || [Ok(Bytes::from_static(b"renewed"))];
    let written = || async {
        let listing = store.content_listing().await.expect("the listing");
        assert_eq!(1, listing.len(), "{listing:?}");
        listing[0].1.expect("an S3 store records each write")
    };
    store
        .write_if_absent(&key, 7, bytes())
        .await
        .expect("the first write");
    let first = written().await;
    patient
        .write_if_absent(&key, 7, bytes())
        .await
        .expect("a write within the refresh age");
    assert_eq!(first, written().await, "a young blob is left as it is");
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    store
        .write_if_absent(&key, 7, bytes())
        .await
        .expect("a write past the refresh age");
    let renewed = written().await;
    assert!(
        renewed > first,
        "an old blob is written again: {first} then {renewed}"
    );
    assert_eq!(stored_bytes(&store, &key).await, b"renewed");
}

/// #3180: a physically deleted party takes its blobs with it, and leaves a
/// blob anything else still references alone.
#[tokio::test]
async fn physical_party_delete_collects_its_blobs_but_keeps_shared_ones() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_multimedia(sw.engine());

    // One party holds a blob nothing else references; a second holds one it
    // shares with a clinical record (identical bytes dedup to one blob).
    let solo_media = multimedia(1100);
    let shared_media = multimedia(1200);
    let solo = make_person_with_media(&svc, "Solo", &solo_media).await;
    let sharer = make_person_with_media(&svc, "Sharer", &shared_media).await;
    let ehr = Box::pin(
        svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(
            shared_media.clone(),
        )))),
    )
    .await
    .map(|(id, _)| id)
    .expect("ehr sharing the blob");

    let solo_key = party_blob_key(
        &svc.party_get(PartyKind::Person, crate::fixtures::at(solo.clone()), None)
            .await
            .map(|(read, _)| read)
            .expect("read solo")
            .into_value_response()
            .expect("the stored body parses")
            .body,
    );
    let shared_key = party_blob_key(
        &svc.party_get(PartyKind::Person, crate::fixtures::at(sharer.clone()), None)
            .await
            .map(|(read, _)| read)
            .expect("read sharer")
            .into_value_response()
            .expect("the stored body parses")
            .body,
    );
    assert_eq!(
        shared_key,
        blob_key(
            &svc.ehr_object(ehr, EhrObject::Status, None)
                .await
                .map(|r| r.body)
                .expect("read the sharing EHR")
        ),
        "identical media must dedup to one blob for the cross-domain case to mean anything"
    );
    assert_ne!(solo_key, shared_key);
    assert!(sw.engine().store().exists(&solo_key).await.unwrap());
    assert!(sw.engine().store().exists(&shared_key).await.unwrap());

    svc.physical_party_delete(VoId(solo.parse().expect("a uuid")))
        .await
        .expect("delete the solo party");
    assert!(
        !sw.engine().store().exists(&solo_key).await.unwrap(),
        "a blob only the deleted party referenced must be collected — a blob is \
         content, and the operator asked for a physical delete"
    );

    svc.physical_party_delete(VoId(sharer.parse().expect("a uuid")))
        .await
        .expect("delete the sharing party");
    assert!(
        sw.engine().store().exists(&shared_key).await.unwrap(),
        "a blob a clinical record still references must survive the party delete"
    );
}

#[tokio::test]
async fn dump_load_carries_blobs() {
    let source_db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let source = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &source_db.pool(),
    ))
    .with_multimedia(sw.engine());
    let target_db = testkit::db().await.expect("testkit database");
    let target = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &target_db.pool(),
    ))
    .with_multimedia(sw.engine());

    let ehr = Box::pin(
        source.create_ehr_meta(WriteRequest::new(Some(status_with_media(multimedia(1000))))),
    )
    .await
    .map(|(id, _)| id)
    .expect("seed ehr");
    let key = blob_key(
        &source
            .ehr_object(ehr, EhrObject::Status, None)
            .await
            .map(|r| r.body)
            .expect("read"),
    );

    let dir = std::env::temp_dir()
        .join(format!("ferroehr-mm-dump-{}", Uuid::now_v7()))
        .to_string_lossy()
        .into_owned();
    let reports = source
        .export_ehrs(dir.clone(), ExportSpec::canonical_json(1024))
        .await
        .expect("export");
    assert!(reports.is_empty(), "clean export, got {reports:?}");

    // The archive carries the blob in a blobs/<hex> file.
    let blob_path = std::path::Path::new(&dir)
        .join("blobs")
        .join(key.to_string());
    assert!(blob_path.exists(), "export writes blobs/<hex>");

    // Load into the fresh target: the EHR + its blob re-populate.
    let loaded = target.load_ehrs(dir.clone()).await.expect("load");
    assert!(loaded.is_empty(), "clean load, got {loaded:?}");

    let stored = target
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read target");
    assert_eq!(blob_key(&stored), key, "external reference round-trips");
    assert!(
        sw.engine().store().exists(&key).await.unwrap(),
        "the blob is present in the target's store"
    );
    // And expansion works end-to-end on the target.
    let expanded = target.expand_multimedia(stored).await.expect("expand").body;
    assert!(media_node(&expanded).get("data").is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

/// The default-mode zero-drift proof: with externalization OFF (no engine),
/// large inline multimedia is stored and read back byte-identical — no object
/// store is contacted, so this needs only Postgres.
#[tokio::test]
async fn disabled_by_default_stores_inline_verbatim() {
    let (_db, svc) = crate::fixtures::service().await;

    let media = multimedia(4096); // well above any threshold
    let inline_data = media.get("data").cloned();
    let ehr = Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(status_with_media(media)))))
        .await
        .map(|(id, _)| id)
        .expect("create ehr");
    let stored = svc
        .ehr_object(ehr, EhrObject::Status, None)
        .await
        .map(|r| r.body)
        .expect("read");
    let node = media_node(&stored);
    assert_eq!(
        node.get("data").cloned(),
        inline_data,
        "with externalization off, media is stored inline byte-identical"
    );
    assert!(node.get("uri").is_none(), "no uri when the feature is off");

    // expand_multimedia is a transparent no-op passthrough when there is
    // nothing to expand: this record is inline, so the request has no work.
    let same = svc
        .expand_multimedia(stored.clone())
        .await
        .expect("no-op")
        .body;
    assert_eq!(same, stored);
}

/// With NO store reachable, a record that references an externalized blob makes
/// `expand_multimedia` fail rather than answer with the compact reference.
#[tokio::test]
async fn unreachable_store_refuses_expansion_instead_of_answering_silently() {
    let (_db, svc) = crate::fixtures::service().await;

    // A body shaped like a stored, already-externalized record. Built by hand
    // because reaching this state through the service would require the very
    // store this test asserts is absent.
    let body = serde_json::json!({
        "_type": "EHR_STATUS",
        "data": {
            "_type": "DV_MULTIMEDIA",
            "uri": {"_type": "DV_URI", "value": "s3://openehr-multimedia/deadbeef"},
            "size": 4096
        }
    });

    let err = svc
        .expand_multimedia(body)
        .await
        .expect_err("an unserviceable expansion must fail, not answer");
    // The wire body stays the curated opaque 500 text; the actionable detail is
    // on the trace record, never on the wire.
    assert!(
        matches!(err, ferroehr::error::ServiceError::Internal(_)),
        "expected a server fault, got {err:?}"
    );
}

/// A COMPOSITION without a template, carrying `media` as an ELEMENT value of
/// its context.
pub(crate) fn composition_with_media(media: &Value) -> Value {
    json!({
        "_type": "COMPOSITION",
        "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-COMPOSITION.encounter.v1" },
            "rm_version": "1.2.0" },
        "name": { "_type": "DV_TEXT", "value": "Encounter with a scan" },
        "language": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
            "code_string": "nl" },
        "territory": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" },
            "code_string": "NL" },
        "category": { "_type": "DV_CODED_TEXT", "value": "event",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "433" } },
        "composer": { "_type": "PARTY_IDENTIFIED", "name": "Dr. Anna Jansen" },
        "context": {
            "_type": "EVENT_CONTEXT",
            "start_time": { "_type": "DV_DATE_TIME", "value": "2026-01-01T10:00:00Z" },
            "setting": { "_type": "DV_CODED_TEXT", "value": "other care",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "238" } },
            "other_context": {
                "_type": "ITEM_TREE",
                "name": { "_type": "DV_TEXT", "value": "tree" },
                "archetype_node_id": "at0001",
                "items": [ {
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "scan" },
                    "archetype_node_id": "at0002",
                    "value": media
                } ]
            }
        }
    })
}

/// #6256: a COMPOSITION commit refused after its media went to the blob store
/// leaves the blob that the same body, committed again, references. The
/// offload is content-addressed, so a commit run once more on a confirmed
/// policy copy, or retried by its client, writes the same key, and the refused
/// run orphans nothing; a blob no commit ever references is the sweep's
/// (`the_sweep_deletes_an_orphan_past_the_grace_and_nothing_a_version_references`).
#[tokio::test]
async fn a_commit_refused_after_its_offload_leaves_the_blob_its_retry_references() {
    let db = testkit::db().await.expect("testkit database");
    let sw = Seaweed::start().await;
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_multimedia(sw.engine());
    let ehr = Box::pin(svc.create_ehr_meta(WriteRequest::new(None)))
        .await
        .map(|(id, _)| id)
        .expect("create ehr");
    let body = composition_with_media(&multimedia(1000));
    let request = || {
        WriteRequest::new(
            openehr_its::json::from_canonical_value(&body).expect("the COMPOSITION decodes"),
        )
    };
    let key = BlobKey::of(&[0x42u8; 1000]);

    sqlx::query("UPDATE ehr SET is_modifiable = false WHERE id = $1")
        .bind(ehr)
        .execute(&pool)
        .await
        .expect("deactivate the EHR");
    let refused = Box::pin(svc.create_composition(ehr, request()))
        .await
        .expect_err("a commit into an inactive EHR is refused");
    assert!(
        refused.message().contains("not modifiable"),
        "the refusal comes after the offload: {refused:?}"
    );
    assert!(
        sw.engine().store().exists(&key).await.unwrap(),
        "the refused run offloaded its media before its gate"
    );

    sqlx::query("UPDATE ehr SET is_modifiable = true WHERE id = $1")
        .bind(ehr)
        .execute(&pool)
        .await
        .expect("reactivate the EHR");
    let committed = Box::pin(svc.create_composition(ehr, request()))
        .await
        .expect("the same body commits");
    let referenced: Vec<String> =
        sqlx::query_scalar("SELECT uri FROM blob_ref WHERE vo_id = $1 AND sys_version = $2")
            .bind(committed.vo_id)
            .bind(committed.sys_version)
            .fetch_all(&pool)
            .await
            .expect("the references");
    assert_eq!(
        referenced,
        vec![sw.engine().store().uri_for(&key)],
        "the committed version references the blob the refused run wrote"
    );
}
