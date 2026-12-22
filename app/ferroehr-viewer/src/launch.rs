// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART EHR launch of a configured app from a patient's record,
//! through FerroSMART's EHR launch API.
//!
//! SMART App Launch 2.2.0 fixes only the last step of an EHR launch: the
//! EHR opens the app's launch URL with `iss` and `launch`, "an opaque handle
//! to the EHR context" (Launch App: EHR Launch, Request). It defines no way
//! for the EHR to hand the authorization server that context, so FerroSMART
//! takes it at its own API, the `launch_registration_endpoint` its discovery
//! document names: a form in which the EHR authenticates with its
//! `private_key_jwt` client assertion as at the token endpoint and names the
//! app, the base and the context, answered `201` with `{"launch",
//! "expires_in"}` (FerroSMART `docs/architecture.md` §13.6 item 3). The
//! viewer is that EHR client under the identity it signs its users in with
//! (`[oidc]`), whose registration lists `system/launch.c` among its scopes.
//! No openEHR spec governs this: our own design.

use ferrohealth_config::units::Duration;
use ferrohealth_session::config::oidc::OidcSection;
use ferrohealth_smart::client::PresentedTls;
use ferrohealth_smart::client::assertion::{ASSERTION_TYPE, AssertionError, AssertionKey};
use ferrohealth_smart::config::{ServerTls, TlsBuilder};
use ferrohealth_smart::jws::algorithm::Algorithm;
use serde::{Deserialize, Serialize};

/// The `typ` of the client assertion the viewer sends: RFC 10070 §4's
/// explicit type, which FerroSMART takes beside SMART's `JWT`.
const ASSERTION_TYP: &str = "client-authentication+jwt";

/// `[launch]`: the SMART apps a patient's record launches. No app offers no
/// launch.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LaunchSection {
    /// The base an app gets as `iss`: the CDR's public openEHR base, one
    /// `[[ferrosmart.resource]]` of FerroSMART.
    pub resource: String,
    /// The EHR subject namespaces whose subject id is a FHIR `Patient` id,
    /// sent as `patient` beside `ehrId`.
    pub patient_namespaces: Vec<String>,
    /// How long one request to FerroSMART may take.
    pub timeout: Duration,
    /// The apps a record offers to launch, in this order.
    pub app: Vec<LaunchApp>,
}

impl Default for LaunchSection {
    fn default() -> Self {
        Self {
            resource: String::new(),
            patient_namespaces: Vec::new(),
            // NOTE: no specification governs this: our own design; one form post to a server
            // beside the viewer answers in well under ten seconds.
            timeout: Duration::from_secs(10),
            app: Vec::new(),
        }
    }
}

/// `[[launch.app]]`: one SMART app, a FerroSMART client of the
/// `authorization_code` grant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LaunchApp {
    /// The name the record's menu draws.
    pub name: String,
    /// The app's `client_id` at FerroSMART, sent as `app_client_id`.
    pub client_id: String,
    /// The app's registered launch URL, which the browser opens with `iss`
    /// and `launch`.
    pub launch_url: String,
}

