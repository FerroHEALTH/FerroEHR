// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDR's management surface, the CDR's own extension.
//!
//! It serves the full status (`GET {management}status`), the readiness with
//! each indicator's detail (`GET {management}health`) and the build
//! (`GET {management}info`). Each endpoint answers `404` until the deployment
//! opts it in, which the page draws as a setting and no fault.
//!
//! The repository's identity and counts come from the CDR's admin API below
//! its extensions.

use std::collections::BTreeMap;

use ferrohealth_health::document::Readiness;
use http::{Method, StatusCode};
use openehr_its::rest::client::{Client, ClientError, Request};
use serde::{Deserialize, Serialize};

use crate::cdr::{Cdr, CdrError, Credential, answered, decode};

/// The licence in force, as the full status names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Licence {
    /// `licensed` or `none`.
    pub state: String,
    /// The use the licence permits.
    #[serde(default, rename(deserialize = "use"))]
    pub permitted_use: Option<String>,
    /// Whom the licence names.
    #[serde(default)]
    pub licensee: Option<String>,
    /// The last day it is valid.
    #[serde(default, rename(deserialize = "not_after"))]
    pub not_after: Option<String>,
}

/// The deployment posture: the profile and the separations it has not made.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Posture {
    /// `sandbox` or `production`.
    pub profile: String,
    /// The separations not made and not accepted.
    pub gaps: Vec<String>,
    /// The separations not made and accepted by name.
    pub accepted: Vec<String>,
}

/// The support period of the release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Support {
    /// The day the release was cut.
    #[serde(default, rename(deserialize = "release_date"))]
    pub release_date: Option<String>,
    /// The month the commitment to publish fixes ends.
    #[serde(default, rename(deserialize = "support_ends"))]
    pub ends: Option<String>,
    /// `supported`, `ended` or `unreleased`.
    pub status: String,
}

/// The full status document.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullStatus {
    /// The server's release.
    #[serde(rename(deserialize = "server_version"))]
    pub server_version: String,
    /// The ITS-REST release it serves.
    #[serde(rename(deserialize = "openehr_rest_api_version"))]
    pub rest_api_version: String,
    /// When it answered.
    pub timestamp: String,
    /// The licence in force.
    pub licence: Licence,
    /// The deployment posture.
    pub deployment: Posture,
    /// The support period.
    pub support: Support,
}

/// The openEHR specification releases the build serves.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    /// ITS-REST.
    #[serde(rename(deserialize = "its_rest"))]
    pub its_rest: String,
    /// AQL.
    pub aql: String,
    /// The Reference Model.
    pub rm: String,
}

/// The build the CDR runs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    /// The release.
    pub version: String,
    /// The commit it was built from.
    #[serde(rename(deserialize = "git_sha"))]
    pub commit: String,
    /// When it was built.
    #[serde(rename(deserialize = "build_date"))]
    pub built: String,
    /// The compiler.
    pub rustc: String,
    /// The specification generation in force.
    #[serde(rename(deserialize = "spec_profile"))]
    pub spec_profile: String,
    /// The specification releases.
    pub spec: Spec,
}

