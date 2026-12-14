// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[record.multimedia]` section: `DV_MULTIMEDIA` externalization.
//!
//! **No openEHR spec governs this: our own design/extension.** A field of the
//! one config tree ([`crate::config::FerroEhrConfig`]); no loader of its own.
//!
//! Off by default (`enabled = false`). The section keeps `enabled`, where other
//! features use the table's presence, because the backend applies while it is
//! off: blobs already offloaded are read back.
#![expect(
    clippy::doc_markdown,
    reason = "product identifiers (SeaweedFS, MinIO, …) read as prose in \
              this module's docs"
)]
#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "owner-approved 2026-08-03 (#1694 family 8, OpenAPI schema literals): the \
                  schemars derive builds the JSON Schema of this module's configuration type \
                  with serde_json::Map, which no item-level attribute reaches"
    )
)]

use std::path::PathBuf;

use ferrohealth_config::units::{ByteSize, Duration};
use ferrohealth_secret::secret::Secret;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_smart::config::mask_userinfo;
use serde::{Deserialize, Serialize};
use url::Url;

/// DV_MULTIMEDIA externalization settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct MultimediaConfig {
    /// Master switch. `false` (default) = today's inline behaviour, byte for
    /// byte; no blob store is built or contacted.
    pub enabled: bool,
    /// A decoded `DV_MULTIMEDIA.data` strictly larger than this is offloaded
    /// to the blob store; at or below it stays inline. Default `"256KiB"`.
    pub threshold: ByteSize,
    /// The storage service the blobs live in: `"s3"` (default), `"azblob"` or
    /// `"gcs"`, each configured by the table of the same name.
    pub backend: Backend,
    /// The most requests to the blob store in flight at once, across every
    /// request this server serves. Default `64`.
    pub max_concurrent_requests: usize,
    /// How long one request to the blob store, or one chunk of its body, may
    /// take before it is retried or fails. Default `"30s"`.
    pub request_timeout: Duration,
    /// The part size of a multipart upload and of a ranged read: a blob larger
    /// than this is uploaded in parts. Default `"8MiB"`.
    pub part_size: ByteSize,
    /// How many parts of one blob move at once, each held in memory while it
    /// moves: more parts upload a large blob faster and hold more of it at
    /// once. Default `2`.
    pub part_concurrency: usize,
    /// How old an unreferenced blob must be before `ferroehr db sweep-blobs`
    /// deletes it. A write of bytes already stored rewrites a blob older than
    /// half of this, so a blob a commit is about to reference is never that
    /// old. Keep it well above the longest commit; zero is refused. Default
    /// `"1h"`.
    pub orphan_grace: Duration,
    /// The S3 backend's settings (`[record.multimedia.s3]`).
    pub s3: S3Config,
    /// The Azure Blob Storage backend's settings (`[record.multimedia.azblob]`).
    pub azblob: AzblobConfig,
    /// The Google Cloud Storage backend's settings (`[record.multimedia.gcs]`).
    pub gcs: GcsConfig,
}

impl Default for MultimediaConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: ByteSize::from_kib(256),
            backend: Backend::S3,
            max_concurrent_requests: 64,
            request_timeout: Duration::from_secs(30),
            part_size: ByteSize::from_mib(8),
            part_concurrency: 2,
            orphan_grace: Duration::from_hours(1),
            s3: S3Config::default(),
            azblob: AzblobConfig::default(),
            gcs: GcsConfig::default(),
        }
    }
}

/// The storage service `[record.multimedia]` stores blobs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// An S3-compatible object store (AWS S3, MinIO, SeaweedFS and others),
    /// configured by `[record.multimedia.s3]`.
    S3,
    /// Azure Blob Storage, or Azurite, configured by
    /// `[record.multimedia.azblob]`.
    Azblob,
    /// Google Cloud Storage over its JSON API, configured by
    /// `[record.multimedia.gcs]`.
    Gcs,
}

