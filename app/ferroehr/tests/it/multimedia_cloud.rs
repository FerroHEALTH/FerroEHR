// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `DV_MULTIMEDIA` externalization against the Azure Blob Storage and Google
//! Cloud Storage backends, each over its emulator in a testcontainer: Azurite
//! with a shared key, fake-gcs-server unsigned.
//!
//! Server-side blob storage is spec-silent: our own design. The engine is
//! built from `[record.multimedia]` exactly as the server builds it, so the
//! configuration mapping, the signing and the store operations are measured
//! together.

use std::time::Duration;

use base64::Engine as _;
use ferroehr::extensions::multimedia::config::{
    AzblobConfig, Backend, GcsConfig, MultimediaConfig,
};
use ferroehr_ext::multimedia::MultimediaEngine;
use ferrohealth_config::units::ByteSize;
use ferrohealth_secret::secret::Secret;
use ferrohealth_secret::secret_url::SecretUrl;
use opendal::services::reqsign_azure_storage::{RequestSigner, StaticCredentialProvider};
use serde_json::{Value, json};
use testcontainers::core::{ContainerPort, IntoContainerPort};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};

/// Azurite, by release tag and index digest, so the digest is what is pulled.
const AZURITE_IMAGE: &str = "mcr.microsoft.com/azure-storage/azurite";
const AZURITE_TAG: &str =
    "3.38.0@sha256:c26024d62bf4a5b88a40968afd217234c00e1fc9a4790dc6105d1ca7979f6eec";
const AZURITE_PORT: u16 = 10000;
/// fake-gcs-server, by release tag and index digest, from the mirror of Docker Hub.
const FAKE_GCS_IMAGE: &str = "mirror.gcr.io/fsouza/fake-gcs-server";
const FAKE_GCS_TAG: &str =
    "1.56.1@sha256:797ce226d62f947c009dc40246b30cfb456b8473d8241407f9d6f2c04e4d69ef";
const FAKE_GCS_PORT: u16 = 4443;

const ACCOUNT: &str = "ferroehrtest";
const CONTAINER: &str = "openehr-multimedia";