impl Cdr {
    /// Reads the full status document (`GET {management}status`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn full_status(&self, credential: &Credential) -> Result<FullStatus, CdrError> {
        let request = Request::new(Method::GET, String::from("/status"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the build (`GET {management}info`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn build(&self, credential: &Credential) -> Result<Build, CdrError> {
        let request = Request::new(Method::GET, String::from("/info"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the readiness with each indicator's detail
    /// (`GET {management}health`), which answers `503` with the same
    /// document while the CDR is not ready.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `503`, and
    /// the errors of the call.
    pub async fn readiness(&self, credential: &Credential) -> Result<Readiness, CdrError> {
        let request = Request::new(Method::GET, String::from("/health"));
        match self
            .answer(&self.management, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer),
            // NOTE: the client classes every 5xx as a service failure; the 503 of
            // a CDR that is not ready carries the readiness document all the same.
            Err(CdrError::Call {
                source: ClientError::ServiceFailure { status, body, .. },
            }) if status == StatusCode::SERVICE_UNAVAILABLE => {
                serde_json::from_slice(body.raw()).map_err(|_unread| CdrError::Shape)
            }
            Err(error) => Err(error),
        }
    }

    /// Reads the readiness without any indicator's detail (`GET /health/readiness` on the CDR's
    /// origin), which the CDR always serves and which takes no credential.
    ///
    /// # Errors
    /// As [`Cdr::readiness`].
    pub async fn public_readiness(&self) -> Result<Readiness, CdrError> {
        self.tls.clear(&self.root).await;
        let health = self
            .root
            .join("/health/")
            .map_err(|_unjoined| CdrError::Call {
                source: ClientError::BaseUrl {
                    base: self.root.clone(),
                },
            })?;
        let client = Client::new(self.transport.clone(), health)
            .map_err(|source| CdrError::Call { source })?;
        match client
            .execute(Request::new(Method::GET, String::from("/readiness")))
            .await
        {
            Ok(answer) => decode(&answered(answer, StatusCode::OK)?),
            Err(ClientError::ServiceFailure { status, body, .. })
                if status == StatusCode::SERVICE_UNAVAILABLE =>
            {
                serde_json::from_slice(body.raw()).map_err(|_unread| CdrError::Shape)
            }
            Err(source) => Err(CdrError::Call { source }),
        }
    }
}

/// The `[api]` section of the CDR's configuration, read for the system id.
#[derive(Debug, Clone, Default, Deserialize)]
struct ApiSection {
    /// The system identifier, when set.
    #[serde(default)]
    system_id: Option<String>,
}

/// The `[deployment]` section of the CDR's configuration.
#[derive(Debug, Clone, Default, Deserialize)]
struct DeploymentSection {
    /// `sandbox` or `production`.
    #[serde(default)]
    profile: Option<String>,
}

/// The redacted effective configuration, read for the repository's identity.
#[derive(Debug, Clone, Default, Deserialize)]
struct Configuration {
    /// `[api]`.
    #[serde(default)]
    api: ApiSection,
    /// `[deployment]`.
    #[serde(default)]
    deployment: DeploymentSection,
}

/// The repository's identity as its configuration names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    /// The system identifier every version id carries, when set.
    pub system_id: Option<String>,
    /// The deployment profile, when the configuration names one.
    pub profile: Option<String>,
}

impl Cdr {
    /// Reads the repository's identity from the redacted effective
    /// configuration (`GET {ext}admin/config`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn identity(&self, credential: &Credential) -> Result<Identity, CdrError> {
        let request = Request::new(Method::GET, String::from("/admin/config"));
        let configuration: Configuration = decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(Identity {
            system_id: configuration.api.system_id,
            profile: configuration.deployment.profile,
        })
    }

    /// Counts what the EHR service's `report` names, `contribution` or
    /// `composition_version` (`GET {ext}admin/report/{report}/count`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn report_count(
        &self,
        credential: &Credential,
        report: Report,
    ) -> Result<u64, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("/admin/report/{}/count", report.segment()),
        );
        request.query("a_service", "Ehr");
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }
}

/// An admin count report over the EHR service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    /// The contributions.
    Contribution,
    /// The composition versions.
    CompositionVersion,
}

impl Report {
    /// The report's path segment.
    const fn segment(self) -> &'static str {
        match self {
            Self::Contribution => "contribution",
            Self::CompositionVersion => "composition_version",
        }
    }
}

/// The SMART service-discovery document the CDR serves, the parts the API
/// page shows (SMART App Launch 2.2.0, Conformance, Metadata).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    /// The authorization server that issues the CDR's tokens.
    pub issuer: String,
    /// The grant types it supports.
    #[serde(default, rename(deserialize = "grant_types_supported"))]
    pub grant_types: Vec<String>,
    /// The PKCE challenge methods it supports.
    #[serde(default, rename(deserialize = "code_challenge_methods_supported"))]
    pub challenge_methods: Vec<String>,
    /// The scopes it supports.
    #[serde(default, rename(deserialize = "scopes_supported"))]
    pub scopes: Vec<String>,
    /// The SMART capabilities.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

impl Cdr {
    /// Reads the SMART service-discovery document
    /// (`GET {root}.well-known/smart-configuration`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn discovery(&self, credential: &Credential) -> Result<Discovery, CdrError> {
        let request = Request::new(
            Method::GET,
            String::from("/.well-known/smart-configuration"),
        );
        decode(
            &self
                .answer(&self.root, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// The base paths of the CDR's interfaces, and the one address among them
    /// a browser can open.
    #[must_use]
    pub fn bases(&self) -> Bases {
        Bases {
            openehr: self.api.path().trim_end_matches('/').to_owned(),
            extensions: self.extensions.path().trim_end_matches('/').to_owned(),
            management: self.management.path().trim_end_matches('/').to_owned(),
            openapi: format!("{}{OPENAPI}", self.root.path()),
            // NOTE: a base that cannot take a relative path has nothing to link to.
            openapi_url: self
                .public_root
                .as_ref()
                .and_then(|root| root.join(OPENAPI).ok())
                .map(String::from),
        }
    }
}

/// The CDR's OpenAPI document, below its product root.
const OPENAPI: &str = "api-docs/openapi.json";

/// The base paths of the CDR's interfaces, as the viewer is configured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bases {
    /// The openEHR REST API.
    pub openehr: String,
    /// The CDR's extensions, its admin API among them.
    pub extensions: String,
    /// The management surface.
    pub management: String,
    /// The CDR's OpenAPI document.
    pub openapi: String,
    /// Where a browser opens that document, when `cdr.public_base_url` names
    /// the CDR's public address.
    pub openapi_url: Option<String>,
}

/// The names the management surface exports.
#[derive(Debug, Deserialize)]
struct MetricNames {
    /// Each base name, sorted.
    names: Vec<String>,
}

/// One sample of a metric: its labels and value.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Measurement {
    /// The labels, by name.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The value.
    pub value: f64,
}