/// `[record.multimedia.s3]`: how the S3 backend is reached.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct S3Config {
    /// S3-compatible endpoint URL (e.g. a SeaweedFS S3 gateway in dev/test, or
    /// a MinIO endpoint). `None` uses the AWS endpoint of `region`. Any
    /// `userinfo` in it is masked in every rendering and never sent.
    /// An `http://` URL is plain HTTP, which a dev SeaweedFS speaks; a
    /// `production` deployment names it as a gap.
    pub url: Option<SecretUrl>,
    /// Target bucket for content-addressed blobs.
    pub bucket: String,
    /// AWS region (S3 requires one even for non-AWS endpoints).
    pub region: String,
    /// Access key id. `None` (with `secret_access_key` also `None`) sends the
    /// requests unsigned, the mode a keyless dev SeaweedFS accepts.
    pub access_key_id: Option<String>,
    /// Secret access key (paired with `access_key_id`); never rendered.
    pub secret_access_key: Option<Secret>,
    /// File-based indirection for [`Self::secret_access_key`] (K8s/Docker
    /// secrets). Exactly one of the pair may be set; the loader reads and trims
    /// the file.
    pub secret_access_key_file: Option<PathBuf>,
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            url: None,
            bucket: "openehr-multimedia".to_owned(),
            region: "us-east-1".to_owned(),
            access_key_id: None,
            secret_access_key: None,
            secret_access_key_file: None,
        }
    }
}

/// `[record.multimedia.azblob]`: how the Azure Blob Storage backend is
/// reached.
///
/// Requests are signed with the account's shared key, or carry a shared
/// access signature, or go unsigned when neither is set.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct AzblobConfig {
    /// The blob service endpoint. `None` uses
    /// `https://<account_name>.blob.core.windows.net`; Azurite takes its
    /// path-style form, `http://azurite:10000/<account_name>`. Any `userinfo`
    /// in it is masked in every rendering and never sent.
    pub url: Option<SecretUrl>,
    /// The container the content-addressed blobs live in.
    pub container: String,
    /// The storage account. Required with `account_key`, and names the
    /// endpoint when `url` is unset.
    pub account_name: Option<String>,
    /// The storage account key, base64 as the Azure portal shows it; never
    /// rendered. At most one of `account_key` and `sas_token`.
    pub account_key: Option<Secret>,
    /// File-based indirection for [`Self::account_key`] (K8s/Docker secrets).
    /// Exactly one of the pair may be set; the loader reads and trims the file.
    pub account_key_file: Option<PathBuf>,
    /// A shared access signature granting the container's read, write, delete
    /// and list permissions; never rendered.
    pub sas_token: Option<Secret>,
    /// File-based indirection for [`Self::sas_token`]. Exactly one of the pair
    /// may be set; the loader reads and trims the file.
    pub sas_token_file: Option<PathBuf>,
}

impl Default for AzblobConfig {
    fn default() -> Self {
        Self {
            url: None,
            container: "openehr-multimedia".to_owned(),
            account_name: None,
            account_key: None,
            account_key_file: None,
            sas_token: None,
            sas_token_file: None,
        }
    }
}

/// How `[record.multimedia.azblob]` authorizes its requests.
#[derive(Debug, Clone, Copy)]
pub enum AzblobAuth<'a> {
    /// Neither a key nor a signature is set: requests go unsigned.
    Anonymous,
    /// Signed with the account's shared key.
    SharedKey {
        /// The storage account.
        account_name: &'a str,
        /// Its key.
        account_key: &'a Secret,
    },
    /// Authorized by a shared access signature.
    SasToken(&'a Secret),
}

impl AzblobConfig {
    /// The endpoint the client connects to: `url`, or the Azure endpoint of
    /// `account_name`.
    ///
    /// # Errors
    /// [`EndpointError`] for a `url` that is blank, not absolute or not
    /// `http`/`https`, or when neither `url` nor `account_name` is set.
    pub fn endpoint_url(&self) -> Result<Url, EndpointError> {
        const KEY: &str = "record.multimedia.azblob.url";
        if let Some(url) = parse_endpoint(KEY, self.url.as_ref())? {
            return Ok(url);
        }
        let account = self
            .account_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or(EndpointError::Missing {
                key: KEY,
                fallback: "record.multimedia.azblob.account_name",
            })?;
        let derived = format!("https://{account}.blob.core.windows.net");
        Url::parse(&derived).map_err(|reason| EndpointError::NotAbsolute {
            key: KEY,
            shown: derived,
            reason,
        })
    }

