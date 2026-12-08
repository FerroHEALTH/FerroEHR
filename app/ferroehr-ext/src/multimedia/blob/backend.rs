// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The storage services a [`super::BlobStore`] can sit on, and how each one's
//! OpenDAL operator is built.
//!
//! No openEHR spec governs where externalized bytes live: our own design.
//! Every backend reads its credentials from the configuration alone: no
//! environment variable, profile file, instance metadata or workload identity
//! is consulted, so what a deployment runs with is what its configuration says.

#![expect(
    clippy::doc_markdown,
    reason = "product identifiers (OpenDAL, Azurite, MinIO, …) read as prose in this \
              module's docs"
)]

use std::time::Duration;

use base64::Engine as _;
use opendal::services::reqsign_azure_storage::StaticCredentialProvider;
use opendal::services::{Azblob, Gcs, S3};
use opendal::{Builder, HttpTransporter, OperationContext, Operator};
use opendal_http_transport_reqwest::ReqwestTransport;
use secrecy::{ExposeSecret as _, SecretString};

use crate::multimedia::MultimediaError;

/// How long establishing a connection to the backend may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How the S3 backend is reached; built by the platform from
/// `[record.multimedia.s3]`.
#[derive(Debug)]
pub struct S3Settings {
    /// The endpoint, already parsed by the platform's one validation of the
    /// key; `None` is the AWS endpoint of `region`.
    pub endpoint: Option<url::Url>,
    /// The bucket the blobs live in.
    pub bucket: String,
    /// The signing region (S3 requires one even for non-AWS endpoints).
    pub region: String,
    /// The access key id; `None` with no secret sends requests unsigned.
    pub access_key_id: Option<String>,
    /// The secret access key, paired with `access_key_id`; never rendered.
    pub secret_access_key: Option<SecretString>,
    /// Whether a plain-HTTP endpoint is accepted (dev and test).
    pub allow_http: bool,
}

/// How requests to Azure Blob Storage are authorized.
#[derive(Debug)]
pub enum AzblobCredential {
    /// Sent unsigned, which only a container open to anonymous access answers.
    Anonymous,
    /// Signed with the storage account's shared key (Azure Storage, "Authorize
    /// with Shared Key").
    SharedKey {
        /// The storage account the key belongs to.
        account_name: String,
        /// The account key, base64 as the Azure portal shows it; never rendered.
        account_key: SecretString,
    },
    /// Authorized by a shared access signature appended to every request.
    SasToken(SecretString),
}

/// How the Azure Blob Storage backend is reached; built by the platform from
/// `[record.multimedia.azblob]`.
#[derive(Debug)]
pub struct AzblobSettings {
    /// The blob service endpoint, already parsed by the platform:
    /// `https://<account>.blob.core.windows.net`, or a path-style emulator
    /// endpoint such as Azurite's `http://host:10000/<account>`.
    pub endpoint: url::Url,
    /// The container the blobs live in.
    pub container: String,
    /// How requests are authorized.
    pub credential: AzblobCredential,
    /// Whether a plain-HTTP endpoint is accepted (dev and test).
    pub allow_http: bool,
}

/// How the Google Cloud Storage backend is reached; built by the platform
/// from `[record.multimedia.gcs]`.
#[derive(Debug)]
pub struct GcsSettings {
    /// The JSON API endpoint, already parsed by the platform; `None` is
    /// `https://storage.googleapis.com`.
    pub endpoint: Option<url::Url>,
    /// The bucket the blobs live in.
    pub bucket: String,
    /// The service account key, the JSON document Google Cloud issues; `None`
    /// sends requests unsigned, which an emulator or a public bucket answers.
    /// Never rendered.
    pub credential: Option<SecretString>,
    /// Whether a plain-HTTP endpoint is accepted (dev and test).
    pub allow_http: bool,
}

/// The storage backend, one variant per service the build offers.
#[derive(Debug)]
pub enum BackendSettings {
    /// An S3-compatible object store (AWS S3, MinIO, SeaweedFS and others).
    S3(S3Settings),
    /// Azure Blob Storage, or an emulator speaking its REST API (Azurite).
    Azblob(AzblobSettings),
    /// Google Cloud Storage over its JSON API, or an emulator speaking it.
    Gcs(GcsSettings),
}

