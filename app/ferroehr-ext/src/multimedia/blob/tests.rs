// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The blob store over the memory service, and the backend configuration
//! refusals.

use super::*;
use crate::multimedia::blob::backend::{AzblobCredential, AzblobSettings, GcsSettings, S3Settings};
use base64::Engine as _;
use secrecy::SecretString;

fn key_of(bytes: &[u8]) -> BlobKey {
    BlobKey::of(bytes)
}

fn chunks(bytes: &[u8], size: usize) -> Vec<Result<Bytes, MultimediaError>> {
    bytes
        .chunks(size)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect()
}

async fn read_all(store: &BlobStore, key: &BlobKey) -> Result<Vec<u8>, MultimediaError> {
    let mut out = Vec::new();
    store
        .read_verified(key, |chunk| {
            out.extend_from_slice(chunk);
            Ok::<(), MultimediaError>(())
        })
        .await?;
    Ok(out)
}

#[test]
fn a_key_round_trips_through_its_hex_form() {
    let key = key_of(b"hello");
    let text = key.to_string();
    assert_eq!(text.len(), 64);
    assert_eq!(text.parse::<BlobKey>(), Ok(key));
    assert_eq!(
        text,
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
}

#[test]
fn only_a_lowercase_digest_is_a_key() {
    for bad in [
        "",
        "abc123",
        &"A".repeat(64),
        &"g".repeat(64),
        &"a".repeat(63),
    ] {
        assert_eq!(bad.parse::<BlobKey>(), Err(NotABlobKey), "{bad:?}");
    }
}

#[test]
fn uri_round_trips_to_key() {
    let s = BlobStore::in_memory("test-bucket");
    let key = key_of(b"x");
    let uri = s.uri_for(&key);
    assert_eq!(uri, format!("s3://test-bucket/{key}"));
    assert_eq!(s.key_from_uri(&uri), Some(key));
}

#[test]
fn foreign_uri_is_not_our_key() {
    let s = BlobStore::in_memory("test-bucket");
    let key = key_of(b"x");
    assert_eq!(s.key_from_uri(&format!("s3://other-bucket/{key}")), None);
    assert_eq!(s.key_from_uri("https://example.org/img.png"), None);
    assert_eq!(
        s.key_from_uri(&format!("s3://test-bucket/nested/{key}")),
        None
    );
    assert_eq!(s.key_from_uri("s3://test-bucket/abc"), None);
    assert_eq!(s.key_from_uri(&format!("s3://test-bucketx/{key}")), None);
}

#[test]
fn a_write_time_is_old_only_once_more_than_the_age_has_passed() {
    let now = jiff::Timestamp::now();
    let hour = Duration::from_hours(1);
    let ago = |seconds: i64| now - jiff::SignedDuration::from_secs(seconds);
    assert!(older_than(ago(2 * 3600), hour), "two hours old");
    assert!(!older_than(ago(60), hour), "a minute old");
    assert!(
        older_than(ago(60), Duration::ZERO),
        "a zero age takes anything written"
    );
    // A write time ahead of this clock is never old, whatever the age.
    assert!(!older_than(ago(-60), Duration::ZERO), "clock skew");
}

#[tokio::test]
async fn the_listing_names_every_blob_of_ours_in_key_order() {
    let s = BlobStore::in_memory("b");
    let (one, two) = (key_of(b"one"), key_of(b"two"));
    for (key, bytes) in [(&one, b"one".as_slice()), (&two, b"two".as_slice())] {
        s.write_if_absent(key, 3, chunks(bytes, 3)).await.unwrap();
    }
    let listing = s.content_listing().await.unwrap();
    let mut keys = vec![one, two];
    keys.sort_unstable();
    assert_eq!(
        keys,
        listing.iter().map(|(key, _)| *key).collect::<Vec<_>>()
    );
    assert_eq!(keys, s.content_keys().await.unwrap());
}

#[tokio::test]
async fn write_read_exists_delete_round_trip() {
    let s = BlobStore::in_memory("b");
    let bytes = b"hello".to_vec();
    let key = key_of(&bytes);
    assert!(!s.exists(&key).await.unwrap());
    s.write_if_absent(&key, 5, chunks(&bytes, 2)).await.unwrap();
    assert!(s.exists(&key).await.unwrap());
    assert_eq!(s.length(&key).await.unwrap(), Some(5));
    assert_eq!(read_all(&s, &key).await.unwrap(), bytes);
    // A second write of the same content is a no-op.
    s.write_if_absent(&key, 5, chunks(&bytes, 5)).await.unwrap();
    s.delete(&key).await.unwrap();
    assert!(!s.exists(&key).await.unwrap());
    // Deleting an absent blob succeeds.
    s.delete(&key).await.unwrap();
}

#[tokio::test]
async fn a_write_whose_bytes_do_not_hash_to_the_key_stores_nothing() {
    let s = BlobStore::in_memory("b");
    let key = key_of(b"the real bytes");
    let err = s
        .write_if_absent(&key, 8, chunks(b"tampered", 3))
        .await
        .unwrap_err();
    assert!(matches!(err, MultimediaError::Integrity { .. }), "{err:?}");
    assert!(
        !s.exists(&key).await.unwrap(),
        "nothing stored under the key"
    );
}

#[tokio::test]
async fn a_write_of_the_wrong_length_stores_nothing() {
    let s = BlobStore::in_memory("b");
    let key = key_of(b"hello");
    let err = s
        .write_if_absent(&key, 6, chunks(b"hello", 2))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            MultimediaError::Size {
                declared: 6,
                actual: 5,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(!s.exists(&key).await.unwrap());
}

#[tokio::test]
async fn a_failing_chunk_aborts_the_write() {
    let s = BlobStore::in_memory("b");
    let key = key_of(b"hello");
    let source = vec![
        Ok(Bytes::from_static(b"he")),
        Err(MultimediaError::Malformed("bad chunk".to_owned())),
    ];
    let err = s.write_if_absent(&key, 5, source).await.unwrap_err();
    assert!(matches!(err, MultimediaError::Malformed(_)), "{err:?}");
    assert!(!s.exists(&key).await.unwrap());
}

#[tokio::test]
async fn a_read_of_a_missing_blob_is_a_not_found_store_error() {
    let s = BlobStore::in_memory("b");
    let err = read_all(&s, &key_of(b"absent")).await.unwrap_err();
    assert!(
        matches!(&err, MultimediaError::Store(e) if e.is_not_found() && e.op() == BlobOp::Read),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_read_of_bytes_that_do_not_hash_to_the_key_is_an_integrity_error() {
    let s = BlobStore::in_memory("b");
    let key = key_of(b"original");
    s.op.write(&key.to_string(), b"tampered".to_vec())
        .await
        .unwrap();
    let err = read_all(&s, &key).await.unwrap_err();
    assert!(matches!(err, MultimediaError::Integrity { .. }), "{err:?}");
}

#[tokio::test]
async fn delete_all_content_removes_our_blobs_and_leaves_foreign_objects() {
    let s = BlobStore::in_memory("test-bucket");
    let ours = [b"one".as_slice(), b"two".as_slice()];
    for bytes in ours {
        s.write_if_absent(&key_of(bytes), len64(bytes.len()), chunks(bytes, 2))
            .await
            .unwrap();
    }
    let upper = "A".repeat(64);
    for foreign in [
        "README".to_owned(),
        format!("nested/{}", "b".repeat(64)),
        upper.clone(),
    ] {
        s.op.write(&foreign, b"x".to_vec()).await.unwrap();
    }

    let mut expected: Vec<BlobKey> = ours.iter().map(|b| key_of(b)).collect();
    expected.sort_unstable();
    assert_eq!(s.content_keys().await.unwrap(), expected);
    assert_eq!(s.delete_all_content().await.unwrap(), 2);
    assert_eq!(s.content_keys().await.unwrap(), Vec::<BlobKey>::new());
    assert!(s.op.exists("README").await.unwrap());
    assert!(s.op.exists(&upper).await.unwrap());
    // A second run finds nothing to delete.
    assert_eq!(s.delete_all_content().await.unwrap(), 0);
}

fn s3_settings(endpoint: Option<&str>, allow_http: bool) -> S3Settings {
    S3Settings {
        endpoint: endpoint.map(|e| url::Url::parse(e).expect("parses as a URL")),
        bucket: "b".to_owned(),
        region: "us-east-1".to_owned(),
        access_key_id: None,
        secret_access_key: None,
        allow_http,
    }
}

fn s3(endpoint: Option<&str>, allow_http: bool) -> BlobStoreParams {
    params(BackendSettings::S3(s3_settings(endpoint, allow_http)))
}

/// The S3 settings of [`s3`], signed with the example access key id and `secret`.
fn s3_signed(endpoint: Option<&str>, allow_http: bool, secret: &str) -> BlobStoreParams {
    params(BackendSettings::S3(S3Settings {
        access_key_id: Some("AKIDEXAMPLE".to_owned()),
        secret_access_key: Some(SecretString::from(secret)),
        ..s3_settings(endpoint, allow_http)
    }))
}

fn params(backend: BackendSettings) -> BlobStoreParams {
    BlobStoreParams {
        backend,
        limits: Limits::default(),
    }
}

/// A non-http(s) endpoint is a typed configuration error, never a panic on
/// the first request (#2167), and the refusal never quotes the endpoint's
/// `userinfo` (#3656). Blank and relative endpoints cannot reach the store:
/// the platform's one validation refuses them before a `Url` exists.
#[test]
fn a_non_http_endpoint_is_a_typed_error_that_never_quotes_userinfo() {
    for bad in [
        "seaweedfs:8333",
        "ftp://user:hunter2@s3.example",
        "s3://user:hunter2@s3.example/bucket",
    ] {
        let err = BlobStore::from_params(s3(Some(bad), true))
            .err()
            .unwrap_or_else(|| panic!("endpoint {bad:?} must be refused"));
        assert!(
            matches!(err, MultimediaError::Config(_)),
            "endpoint {bad:?} must be a typed Config error, got {err:?}"
        );
        assert!(!err.to_string().contains("hunter2"), "{err}");
        assert!(!format!("{err:?}").contains("hunter2"), "{err:?}");
    }
}

/// An https endpoint carrying `userinfo` builds, and the store's `Debug`
/// never prints the endpoint.
#[test]
fn an_endpoint_with_userinfo_builds_without_rendering_it() {
    let store = BlobStore::from_params(s3(Some("https://user:hunter2@s3.example"), false))
        .expect("an https endpoint builds");
    assert!(!format!("{store:?}").contains("hunter2"));
}

/// An absolute http(s) endpoint still builds, so the check above is not a
/// blanket refusal.
#[test]
fn an_absolute_http_endpoint_still_builds() {
    assert!(BlobStore::from_params(s3(Some("http://seaweedfs:8333"), true)).is_ok());
}

/// With no endpoint, the store addresses the AWS endpoint of its region.
#[test]
fn no_endpoint_builds_against_the_regional_aws_endpoint() {
    assert!(BlobStore::from_params(s3_signed(None, false, "secret")).is_ok());
}

/// A closed port is a typed store failure that names the operation and
/// the key, after the bounded retries, and never renders a credential.
#[tokio::test]
async fn an_unreachable_endpoint_is_a_store_error_without_credentials() {
    let mut params = s3_signed(Some("http://127.0.0.1:9"), true, "hunter2");
    params.limits.request_timeout = Duration::from_secs(2);
    let store = BlobStore::from_params(params).expect("builds");
    let key = key_of(b"k");
    let err = store.exists(&key).await.unwrap_err();
    assert_eq!(err.op(), BlobOp::Exists);
    assert_eq!(err.key(), Some(key));
    let rendered = format!("{err:?} {err}");
    assert!(!rendered.contains("hunter2"), "{rendered}");
}

/// With credentials, every request carries an AWS Signature Version 4
/// `Authorization` header, so the signer has its crypto provider.
#[tokio::test]
async fn a_request_with_credentials_is_signed_with_sigv4() {
    let server = empty_bucket_server().await;
    let store =
        BlobStore::from_params(s3_signed(Some(&server.uri()), true, "secret")).expect("builds");
    assert!(
        !store
            .exists(&key_of(b"k"))
            .await
            .expect("a 404 is an answer")
    );
    let requests = server.received_requests().await.expect("recording is on");
    let authorization = requests
        .first()
        .and_then(|request| request.headers.get("authorization"))
        .and_then(|value| value.to_str().ok())
        .expect("the request carries an Authorization header");
    assert!(
        authorization.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{authorization}"
    );
}

/// Whether `request` lists a bucket: S3 `ListObjectsV2`, Azure `List Blobs` or GCS
/// `objects.list`.
fn lists(request: &wiremock::Request) -> bool {
    let query = request.url.query().unwrap_or_default();
    query.contains("list-type=2")
        || query.contains("comp=list")
        || request.url.path().ends_with("/o")
}

/// A stand-in endpoint of an empty bucket: it lists nothing, answers every other
/// request 404, and records what it was sent.
async fn empty_bucket_server() -> stub_server::MockServer {
    let server = not_found_server().await;
    wiremock::Mock::given(lists)
        .respond_with(|request: &wiremock::Request| {
            let gcs = request.url.path().ends_with("/o");
            let body = if gcs { "{}" } else { "<Listing></Listing>" };
            wiremock::ResponseTemplate::new(200).set_body_string(body)
        })
        .with_priority(1)
        .mount(&server)
        .await;
    server
}

/// A stand-in endpoint that answers every request 404, as one without the bucket
/// does, and records what it was sent.
async fn not_found_server() -> stub_server::MockServer {
    let server = stub_server::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(404))
        .mount(&server)
        .await;
    server
}

/// The first request `server` received.
async fn first_request(server: &stub_server::MockServer) -> wiremock::Request {
    server
        .received_requests()
        .await
        .expect("recording is on")
        .into_iter()
        .next()
        .expect("the store sent a request")
}

fn azblob(endpoint: &str, credential: AzblobCredential) -> BlobStoreParams {
    params(BackendSettings::Azblob(AzblobSettings {
        endpoint: url::Url::parse(endpoint).expect("parses as a URL"),
        container: "media".to_owned(),
        credential,
        allow_http: true,
    }))
}

fn gcs(endpoint: Option<&str>, credential: Option<&str>) -> BlobStoreParams {
    params(BackendSettings::Gcs(GcsSettings {
        endpoint: endpoint.map(|e| url::Url::parse(e).expect("parses as a URL")),
        bucket: "media".to_owned(),
        credential: credential.map(SecretString::from),
        allow_http: true,
    }))
}

/// With a shared key, an Azure request carries the `SharedKey` authorization
/// of its account (Azure Storage, "Authorize with Shared Key").
#[tokio::test]
async fn an_azure_request_with_a_shared_key_is_signed_with_it() {
    let server = empty_bucket_server().await;
    let key = base64::engine::general_purpose::STANDARD.encode(b"a synthetic account key, 32 byte");
    let credential = AzblobCredential::SharedKey {
        account_name: "ferroehrtest".to_owned(),
        account_key: SecretString::from(key),
    };
    let store = BlobStore::from_params(azblob(
        &format!("{}/ferroehrtest", server.uri()),
        credential,
    ))
    .expect("builds");
    assert_eq!(store.bucket(), "media");
    assert!(
        !store
            .exists(&key_of(b"k"))
            .await
            .expect("a 404 is an answer")
    );
    let request = first_request(&server).await;
    let authorization = request
        .headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .expect("the request carries an Authorization header");
    assert!(
        authorization.starts_with("SharedKey ferroehrtest:"),
        "{authorization}"
    );
}

/// With a SAS token, an Azure request carries the token's query parameters
/// and no `Authorization` header.
#[tokio::test]
async fn an_azure_request_with_a_sas_token_carries_it() {
    let server = empty_bucket_server().await;
    let token = SecretString::from("sv=2025-11-05&sr=c&sp=racwdl&sig=synthetic");
    let store = BlobStore::from_params(azblob(
        &format!("{}/ferroehrtest", server.uri()),
        AzblobCredential::SasToken(token),
    ))
    .expect("builds");
    assert!(
        !store
            .exists(&key_of(b"k"))
            .await
            .expect("a 404 is an answer")
    );
    let request = first_request(&server).await;
    let query = request.url.query().unwrap_or_default();
    assert!(query.contains("sig=synthetic"), "{query}");
    assert!(request.headers.get("authorization").is_none());
}

/// An anonymous Azure or GCS store sends its requests unsigned.
#[tokio::test]
async fn an_anonymous_azure_or_gcs_request_is_unsigned() {
    for build in [
        |uri: &str| azblob(&format!("{uri}/ferroehrtest"), AzblobCredential::Anonymous),
        |uri: &str| gcs(Some(uri), None),
    ] {
        let server = empty_bucket_server().await;
        let store = BlobStore::from_params(build(&server.uri())).expect("builds");
        assert!(
            !store
                .exists(&key_of(b"k"))
                .await
                .expect("a 404 is an answer")
        );
        assert!(
            first_request(&server)
                .await
                .headers
                .get("authorization")
                .is_none()
        );
    }
}

/// A missing bucket answers a stat as a missing blob does, and no store takes the
/// one for the other.
#[tokio::test]
async fn a_missing_bucket_is_an_error_and_never_a_missing_blob() {
    for build in [
        |uri: &str| s3(Some(uri), true),
        |uri: &str| azblob(&format!("{uri}/ferroehrtest"), AzblobCredential::Anonymous),
        |uri: &str| gcs(Some(uri), None),
    ] {
        let (server, key) = (not_found_server().await, key_of(b"k"));
        let store = BlobStore::from_params(build(&server.uri())).expect("builds");
        let answer = store.length(&key).await;
        assert!(answer.is_err(), "{answer:?}");

        let server = empty_bucket_server().await;
        let store = BlobStore::from_params(build(&server.uri())).expect("builds");
        assert_eq!(store.length(&key).await.expect("an answer"), None);
    }
}

/// A read asks the bucket once whether it is there, however many images it lost.
#[tokio::test]
async fn a_read_lists_the_bucket_once_for_all_its_lost_images() {
    let server = empty_bucket_server().await;
    let store = BlobStore::from_params(s3(Some(&server.uri()), true)).expect("builds");
    let mut lost: Vec<BlobKey> = [b"a", b"b", b"c"].map(|name| key_of(name)).to_vec();
    lost.sort_unstable();
    let mut document = serde_json::Value::Array(
        lost.iter()
            .map(|key| {
                serde_json::json!({ "_type": "DV_MULTIMEDIA",
                    "uri": { "_type": "DV_URI", "value": store.uri_for(key) } })
            })
            .collect(),
    );
    let engine = crate::multimedia::MultimediaEngine::from_parts(store, 1);
    let answer = engine.expand(&mut document).await.expect("an answer");
    assert_eq!(answer, lost);
    let requests = server.received_requests().await.expect("recording is on");
    assert_eq!(requests.iter().filter(|request| lists(request)).count(), 1);
}

/// A key that may not list the bucket learns of no lost blob: the backend answers `403`
/// to the listing, or as S3 does to the stat itself. The log says it once.
#[tokio::test]
async fn a_key_without_the_right_to_list_is_told_and_learns_of_no_lost_blob() {
    for status in [404, 403] {
        let server = stub_server::MockServer::start().await;
        wiremock::Mock::given(lists)
            .respond_with(wiremock::ResponseTemplate::new(403))
            .with_priority(1)
            .mount(&server)
            .await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let store = BlobStore::from_params(s3(Some(&server.uri()), true)).expect("builds");
        let key = key_of(b"k");
        assert!(!store.refusal_told.load(Ordering::Relaxed));
        let error = store.length(&key).await.expect_err("no answer");
        assert!(error.is_refused(), "{status}: {error:?}");
        assert!(store.refusal_told.load(Ordering::Relaxed), "{status}");
        assert!(read_all(&store, &key).await.is_err(), "{status}");
    }
}

/// A GCS store with a service account key signs with it: a key whose private
/// key cannot sign fails the request, and nothing goes out unsigned.
#[tokio::test]
async fn a_gcs_store_with_a_key_never_falls_back_to_unsigned() {
    let server = not_found_server().await;
    let key = format!(
        r#"{{"type":"service_account","client_email":"blob@example.iam.gserviceaccount.com","private_key":"not a key","token_uri":"{}/token"}}"#,
        server.uri()
    );
    let store = BlobStore::from_params(gcs(Some(&server.uri()), Some(&key))).expect("builds");
    assert!(store.exists(&key_of(b"k")).await.is_err());
    let requests = server.received_requests().await.expect("recording is on");
    assert!(
        requests
            .iter()
            .all(|request| !request.url.path().contains("/storage/")),
        "no storage request was sent: {:?}",
        requests
            .iter()
            .map(|request| request.url.path().to_owned())
            .collect::<Vec<_>>()
    );
}

/// With no endpoint, a GCS store builds against Google's own.
#[test]
fn a_gcs_store_with_no_endpoint_builds() {
    assert!(BlobStore::from_params(gcs(None, None)).is_ok());
}

/// A non-http(s) Azure or GCS endpoint is refused naming its own key, and the
/// refusal never quotes `userinfo`.
#[test]
fn a_non_http_azure_or_gcs_endpoint_is_refused_by_its_key() {
    for (built, key) in [
        (
            BlobStore::from_params(azblob(
                "ftp://user:hunter2@host/acct",
                AzblobCredential::Anonymous,
            )),
            "record.multimedia.azblob.url",
        ),
        (
            BlobStore::from_params(gcs(Some("ftp://user:hunter2@host"), None)),
            "record.multimedia.gcs.url",
        ),
    ] {
        let err = built.expect_err("refused");
        assert!(
            matches!(&err, MultimediaError::Config(message) if message.contains(key)),
            "{err}"
        );
        assert!(!format!("{err} {err:?}").contains("hunter2"), "{err:?}");
    }
}