    /// How the requests are authorized.
    ///
    /// # Errors
    /// The refusal, naming its keys, when both `account_key` and `sas_token`
    /// are set, or `account_key` is set without `account_name`.
    pub fn auth(&self) -> Result<AzblobAuth<'_>, String> {
        match (&self.account_key, &self.sas_token) {
            (Some(_), Some(_)) => Err("set only one of record.multimedia.azblob.account_key / \
                                       sas_token"
                .to_owned()),
            (Some(account_key), None) => match self.account_name.as_deref() {
                Some(account_name) if !account_name.trim().is_empty() => {
                    Ok(AzblobAuth::SharedKey {
                        account_name: account_name.trim(),
                        account_key,
                    })
                }
                _ => Err("record.multimedia.azblob.account_key needs \
                          record.multimedia.azblob.account_name, the account it belongs to"
                    .to_owned()),
            },
            (None, Some(token)) => Ok(AzblobAuth::SasToken(token)),
            (None, None) => Ok(AzblobAuth::Anonymous),
        }
    }
}

/// `[record.multimedia.gcs]`: how the Google Cloud Storage backend is reached.
///
/// Requests are authorized by the service account key, or go unsigned when it
/// is unset, the mode an emulator such as fake-gcs-server accepts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct GcsConfig {
    /// The JSON API endpoint. `None` uses `https://storage.googleapis.com`.
    /// Any `userinfo` in it is masked in every rendering and never sent.
    pub url: Option<SecretUrl>,
    /// The bucket the content-addressed blobs live in.
    pub bucket: String,
    /// The service account key: the JSON document Google Cloud issues for a
    /// service account; never rendered.
    pub credential: Option<Secret>,
    /// File-based indirection for [`Self::credential`], the path of the key
    /// file as downloaded. Exactly one of the pair may be set; the loader reads
    /// and trims the file.
    pub credential_file: Option<PathBuf>,
}

impl Default for GcsConfig {
    fn default() -> Self {
        Self {
            url: None,
            bucket: "openehr-multimedia".to_owned(),
            credential: None,
            credential_file: None,
        }
    }
}

impl GcsConfig {
    /// Parses [`Self::url`]; `None` when the key is absent.
    ///
    /// # Errors
    /// [`EndpointError`] for a blank value, a value that is not an absolute
    /// URL, or a scheme other than `http`/`https`.
    pub fn endpoint_url(&self) -> Result<Option<Url>, EndpointError> {
        parse_endpoint("record.multimedia.gcs.url", self.url.as_ref())
    }

    /// The refusal of a [`Self::credential`] that is not a Google Cloud
    /// credential file (a JSON object naming its `type`), which would otherwise
    /// boot clean and fail the first request; the message never quotes the key.
    #[must_use]
    pub fn credential_error(&self) -> Option<String> {
        /// The one member every Google Cloud credential file carries.
        #[derive(Deserialize)]
        struct CredentialFile {
            #[serde(rename = "type")]
            _kind: String,
        }
        let key = self.credential.as_ref()?;
        serde_json::from_str::<CredentialFile>(key.expose())
            .err()
            .map(|_| {
                "record.multimedia.gcs.credential is not a Google Cloud credential file (a JSON \
                 object naming its type); give the service account key file as Google Cloud \
                 issues it"
                    .to_owned()
            })
    }
}

impl MultimediaConfig {
    /// Whether the configuration names a store at all: externalization on,
    /// or the backend's location left in place to read already-offloaded
    /// blobs back (an S3 `url`, an Azure `url` or `account_name`, a GCS `url`
    /// or `credential`).
    #[must_use]
    pub fn names_a_store(&self) -> bool {
        self.enabled
            || match self.backend {
                Backend::S3 => self.s3.url.is_some(),
                Backend::Azblob => self.azblob.url.is_some() || self.azblob.account_name.is_some(),
                Backend::Gcs => self.gcs.url.is_some() || self.gcs.credential.is_some(),
            }
    }