/// One metric with its samples (`GET {management}metrics/{name}`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Metric {
    /// The base name.
    pub name: String,
    /// `counter`, `gauge`, `histogram` or `summary`, when the exposition says.
    #[serde(default, rename = "metric_type")]
    pub kind: Option<String>,
    /// The help text, when the exposition carries one.
    #[serde(default)]
    pub help: Option<String>,
    /// The samples.
    pub measurements: Vec<Measurement>,
}

impl Cdr {
    /// Reads the names of the metrics the management surface exports
    /// (`GET {management}metrics`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn metric_names(&self, credential: &Credential) -> Result<Vec<String>, CdrError> {
        let request = Request::new(Method::GET, String::from("/metrics"));
        let listed: MetricNames = decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(listed.names)
    }

    /// Reads each metric of `names` with its samples
    /// (`GET {management}metrics/{name}` per name).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the calls.
    pub async fn metrics(
        &self,
        credential: &Credential,
        names: &[String],
    ) -> Result<Vec<Metric>, CdrError> {
        let reads = names.iter().map(|name| self.metric(credential, name));
        futures::future::try_join_all(reads).await
    }

    /// Reads one metric with its samples (`GET {management}metrics/{name}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, a `404` for a
    /// name the CDR does not export, and the errors of the call.
    pub async fn metric(&self, credential: &Credential, name: &str) -> Result<Metric, CdrError> {
        let request = Request::new(Method::GET, format!("/metrics/{name}"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }
}

/// The CDR's log filter (`GET {management}loggers`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loggers {
    /// The filter in force.
    pub filter: String,
    /// The filter the CDR started with.
    #[serde(rename(deserialize = "boot_filter"))]
    pub boot: String,
}

/// The body that sets the log filter.
#[derive(Serialize)]
struct SetFilter<'a> {
    /// The directives.
    filter: &'a str,
}

impl Cdr {
    /// Reads the log filter in force and the one the CDR started with.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn loggers(&self, credential: &Credential) -> Result<Loggers, CdrError> {
        let request = Request::new(Method::GET, String::from("/loggers"));
        decode(
            &self
                .answer(&self.management, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Replaces the log filter with `filter` (`POST {management}loggers`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, a `400` for
    /// directives the CDR cannot parse, and the errors of the call.
    pub async fn set_loggers(&self, credential: &Credential, filter: &str) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, String::from("/loggers"));
        request
            .json_body(&SetFilter { filter }, None)
            .map_err(|source| CdrError::Call { source })?;
        self.answer(&self.management, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }

    /// Puts the boot filter back (`DELETE {management}loggers`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn reset_loggers(&self, credential: &Credential) -> Result<(), CdrError> {
        let request = Request::new(Method::DELETE, String::from("/loggers"));
        self.answer(&self.management, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::cdr::Cdr;
    use crate::config::Config;

    /// Where a browser opens the OpenAPI document of the CDR that `cdr`, the
    /// keys of `[cdr]`, names.
    fn document(cdr: &str) -> Option<String> {
        crate::viewer::install_tls_provider();
        let text = format!("[sign_in]\nbasic = true\n[cdr]\n{cdr}");
        let settings = Config::from_sources(Some(&text), &BTreeMap::new())
            .and_then(|config| config.resolve())
            .expect("the file is valid");
        Cdr::new(&settings.cdr)
            .expect("the client builds")
            .bases()
            .openapi_url
    }

    #[test]
    fn a_link_names_the_public_address_alone() {
        let internal = "base_url = \"http://ferroehr:8080/ferroehr/rest/\"\n";
        assert_eq!(None, document(internal));
        let public =
            format!("{internal}public_base_url = \"https://cdr.example.org/ferroehr/rest\"\n");
        assert_eq!(
            Some("https://cdr.example.org/ferroehr/rest/api-docs/openapi.json"),
            document(&public).as_deref()
        );
    }
}