/// A `[launch]` section the viewer cannot start with.
#[derive(Debug, thiserror::Error)]
pub enum LaunchConfigError {
    /// Apps are listed and no `[oidc]` names the client that launches them.
    #[error("launch.app needs [oidc]: the viewer launches as the client it signs users in with")]
    NoProvider,
    /// A key the launch needs is empty.
    #[error("{0} is required when launch.app lists an app")]
    Missing(&'static str),
    /// A URL of the section is no absolute `http` or `https` URL.
    #[error("{key} `{value}` is no absolute http or https URL")]
    Url {
        /// The key.
        key: &'static str,
        /// The value as configured.
        value: String,
    },
    /// Two apps name the same `client_id`.
    #[error("launch.app names the client `{0}` twice")]
    DuplicateApp(String),
    /// The key file could not be read.
    #[error("oidc.private_key_file could not be read")]
    KeyFile(#[source] std::io::Error),
    /// The key is no key the assertion can be signed with.
    #[error("the [oidc] key signs no client assertion")]
    Key(#[source] AssertionError),
    /// The key signs with none of ML-DSA, RS384 and ES384.
    #[error("the [oidc] key signs with {0}; a launch is signed with ML-DSA, RS384 or ES384")]
    Algorithm(Algorithm),
    /// The connection to FerroSMART could not be built.
    #[error("the connection to FerroSMART could not be built")]
    Client(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// A launch that did not get its `launch` value.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    /// The post named an app `[launch]` does not list.
    #[error("no configured app has this client id")]
    UnknownApp,
    /// The client assertion could not be signed.
    #[error("the client assertion could not be signed")]
    Assertion(#[source] AssertionError),
    /// FerroSMART could not be reached, or its answer not read.
    #[error("FerroSMART could not be reached")]
    Unreachable(#[source] reqwest::Error),
    /// FerroSMART refused the launch with an RFC 6749 §5.2 error.
    #[error("FerroSMART answered {status} {error}")]
    Refused {
        /// The status it answered.
        status: http::StatusCode,
        /// The `error` code, empty when its body named none.
        error: String,
    },
    /// FerroSMART answered `201` with a body that is no launch.
    #[error("FerroSMART's answer carries no launch value")]
    Answer(#[source] serde_json::Error),
    /// FerroSMART's discovery document answered no
    /// `launch_registration_endpoint` the viewer may post to.
    #[error("FerroSMART's discovery document names no usable launch_registration_endpoint")]
    NoEndpoint,
}

/// The form of `POST {issuer}/launch`: the client assertion as at the token
/// endpoint, the app, the base and the context.
struct LaunchForm<'a> {
    /// The assertion type, RFC 7523 §2.2.
    client_assertion_type: &'a str,
    /// The viewer's signed assertion.
    client_assertion: &'a str,
    /// The app launched.
    app_client_id: &'a str,
    /// The base the app gets as `iss`.
    resource: &'a str,
    /// The EHR on screen, sent as `ehrId`.
    ehr_id: &'a str,
    /// The FHIR `Patient` id of its subject, for a configured namespace.
    patient: Option<&'a str>,
    /// Always `false`: the viewer shows whose record it is.
    need_patient_banner: bool,
}

impl LaunchForm<'_> {
    /// The form as its `application/x-www-form-urlencoded` body, its
    /// parameters in field order and `patient` only when there is one.
    fn encoded(&self) -> String {
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        body.append_pair("client_assertion_type", self.client_assertion_type)
            .append_pair("client_assertion", self.client_assertion)
            .append_pair("app_client_id", self.app_client_id)
            .append_pair("resource", self.resource)
            .append_pair("ehrId", self.ehr_id);
        if let Some(patient) = self.patient {
            body.append_pair("patient", patient);
        }
        body.append_pair(
            "need_patient_banner",
            if self.need_patient_banner {
                "true"
            } else {
                "false"
            },
        );
        body.finish()
    }
}

impl std::fmt::Debug for LaunchForm<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchForm")
            .field("app_client_id", &self.app_client_id)
            .finish_non_exhaustive()
    }
}

/// The member of FerroSMART's discovery document that names its launch API.
#[derive(Deserialize)]
struct Discovered {
    /// The endpoint.
    launch_registration_endpoint: String,
}

/// The answer of `POST {issuer}/launch`.
#[derive(Deserialize)]
struct Registered {
    /// The `launch` value.
    launch: String,
}

/// The RFC 6749 §5.2 body of a refusal, its code alone.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Refusal {
    /// The error code.
    error: String,
}

/// The EHR whose context a launch carries.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The EHR's id, sent as `ehrId`.
    pub ehr_id: &'a str,
    /// The `EHR_STATUS` subject, its id and namespace, when it names one.
    pub subject: Option<(&'a str, &'a str)>,
}

/// The viewer's EHR client at FerroSMART, built once from `[launch]` and
/// `[oidc]`.
#[derive(Clone)]
pub struct Launcher {
    /// The client of FerroSMART.
    client: reqwest::Client,
    /// The trust it presents, whose revocation check runs per origin.
    tls: PresentedTls,
    /// The key that signs the client assertion.
    key: AssertionKey,
    /// The issuer identifier, the assertion's `aud`.
    issuer: String,
    /// `{issuer}/.well-known/smart-configuration`.
    discovery: url::Url,
    /// The `launch_registration_endpoint` it names, read once.
    endpoint: std::sync::Arc<tokio::sync::OnceCell<url::Url>>,
    /// The viewer's `client_id`.
    client_id: String,
    /// The base the apps get as `iss`.
    resource: String,
    /// The namespaces whose subject is sent as `patient`.
    patient_namespaces: Vec<String>,
    /// The apps, each with its parsed launch URL.
    apps: Vec<(LaunchApp, url::Url)>,
}

impl std::fmt::Debug for Launcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Launcher")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("apps", &self.apps.len())
            .finish_non_exhaustive()
    }
}