    /// The bucket, or the Azure container, the configured backend stores
    /// blobs in.
    #[must_use]
    pub fn bucket(&self) -> &str {
        match self.backend {
            Backend::S3 => &self.s3.bucket,
            Backend::Azblob => &self.azblob.container,
            Backend::Gcs => &self.gcs.bucket,
        }
    }

    /// The `url` key of the configured backend, for messages.
    #[must_use]
    pub const fn url_key(&self) -> &'static str {
        match self.backend {
            Backend::S3 => "record.multimedia.s3.url",
            Backend::Azblob => "record.multimedia.azblob.url",
            Backend::Gcs => "record.multimedia.gcs.url",
        }
    }

    /// Whether the store is reached over plain HTTP: an `http://` `url` of the
    /// configured backend, which a dev SeaweedFS or an emulator speaks.
    #[must_use]
    pub fn allows_http(&self) -> bool {
        let url = match self.backend {
            Backend::S3 => self.s3.url.as_ref(),
            Backend::Azblob => self.azblob.url.as_ref(),
            Backend::Gcs => self.gcs.url.as_ref(),
        };
        url.is_some_and(|url| url.expose().trim_start().starts_with("http://"))
    }

    /// Every refusal of the configured backend's endpoint and credentials,
    /// each naming its key.
    #[must_use]
    pub fn backend_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let endpoint = match self.backend {
            Backend::S3 => self.s3.endpoint_url().map(drop),
            Backend::Azblob => {
                if let Err(refused) = self.azblob.auth() {
                    errors.push(refused);
                }
                self.azblob.endpoint_url().map(drop)
            }
            Backend::Gcs => {
                errors.extend(self.gcs.credential_error());
                self.gcs.endpoint_url().map(drop)
            }
        };
        if let Err(refused) = endpoint {
            errors.push(refused.to_string());
        }
        errors
    }
}

/// Why an object store endpoint key was refused.
///
/// Every message names its key and quotes the endpoint only through
/// [`mask_userinfo`], so no refusal carries a credential.
#[derive(Debug, thiserror::Error)]
pub enum EndpointError {
    /// The key is set to a blank string.
    #[error(
        "{key} is set but empty; give an absolute http or https URL, or remove the key to use \
         the backend's default endpoint"
    )]
    Empty {
        /// The key.
        key: &'static str,
    },
    /// The value does not parse as an absolute URL.
    #[error("{key} {shown:?} is not an absolute URL: {reason}")]
    NotAbsolute {
        /// The key.
        key: &'static str,
        /// The endpoint, `userinfo` masked.
        shown: String,
        /// The parse failure.
        reason: url::ParseError,
    },
    /// The value parses, but its scheme is neither `http` nor `https`.
    #[error(
        "{key} {shown:?} has scheme {scheme:?}; an object store endpoint must be http or https \
         (did you mean \"http://{shown}\"?)"
    )]
    NotHttp {
        /// The key.
        key: &'static str,
        /// The endpoint, `userinfo` masked.
        shown: String,
        /// The scheme found.
        scheme: String,
    },
    /// Neither the key nor the key that would derive the endpoint is set.
    #[error("{key} is unset and so is {fallback}, so no endpoint is named; set one of them")]
    Missing {
        /// The key.
        key: &'static str,
        /// The key the default endpoint is derived from.
        fallback: &'static str,
    },
}