/// A canonical `DV_MULTIMEDIA` node with `n` bytes of inline data.
fn multimedia(n: usize) -> Value {
    let payload: Vec<u8> = (0..=250u8).cycle().take(n).collect();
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

/// Starts `image` with `cmd`, and returns it with the base URL of `port`.
async fn start(
    image: &str,
    tag: &str,
    port: u16,
    env: &[(&str, &str)],
    cmd: &[&str],
) -> (ContainerAsync<GenericImage>, String) {
    let mut request = GenericImage::new(image, tag)
        .with_exposed_port(port.tcp())
        .with_cmd(cmd.iter().map(|arg| (*arg).to_owned()))
        .with_startup_timeout(Duration::from_secs(90));
    for (name, value) in env {
        request = request.with_env_var(*name, *value);
    }
    let container = request
        .start()
        .await
        .expect("start the emulator (is Docker running?)");
    let host = container.get_host().await.expect("host");
    let mapped = container
        .get_host_port_ipv4(ContainerPort::Tcp(port))
        .await
        .expect("mapped port");
    (container, format!("http://{host}:{mapped}"))
}

/// Sends `request` until the emulator answers it with a success or `409
/// Conflict` (the container or bucket already exists).
async fn until_created(
    what: &str,
    mut request: impl AsyncFnMut() -> reqwest::Result<reqwest::Response>,
) {
    for attempt in 0..90 {
        if let Ok(response) = request().await
            && (response.status().is_success()
                || response.status() == reqwest::StatusCode::CONFLICT)
        {
            return;
        }
        assert!(attempt < 89, "{what} was never created");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Offloads a value above the threshold, expands it back, and checks the
/// listing and the cleanup, through the engine `config` builds.
async fn round_trip(config: &MultimediaConfig) {
    let engine: MultimediaEngine = ferroehr::extensions::multimedia::engine_from_config(config)
        .expect("build the engine")
        .expect("the engine is enabled");
    let original = multimedia(200 * 1024);
    let mut value = original.clone();
    engine.offload(&mut value).await.expect("offload");
    let uri = value["uri"]["value"]
        .as_str()
        .expect("an externalized uri")
        .to_owned();
    assert!(
        uri.starts_with(&format!("s3://{}/", config.bucket())),
        "{uri}"
    );
    assert!(value.get("data").is_none(), "the bytes left the record");
    let keys = engine.store().content_keys().await.expect("list");
    assert_eq!(keys.len(), 1, "one blob is stored");
    assert_eq!(
        engine.store().key_from_uri(&uri),
        keys.first().copied(),
        "the uri names the stored blob"
    );

    // A second offload of the same bytes stores nothing new.
    let mut again = original.clone();
    engine.offload(&mut again).await.expect("offload again");
    assert_eq!(
        engine.store().content_keys().await.expect("list").len(),
        1,
        "the same bytes are stored once"
    );

    engine.expand(&mut value).await.expect("expand");
    assert_eq!(value["data"], original["data"], "the bytes come back whole");
    assert_eq!(
        engine.store().delete_all_content().await.expect("clean up"),
        1,
        "the one blob is deleted"
    );
    assert_eq!(
        engine.store().content_keys().await.expect("list"),
        Vec::new(),
        "nothing is left"
    );
}

/// The Azure backend signs with the account's shared key against Azurite and
/// writes a blob larger than one block as a block list.
#[tokio::test]
async fn azure_blob_storage_round_trips_through_azurite_with_a_shared_key() {
    // NOTE: a key made per run, so no credential is committed, even an emulator's.
    let key = base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 32]>());
    let accounts = format!("{ACCOUNT}:{key}");
    let (_azurite, base) = start(
        AZURITE_IMAGE,
        AZURITE_TAG,
        AZURITE_PORT,
        &[("AZURITE_ACCOUNTS", &accounts)],
        &[
            "azurite-blob",
            "--blobHost",
            "0.0.0.0",
            "--blobPort",
            "10000",
            "--skipApiVersionCheck",
            "--inMemoryPersistence",
        ],
    )
    .await;
    let endpoint = format!("{base}/{ACCOUNT}");

    let signer = opendal::reqsign_core::Signer::new(
        opendal::raw::reqsign_context(),
        StaticCredentialProvider::new_shared_key(ACCOUNT, &key),
        RequestSigner::new(),
    );
    let client = reqwest::Client::new();
    let create = format!("{endpoint}/{CONTAINER}?restype=container");
    until_created("the Azurite container", async || {
        let (mut parts, ()) = http::Request::put(create.as_str())
            .header("content-length", "0")
            .body(())
            .expect("a request")
            .into_parts();
        signer.sign(&mut parts, None).await.expect("sign");
        client
            .put(create.as_str())
            .headers(parts.headers)
            .send()
            .await
    })
    .await;

    let config = MultimediaConfig {
        enabled: true,
        threshold: ByteSize::from_bytes(256),
        backend: Backend::Azblob,
        part_size: ByteSize::from_kib(64),
        azblob: AzblobConfig {
            url: Some(SecretUrl::new(endpoint)),
            container: CONTAINER.to_owned(),
            account_name: Some(ACCOUNT.to_owned()),
            account_key: Some(Secret::new(key)),
            ..AzblobConfig::default()
        },
        ..MultimediaConfig::default()
    };
    round_trip(&config).await;
}

/// The GCS backend round-trips through fake-gcs-server, unsigned as the
/// emulator expects.
#[tokio::test]
async fn google_cloud_storage_round_trips_through_fake_gcs_server() {
    let (_gcs, base) = start(
        FAKE_GCS_IMAGE,
        FAKE_GCS_TAG,
        FAKE_GCS_PORT,
        &[],
        &["-scheme", "http", "-port", "4443", "-backend", "memory"],
    )
    .await;
    let client = reqwest::Client::new();
    let create = format!("{base}/storage/v1/b");
    until_created("the fake-gcs-server bucket", async || {
        client
            .post(create.as_str())
            .json(&json!({ "name": CONTAINER }))
            .send()
            .await
    })
    .await;

    let config = MultimediaConfig {
        enabled: true,
        threshold: ByteSize::from_bytes(256),
        backend: Backend::Gcs,
        gcs: GcsConfig {
            url: Some(SecretUrl::new(base)),
            bucket: CONTAINER.to_owned(),
            ..GcsConfig::default()
        },
        ..MultimediaConfig::default()
    };
    round_trip(&config).await;
}