/// Parses `value`, the `key` of the section, as an absolute `http` or
/// `https` URL.
fn web_url(key: &'static str, value: &str) -> Result<url::Url, LaunchConfigError> {
    let refused = || LaunchConfigError::Url {
        key,
        value: value.to_owned(),
    };
    let url = url::Url::parse(value).map_err(|_unparsed| refused())?;
    if matches!(url.scheme(), "http" | "https") && url.has_host() {
        Ok(url)
    } else {
        Err(refused())
    }
}

/// The checked apps of `section`, each with its launch URL.
fn apps_of(section: &LaunchSection) -> Result<Vec<(LaunchApp, url::Url)>, LaunchConfigError> {
    let mut apps: Vec<(LaunchApp, url::Url)> = Vec::with_capacity(section.app.len());
    for app in &section.app {
        if app.name.is_empty() {
            return Err(LaunchConfigError::Missing("launch.app.name"));
        }
        if app.client_id.is_empty() {
            return Err(LaunchConfigError::Missing("launch.app.client_id"));
        }
        if apps.iter().any(|(seen, _)| seen.client_id == app.client_id) {
            return Err(LaunchConfigError::DuplicateApp(app.client_id.clone()));
        }
        let url = web_url("launch.app.launch_url", &app.launch_url)?;
        apps.push((app.clone(), url));
    }
    Ok(apps)
}

/// The key the `[oidc]` client signs its assertions with.
fn key_of(oidc: &OidcSection) -> Result<AssertionKey, LaunchConfigError> {
    let pem = match (&oidc.private_key, &oidc.private_key_file) {
        (Some(key), _) => key.expose().as_bytes().to_vec(),
        (None, Some(path)) => std::fs::read(path).map_err(LaunchConfigError::KeyFile)?,
        (None, None) => return Err(LaunchConfigError::Missing("oidc.private_key_file")),
    };
    let key =
        AssertionKey::from_pem(&pem, None, oidc.kid.clone()).map_err(LaunchConfigError::Key)?;
    // NOTE: SMART App Launch 2.2.0, Client Authentication: Asymmetric: a server SHALL
    // support RS384 and ES384 and may support others; FerroSMART also takes ML-DSA (RFC 9964).
    if key.algorithm().is_ml_dsa() || matches!(key.algorithm(), Algorithm::Rs384 | Algorithm::Es384)
    {
        Ok(key)
    } else {
        Err(LaunchConfigError::Algorithm(key.algorithm()))
    }
}