/// Parses an endpoint key into the absolute `http`/`https` URL a client
/// connects to; `None` when the key is absent.
///
/// The one validation of every backend's `url`: boot validation and the
/// object-store construction both call it. `seaweedfs:8333` parses as a URL
/// (scheme `seaweedfs`, path `8333`), so the scheme is judged on top of the
/// syntax.
fn parse_endpoint(
    key: &'static str,
    endpoint: Option<&SecretUrl>,
) -> Result<Option<Url>, EndpointError> {
    let Some(endpoint) = endpoint else {
        return Ok(None);
    };
    let trimmed = endpoint.expose().trim();
    if trimmed.is_empty() {
        return Err(EndpointError::Empty { key });
    }
    let url = Url::parse(trimmed).map_err(|reason| EndpointError::NotAbsolute {
        key,
        shown: mask_userinfo(trimmed),
        reason,
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(EndpointError::NotHttp {
            key,
            shown: mask_userinfo(trimmed),
            scheme: url.scheme().to_owned(),
        });
    }
    Ok(Some(url))
}

impl S3Config {
    /// Whether the client sends unsigned requests (no credentials given).
    #[must_use]
    pub fn is_anonymous(&self) -> bool {
        self.access_key_id.is_none() && self.secret_access_key.is_none()
    }

    /// Parses [`Self::url`] into the absolute `http`/`https` URL the S3
    /// client connects to; `None` when the key is absent.
    ///
    /// # Errors
    /// [`EndpointError`] for a blank value, a value that is not an absolute
    /// URL, or a scheme other than `http`/`https`.
    pub fn endpoint_url(&self) -> Result<Option<Url>, EndpointError> {
        parse_endpoint("record.multimedia.s3.url", self.url.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5957: with offload enabled a zero grace would let the sweep take a
    /// blob a running commit has just uploaded, so the engine refuses it; a
    /// store that only reads old blobs back has no upload to protect.
    #[cfg(feature = "multimedia")]
    #[test]
    fn a_zero_orphan_grace_is_refused_while_offload_is_enabled() {
        use ferroehr_ext::multimedia::MultimediaError;

        let with = |enabled: bool, grace: u64| MultimediaConfig {
            enabled,
            orphan_grace: Duration::from_secs(grace),
            s3: S3Config {
                url: Some(SecretUrl::new("http://127.0.0.1:9")),
                ..S3Config::default()
            },
            ..MultimediaConfig::default()
        };
        let build = |cfg: &MultimediaConfig| crate::extensions::multimedia::engine_from_config(cfg);
        assert!(
            matches!(
                build(&with(true, 0)),
                Err(MultimediaError::Config(message)) if message.contains("orphan_grace")
            ),
            "a zero grace with offload enabled is refused by name"
        );
        assert!(
            matches!(build(&with(true, 1)), Ok(Some(_))),
            "one second builds"
        );
        assert!(
            matches!(build(&with(false, 0)), Ok(Some(_))),
            "a read-back store never fails the start"
        );
    }

    /// Every refusal of a malformed endpoint carrying `userinfo` keeps the
    /// password out of its message, and an absent or absolute endpoint passes.
    #[test]
    fn endpoint_refusals_never_quote_userinfo() {
        let with = |endpoint: &str| S3Config {
            url: Some(SecretUrl::new(endpoint)),
            ..S3Config::default()
        };
        for bad in ["", "   ", "seaweedfs:8333", "/bucket"] {
            assert!(with(bad).endpoint_url().is_err(), "{bad:?} must be refused");
        }
        for leaky in [
            "ftp://user:hunter2@s3.example",
            "s3://user:hunter2@s3.example/bucket",
            "https://user:hunter2@[::1",
        ] {
            let err = with(leaky).endpoint_url().expect_err("refused");
            assert!(!err.to_string().contains("hunter2"), "{err}");
            assert!(!format!("{err:?}").contains("hunter2"), "{err:?}");
        }
        assert!(matches!(S3Config::default().endpoint_url(), Ok(None)));
        let url = with("https://user:hunter2@s3.example")
            .endpoint_url()
            .expect("an absolute https endpoint parses")
            .expect("set");
        assert_eq!(url.host_str(), Some("s3.example"));
    }

    #[test]
    fn default_is_disabled_with_256kib_threshold() {
        let c = MultimediaConfig::default();
        assert!(!c.enabled);
        assert_eq!(c.threshold, ByteSize::from_kib(256));
        assert_eq!(c.backend, Backend::S3);
        assert_eq!(c.s3.bucket, "openehr-multimedia");
        assert!(c.s3.is_anonymous());
        assert!(!c.names_a_store());
    }

    /// The Azure endpoint is `url`, else the one `account_name` names, and
    /// with neither the refusal names both keys.
    #[test]
    fn the_azure_endpoint_is_the_url_or_the_account_endpoint() {
        let with = |url: Option<&str>, account: Option<&str>| AzblobConfig {
            url: url.map(SecretUrl::new),
            account_name: account.map(str::to_owned),
            ..AzblobConfig::default()
        };
        let url = with(Some("http://azurite:10000/acct"), None)
            .endpoint_url()
            .expect("an absolute url");
        assert_eq!(url.as_str(), "http://azurite:10000/acct");
        let url = with(None, Some("acct")).endpoint_url().expect("derived");
        assert_eq!(url.as_str(), "https://acct.blob.core.windows.net/");
        let missing = with(None, None)
            .endpoint_url()
            .expect_err("refused")
            .to_string();
        assert!(
            missing.contains("record.multimedia.azblob.url")
                && missing.contains("record.multimedia.azblob.account_name"),
            "{missing}"
        );
        let leaky = with(Some("ftp://user:hunter2@host/acct"), None)
            .endpoint_url()
            .expect_err("refused")
            .to_string();
        assert!(leaky.contains("record.multimedia.azblob.url") && !leaky.contains("hunter2"));
    }

    /// The Azure credentials: none is anonymous, a key needs its account, and
    /// a key and a SAS token together are refused by name.
    #[test]
    fn the_azure_credentials_are_one_of_key_token_or_none() {
        let key = Some(Secret::new("a2V5"));
        let token = Some(Secret::new("sv=1&sig=x"));
        let with =
            |account: Option<&str>, key: Option<Secret>, token: Option<Secret>| AzblobConfig {
                account_name: account.map(str::to_owned),
                account_key: key,
                sas_token: token,
                ..AzblobConfig::default()
            };
        assert!(matches!(
            with(None, None, None).auth(),
            Ok(AzblobAuth::Anonymous)
        ));
        assert!(matches!(
            with(None, None, token.clone()).auth(),
            Ok(AzblobAuth::SasToken(_))
        ));
        assert!(matches!(
            with(Some("acct"), key.clone(), None).auth(),
            Ok(AzblobAuth::SharedKey {
                account_name: "acct",
                ..
            })
        ));
        let keyless = with(None, key.clone(), None).auth().expect_err("refused");
        assert!(keyless.contains("account_name"), "{keyless}");
        let both = with(Some("acct"), key, token).auth().expect_err("refused");
        assert!(
            both.contains("account_key") && both.contains("sas_token"),
            "{both}"
        );
    }

    /// A GCS credential that is not a credential file is refused without
    /// quoting it.
    #[test]
    fn a_gcs_credential_must_be_a_json_object() {
        let with = |key: Option<&str>| GcsConfig {
            credential: key.map(Secret::new),
            ..GcsConfig::default()
        };
        assert!(with(None).credential_error().is_none());
        assert!(
            with(Some(r#"{"type":"service_account"}"#))
                .credential_error()
                .is_none()
        );
        for bad in ["hunter2", "[1]", "\"hunter2\"", r#"{"key":"hunter2"}"#] {
            let refused = with(Some(bad)).credential_error().expect("refused");
            assert!(
                refused.contains("record.multimedia.gcs.credential")
                    && !refused.contains("hunter2"),
                "{refused}"
            );
        }
    }

    /// Each backend's table decides the bucket, the plain-HTTP judgement, the
    /// read-back store and the boot refusals.
    #[test]
    fn the_backend_choice_selects_its_own_table() {
        let mut c = MultimediaConfig {
            backend: Backend::Azblob,
            azblob: AzblobConfig {
                url: Some(SecretUrl::new("http://azurite:10000/acct")),
                container: "media".to_owned(),
                ..AzblobConfig::default()
            },
            s3: S3Config {
                url: Some(SecretUrl::new("https://s3.example")),
                ..S3Config::default()
            },
            ..MultimediaConfig::default()
        };
        assert_eq!(c.bucket(), "media");
        assert!(c.allows_http());
        assert!(c.names_a_store());
        assert_eq!(c.backend_errors(), Vec::<String>::new());
        c.backend = Backend::Gcs;
        assert_eq!(c.bucket(), "openehr-multimedia");
        assert!(!c.allows_http());
        assert!(!c.names_a_store(), "an unset GCS table names no store");
        c.gcs.url = Some(SecretUrl::new("seaweedfs:8333"));
        let refused = c.backend_errors();
        assert!(
            refused
                .iter()
                .any(|e| e.contains("record.multimedia.gcs.url")),
            "{refused:?}"
        );
        assert_eq!(c.url_key(), "record.multimedia.gcs.url");
    }
}