impl BackendSettings {
    /// The name spans and logs carry for this backend.
    pub(super) const fn name(&self) -> &'static str {
        match self {
            Self::S3(_) => "s3",
            Self::Azblob(_) => "azblob",
            Self::Gcs(_) => "gcs",
        }
    }

    /// Builds the backend's operator, with its requests sent through one pooled
    /// `reqwest` client, and returns it with the bucket or container name.
    ///
    /// # Errors
    /// [`MultimediaError::Config`] for an endpoint whose scheme is not `http`
    /// or `https`; [`MultimediaError::ConfigFailed`] when the HTTP client or
    /// the backend cannot be built. No message quotes the endpoint.
    pub(super) fn operator(self) -> Result<(Operator, String), MultimediaError> {
        let name = self.name();
        match self {
            Self::S3(s3) => {
                let endpoint = match s3.endpoint {
                    Some(endpoint) => endpoint_text(endpoint, name)?,
                    None => format!("https://s3.{}.amazonaws.com", s3.region),
                };
                let builder = S3::default()
                    .bucket(&s3.bucket)
                    .region(&s3.region)
                    .endpoint(&endpoint)
                    .disable_config_load()
                    .disable_ec2_metadata();
                let builder = match (&s3.access_key_id, &s3.secret_access_key) {
                    (Some(id), Some(secret)) => builder
                        .access_key_id(id)
                        .secret_access_key(secret.expose_secret()),
                    _ => builder.skip_signature(),
                };
                Ok((operator(builder, s3.allow_http)?, s3.bucket))
            }
            Self::Azblob(azure) => {
                let builder = Azblob::default()
                    .container(&azure.container)
                    .endpoint(&endpoint_text(azure.endpoint, name)?);
                let builder = match &azure.credential {
                    AzblobCredential::Anonymous => builder.skip_signature(),
                    AzblobCredential::SharedKey {
                        account_name,
                        account_key,
                    } => builder.credential_provider(StaticCredentialProvider::new_shared_key(
                        account_name,
                        account_key.expose_secret(),
                    )),
                    AzblobCredential::SasToken(token) => builder.credential_provider(
                        StaticCredentialProvider::new_sas_token(token.expose_secret()),
                    ),
                };
                Ok((operator(builder, azure.allow_http)?, azure.container))
            }
            Self::Gcs(gcs) => {
                let mut builder = Gcs::default()
                    .bucket(&gcs.bucket)
                    .disable_config_load()
                    .disable_vm_metadata();
                if let Some(endpoint) = gcs.endpoint {
                    builder = builder.endpoint(&endpoint_text(endpoint, name)?);
                }
                builder = match &gcs.credential {
                    // NOTE: OpenDAL takes the key as base64 of its JSON (`GcsBuilder::credential`).
                    Some(key) => builder.credential(
                        &base64::engine::general_purpose::STANDARD
                            .encode(key.expose_secret().as_bytes()),
                    ),
                    None => builder.skip_signature(),
                };
                Ok((operator(builder, gcs.allow_http)?, gcs.bucket))
            }
        }
    }
}

/// The endpoint as the text OpenDAL takes, with any `userinfo` and trailing
/// `/` removed.
///
/// The scheme is judged again because the type does not carry it; the refusal
/// names the scheme alone, so it can never quote `userinfo`.
fn endpoint_text(mut endpoint: url::Url, backend: &str) -> Result<String, MultimediaError> {
    if !matches!(endpoint.scheme(), "http" | "https") {
        return Err(MultimediaError::Config(format!(
            "record.multimedia.{backend}.url has scheme {:?}: an object store endpoint must be \
             http or https",
            endpoint.scheme()
        )));
    }
    // NOTE: a URL whose scheme is http(s) always takes empty userinfo, so both results are Ok.
    let _cleared = (endpoint.set_username(""), endpoint.set_password(None));
    // NOTE: a bare host renders with a trailing `/`, which the GCS service would double before its paths.
    Ok(endpoint.as_str().trim_end_matches('/').to_owned())
}

/// The operator `builder` describes, sending its requests through a pooled
/// `reqwest` client that refuses plain HTTP unless `allow_http`.
fn operator(builder: impl Builder, allow_http: bool) -> Result<Operator, MultimediaError> {
    let http = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .https_only(!allow_http)
        .build()
        .map_err(|e| MultimediaError::ConfigFailed(Box::new(e.without_url())))?;
    Ok(Operator::new(builder)
        .map_err(|e| MultimediaError::ConfigFailed(Box::new(e)))?
        .with_context(
            OperationContext::new()
                .with_http_transport(HttpTransporter::new(ReqwestTransport::new(http))),
        ))
}