impl Launcher {
    /// The launcher `section` and `oidc` describe, or `None` when `section`
    /// lists no app and the viewer offers no launch.
    ///
    /// # Errors
    ///
    /// [`LaunchConfigError`] for apps with no `[oidc]`, an `[oidc]` with no
    /// key or a key of another algorithm, an empty or relative `resource`, an
    /// app with no name, no client or no absolute launch URL, two apps
    /// naming one client, or a connection that cannot be built.
    pub fn from_sections(
        section: &LaunchSection,
        oidc: Option<&OidcSection>,
    ) -> Result<Option<Self>, LaunchConfigError> {
        if section.app.is_empty() {
            return Ok(None);
        }
        let oidc = oidc.ok_or(LaunchConfigError::NoProvider)?;
        if section.resource.is_empty() {
            return Err(LaunchConfigError::Missing("launch.resource"));
        }
        web_url("launch.resource", &section.resource)?;
        let apps = apps_of(section)?;
        let issuer = oidc.issuer.expose().to_owned();
        let discovery = web_url(
            "oidc.issuer",
            &format!(
                "{}/.well-known/smart-configuration",
                issuer.trim_end_matches('/')
            ),
        )?;
        let key = key_of(oidc)?;
        let tls = ServerTls
            .build("oidc.tls", &oidc.tls, &[])
            .map_err(LaunchConfigError::Client)?;
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(rustls::ClientConfig::clone(tls.config()))
            .timeout(std::time::Duration::from_millis(
                section.timeout.as_millis(),
            ))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| LaunchConfigError::Client(Box::new(e)))?;
        Ok(Some(Self {
            client,
            tls,
            key,
            issuer,
            discovery,
            endpoint: std::sync::Arc::default(),
            client_id: oidc.client_id.clone(),
            resource: section.resource.clone(),
            patient_namespaces: section.patient_namespaces.clone(),
            apps,
        }))
    }

    /// The apps a record offers, in configured order, as the page names them.
    #[must_use]
    pub fn offers(&self) -> Vec<Offer> {
        self.apps
            .iter()
            .map(|(app, _)| Offer {
                name: app.name.clone(),
                client_id: app.client_id.clone(),
            })
            .collect()
    }

    /// Registers `context` at FerroSMART for the app `app_client_id` and
    /// returns the app's launch URL with `iss` and the fresh `launch` value.
    ///
    /// The context is `ehrId` always, `patient` when the subject's namespace
    /// is one of `patient_namespaces`, and `need_patient_banner=false`, since
    /// the viewer already shows whose record it is (SMART App Launch 2.2.0,
    /// Launch context arrives with your `access_token`). The value is never
    /// logged.
    ///
    /// # Errors
    ///
    /// [`LaunchError::UnknownApp`] for an app `[launch]` does not list,
    /// [`LaunchError::Assertion`] when the assertion cannot be signed,
    /// [`LaunchError::Unreachable`] when FerroSMART cannot be reached,
    /// [`LaunchError::Refused`] for any answer but `201`,
    /// [`LaunchError::Answer`] for a `201` that carries no launch value, and
    /// [`LaunchError::NoEndpoint`] when FerroSMART's discovery document
    /// names no launch API.
    pub async fn launch(
        &self,
        app_client_id: &str,
        context: Context<'_>,
    ) -> Result<url::Url, LaunchError> {
        let (app, launch_url) = self
            .apps
            .iter()
            .find(|(app, _)| app.client_id == app_client_id)
            .ok_or(LaunchError::UnknownApp)?;
        let assertion = self
            .key
            .assertion(&self.client_id, &self.issuer, ASSERTION_TYP)
            .map_err(LaunchError::Assertion)?;
        let patient = context.subject.and_then(|(id, namespace)| {
            self.patient_namespaces
                .iter()
                .any(|configured| configured == namespace)
                .then_some(id)
        });
        let form = LaunchForm {
            client_assertion_type: ASSERTION_TYPE,
            client_assertion: &assertion,
            app_client_id: &app.client_id,
            resource: &self.resource,
            ehr_id: context.ehr_id,
            patient,
            need_patient_banner: false,
        };
        let launch = self.register(&form).await?;
        let mut url = launch_url.clone();
        url.query_pairs_mut()
            .append_pair("iss", &self.resource)
            .append_pair("launch", &launch);
        Ok(url)
    }

    /// The `launch_registration_endpoint` of FerroSMART's discovery
    /// document, read once and then kept.
    async fn endpoint(&self) -> Result<&url::Url, LaunchError> {
        self.endpoint
            .get_or_try_init(|| async {
                self.tls.clear(&self.discovery).await;
                let response = self
                    .client
                    .get(self.discovery.clone())
                    .header(http::header::ACCEPT, "application/json")
                    .send()
                    .await
                    .map_err(LaunchError::Unreachable)?;
                if response.status() != http::StatusCode::OK {
                    return Err(LaunchError::NoEndpoint);
                }
                let body = response.bytes().await.map_err(LaunchError::Unreachable)?;
                let discovered: Discovered =
                    serde_json::from_slice(&body).map_err(|_unread| LaunchError::NoEndpoint)?;
                // NOTE: RFC 8414 §2: an endpoint of the issuer is https, or http on a
                // loopback host, as the issuer itself.
                ferrohealth_smart::metadata::issuer_url(&discovered.launch_registration_endpoint)
                    .map_err(|_insecure| LaunchError::NoEndpoint)
            })
            .await
    }

    /// Posts `form` to FerroSMART's launch API and returns the `launch`
    /// value it answers.
    async fn register(&self, form: &LaunchForm<'_>) -> Result<String, LaunchError> {
        let endpoint = self.endpoint().await?;
        self.tls.clear(endpoint).await;
        let response = self
            .client
            .post(endpoint.clone())
            .header(http::header::ACCEPT, "application/json")
            .header(
                http::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form.encoded())
            .send()
            .await
            .map_err(LaunchError::Unreachable)?;
        let status = response.status();
        let body = response.bytes().await.map_err(LaunchError::Unreachable)?;
        if status != http::StatusCode::CREATED {
            // NOTE: RFC 9126 §2.3: a refusal is the RFC 6749 §5.2 body; a body that is none
            // still refuses, with the status alone.
            let refusal: Refusal = serde_json::from_slice(&body).unwrap_or_default();
            return Err(LaunchError::Refused {
                status,
                error: refusal.error,
            });
        }
        let registered: Registered = serde_json::from_slice(&body).map_err(LaunchError::Answer)?;
        Ok(registered.launch)
    }
}

/// One app a record offers to launch, as the page draws it: its name and
/// the client id its menu item posts, never its launch URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    /// The name the menu draws.
    pub name: String,
    /// The app's client id at FerroSMART.
    pub client_id: String,
}
