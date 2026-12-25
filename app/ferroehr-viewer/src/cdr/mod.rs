// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer's client of the FerroEHR CDR: its public ITS-REST surface and
//! the CDR's own extensions over HTTP, and nothing else.
//!
//! Every call goes through the `openehr-its` client, sent with the signed-in
//! user's own credential, so the CDR authorizes and logs the viewer's
//! requests exactly as it does any other client's. A refusal or a failure is
//! a typed [`CdrError`] carrying the CDR's status, never an empty answer, and
//! its body never reaches a log or the browser.

pub mod access_log;
pub mod access_policy;
pub mod access_review;
pub mod access_settings;
pub mod archetypes;
pub mod archive;
pub mod audit;
pub mod audit_delivery;
pub mod audit_record;
pub mod caller;
pub mod care;
pub mod care_edit;
pub mod care_write;
pub mod carried;
pub mod cohort;
pub mod compose;
pub mod composition;
pub mod compositions;
pub mod contribute;
pub mod contributions;
pub mod dashboard;
pub mod directory;
pub mod ehrs;
pub mod filed;
pub mod give;
pub mod grants;
pub mod identity;
pub mod integrity;
pub mod lifecycle;
pub mod marks;
pub mod membership;
pub mod parties;
pub mod party;
pub mod party_edit;
pub mod party_list;
pub mod party_name;
pub mod party_relate;
pub mod party_write;
pub mod patients;
pub mod policy_registers;
pub mod purpose;
pub mod query;
pub mod reach;
pub mod record;
pub mod record_subject;
pub mod registers;
pub mod repository;
pub mod retention;
pub mod server;
pub mod settings;
pub mod standing;
pub mod status;
pub mod stored;
pub mod stored_relationship;
pub mod subject;
pub mod tags;
pub mod template;
pub mod template_compositions;
pub mod templates;
pub mod terminology;
pub mod units;
pub mod work;

use std::net::IpAddr;

use ferrohealth_secret::secret::Secret;
use ferrohealth_smart::client::PresentedTls;
use http::{HeaderValue, Method, StatusCode};
use openehr_its::rest::client::{
    Answer, Client, ClientError, Credentials, ErrorBody, Request, ReqwestTransport,
};
use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use crate::config::CdrSettings;

/// How a user signed in, which every call to the CDR sends.
#[derive(Debug, Clone)]
enum SignedAs {
    /// The access token FerroSMART issued, sent as a bearer token.
    Bearer(Secret),
    /// A CDR account, sent with HTTP Basic (RFC 7617).
    Basic {
        /// The user name.
        username: String,
        /// The password, held in the family's redacting [`Secret`].
        password: Secret,
    },
}

/// The header that names the user's own address to the CDR, which believes it
/// from the viewer when its `[server] trusted_proxies` names the viewer and
/// `forwarded_header` is `x-forwarded-for`.
const FORWARDED_FOR: &str = "x-forwarded-for";

/// Who a call to the CDR is made as, and what they declare with it.
#[derive(Debug, Clone)]
pub struct Credential {
    signed_as: SignedAs,
    /// When the session that carries it began, in seconds since the Unix epoch.
    since: Option<i64>,
    /// The address their request to the viewer came from.
    address: IpAddr,
    /// The purpose of use the user chose for all they do.
    purpose: Option<String>,
    /// Why they open one record the CDR refused them.
    stated: Option<Stated>,
}

/// Why a user opens one record outside their care relationships: a purpose
/// of use and a reason in their own words, sent with the requests that name
/// that record and no other.
///
/// The reason may hold health data, so it stays on the server: its `Debug`
/// redacts it (GDPR Art. 5(1)(c) and (f)).
#[derive(Debug, Clone)]
pub struct Stated {
    /// The record.
    pub ehr_id: Uuid,
    /// The purpose of use, a code the CDR lists.
    pub purpose: String,
    /// The reason, as typed.
    pub reason: Secret,
}

impl Credential {
    /// The holder of an access token, at `address`.
    #[must_use]
    pub const fn bearer(token: Secret, address: IpAddr) -> Self {
        Self {
            signed_as: SignedAs::Bearer(token),
            since: None,
            address,
            purpose: None,
            stated: None,
        }
    }

    /// A CDR account, used at `address`.
    #[must_use]
    pub const fn basic(username: String, password: Secret, address: IpAddr) -> Self {
        Self {
            signed_as: SignedAs::Basic { username, password },
            since: None,
            address,
            purpose: None,
            stated: None,
        }
    }

    /// The same user in the session that began at `since`, in seconds since the
    /// Unix epoch.
    #[must_use]
    pub fn in_session(self, since: i64) -> Self {
        Self {
            since: Some(since),
            ..self
        }
    }

    /// The same user declaring `purpose` with every request, in place of the
    /// configured one.
    #[must_use]
    pub fn for_purpose(self, purpose: Option<String>) -> Self {
        Self { purpose, ..self }
    }

    /// Whether they state why they open a record.
    #[must_use]
    pub const fn states_a_reason(&self) -> bool {
        self.stated.is_some()
    }

    /// The same user stating why they open one record.
    #[must_use]
    pub fn stating(self, stated: Option<Stated>) -> Self {
        Self { stated, ..self }
    }

    /// The user's address as the CDR reads it, `None` where the connection
    /// names no peer.
    fn forwarded_for(&self) -> Option<HeaderValue> {
        (!self.address.is_unspecified())
            .then(|| HeaderValue::try_from(self.address.to_string()).ok())
            .flatten()
    }

    fn credentials(&self) -> Credentials {
        match &self.signed_as {
            SignedAs::Bearer(token) => Credentials::bearer(token.to_secret_string()),
            SignedAs::Basic { username, password } => {
                Credentials::basic(username.clone(), password.to_secret_string())
            }
        }
    }
}

/// Why a call to the CDR gave no answer the viewer can use.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CdrError {
    /// The HTTP client could not be built.
    #[error("the CDR client could not be built")]
    Transport {
        /// What the HTTP client refused.
        #[source]
        source: reqwest::Error,
    },
    /// The client refused the base URL, or the call failed on the way.
    #[error("the CDR call failed")]
    Call {
        /// What the client reported, the CDR's status among it.
        #[source]
        source: ClientError,
    },
    /// The CDR answered with a status the call does not expect.
    #[error("the CDR answered {status}")]
    Status {
        /// The status the CDR answered with.
        status: StatusCode,
        /// The body it sent with it.
        body: ErrorBody,
    },
    /// The CDR answered a result set that is not the one the call asked for.
    #[error("the CDR answered a result set of another shape")]
    Shape,
    /// The CDR answered an operational template that gives no form.
    #[error("the CDR answered a template the viewer cannot build a form from")]
    Template {
        /// Why it gives none.
        #[source]
        source: compose::TemplateError,
    },
}

/// How a failed call is drawn and logged: a kind and a status, never a body.
///
/// Its `Display` is the code a refused form carries back to its page:
/// the kind, then `:` and the status when the CDR answered one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    /// What went wrong, as the page names it.
    pub kind: FailureKind,
    /// The status the CDR answered with, when it answered.
    pub status: Option<u16>,
}

/// The kinds of failure a page draws in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureKind {
    /// The CDR refused the user, `401` or `403`.
    Forbidden,
    /// The CDR answered with another refusal or fault.
    Refused,
    /// The CDR could not be reached in time, or at all.
    Unreachable,
    /// The CDR answered a body the viewer cannot read.
    Unreadable,
    /// The CDR has the endpoint switched off, which is a setting and no fault.
    Off,
}

impl Failure {
    /// The status a request that only passes this failure on is answered
    /// with: `403` for a refused user, the CDR's own when it gave one, else
    /// `502`.
    #[must_use]
    pub fn answered(self) -> StatusCode {
        match self.kind {
            FailureKind::Forbidden => StatusCode::FORBIDDEN,
            _ => self
                .status
                .and_then(|status| StatusCode::from_u16(status).ok())
                .unwrap_or(StatusCode::BAD_GATEWAY),
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.kind {
            FailureKind::Forbidden => "forbidden",
            FailureKind::Refused => "refused",
            FailureKind::Unreachable => "unreachable",
            FailureKind::Unreadable => "unreadable",
            FailureKind::Off => "off",
        };
        match self.status {
            Some(status) => write!(f, "{kind}:{status}"),
            None => f.write_str(kind),
        }
    }
}

/// The role an operation the CDR refused needs, and the user's own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NeededRole {
    /// The role, as the site names it.
    #[serde(rename(serialize = "role", deserialize = "required_role"))]
    pub role: String,
    /// The user's roles, which the CDR holds in upper case.
    #[serde(rename(serialize = "held", deserialize = "roles"))]
    pub held: Vec<String>,
}

/// The most characters of the CDR's own words a refused form carries back,
/// which [`CdrError::said`] states as a number.
const SAID: usize = 600;

/// The last part of the problem type of a record whose processing is
/// restricted (GDPR Art. 18).
const RESTRICTED: &str = "processing-restricted";

impl CdrError {
    /// The code under which the CDR refused the read of a record: the
    /// `refusal` member of its problem body (`refused-no-care-relationship`
    /// and the like), or `processing-restricted`, the problem type of a record
    /// under a restriction of processing. `None` for any other failure, and
    /// for a request that did not carry `Prefer: return=representation`,
    /// without which the CDR leaves the member out.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        /// The member of the CDR's problem body that names a refusal.
        #[derive(Deserialize)]
        struct Refused {
            refusal: String,
        }
        let body = self.body()?;
        // NOTE: RFC 9457 §3.2: an extension member may be absent, and a body without one is
        // a refusal the CDR gave no code for.
        if let Ok(refused) = serde_json::from_slice::<Refused>(body.raw()) {
            return Some(refused.refusal);
        }
        self.is_problem(RESTRICTED).then(|| RESTRICTED.to_owned())
    }

    /// Whether the CDR answered a problem of its own type `slug`, the last
    /// segment of the type's URI.
    #[must_use]
    pub fn is_problem(&self, slug: &str) -> bool {
        let (Self::Status { body, .. }
        | Self::Call {
            source: ClientError::Forbidden { body, .. },
        }) = self
        else {
            return false;
        };
        body.problem()
            .is_some_and(|problem| problem.problem_type().ends_with(slug))
    }

    /// The role the refused operation needs and the user's own roles, `None`
    /// when the CDR names neither: a refusal for another cause, or a request
    /// that did not carry `Prefer: return=representation`.
    #[must_use]
    pub fn needed_role(&self) -> Option<NeededRole> {
        // NOTE: RFC 9457 §3.2: an extension member may be absent, and a body without both is
        // a refusal for another cause than a role.
        serde_json::from_slice(self.body()?.raw()).ok()
    }

    /// The body of the CDR's refusal, `None` for a failure without one.
    fn body(&self) -> Option<&ErrorBody> {
        match self {
            Self::Status { body, .. }
            | Self::Call {
                source: ClientError::Forbidden { body, .. },
            } => Some(body),
            Self::Transport { .. } | Self::Call { .. } | Self::Shape | Self::Template { .. } => {
                None
            }
        }
    }

    /// Whether the CDR refused the content sent to it for the node at `path`,
    /// as the `errors` member of its problem body names each violation.
    #[must_use]
    pub fn refuses(&self, path: &str) -> bool {
        /// The member of the CDR's problem body that lists the violations.
        #[derive(Deserialize)]
        struct Violations {
            errors: Vec<Violation>,
        }
        /// One violation, by the path of its node.
        #[derive(Deserialize)]
        struct Violation {
            path: String,
        }
        let Self::Status { body, .. } = self else {
            return false;
        };
        // NOTE: RFC 9457 §3.2: an extension member may be absent, and a body without one names
        // no node.
        serde_json::from_slice::<Violations>(body.raw())
            .is_ok_and(|found| found.errors.iter().any(|violation| violation.path == path))
    }

    /// Whether a management endpoint answered that it is off: the CDR mounts
    /// none its configuration does not open, so a closed one is a `404`.
    #[must_use]
    pub fn switched_off(&self) -> bool {
        self.refused() == Some(StatusCode::NOT_FOUND)
    }

    /// The failure a page draws for this error.
    #[must_use]
    pub fn failure(&self) -> Failure {
        let status = self.refused();
        let kind = match (self, status) {
            (_, Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)) => FailureKind::Forbidden,
            (_, Some(_)) => FailureKind::Refused,
            (
                Self::Call {
                    source: ClientError::Body { .. },
                }
                | Self::Shape
                | Self::Template { .. },
                None,
            ) => FailureKind::Unreadable,
            _ => FailureKind::Unreachable,
        };
        Failure {
            kind,
            status: status.map(|status| status.as_u16()),
        }
    }

    /// What the CDR said of its refusal: what its first three violations say,
    /// then the `detail` of its problem body (RFC 9457 §3.1.4), one a line, cut
    /// at 600 characters. `None` when the body says nothing. The text of
    /// a refused definition file names the file's own nodes; a refusal about a
    /// record is never drawn from here.
    #[must_use]
    pub fn said(&self) -> Option<String> {
        /// The violations of the CDR's problem body.
        #[derive(Deserialize)]
        struct Violations {
            errors: Vec<Violation>,
        }
        /// One of them.
        #[derive(Deserialize)]
        struct Violation {
            detail: String,
        }
        let Self::Status { body, .. } = self else {
            return None;
        };
        let detail = body.problem()?.detail()?.to_owned();
        let mut said = Vec::new();
        // NOTE: RFC 9457 §3.2: an extension member may be absent, and a refusal without
        // violations is said by its detail alone.
        if let Ok(violations) = serde_json::from_slice::<Violations>(body.raw()) {
            said.extend(violations.errors.into_iter().take(3).map(|one| one.detail));
        }
        said.push(detail);
        Some(said.join("\n").chars().take(SAID).collect())
    }

    /// The status the CDR refused the call with.
    #[must_use]
    pub fn refused(&self) -> Option<StatusCode> {
        match self {
            Self::Status { status, .. }
            | Self::Call {
                source:
                    ClientError::ServiceFailure { status, .. }
                    | ClientError::UndocumentedStatus { status, .. },
            } => Some(*status),
            Self::Call {
                source: ClientError::Unauthorized { .. },
            } => Some(StatusCode::UNAUTHORIZED),
            Self::Call {
                source: ClientError::Forbidden { .. },
            } => Some(StatusCode::FORBIDDEN),
            Self::Transport { .. } | Self::Call { .. } | Self::Shape | Self::Template { .. } => {
                None
            }
        }
    }
}

/// The public status document the CDR serves at `{root}status` before any
/// credential: that it answers, its version and its deployment profile.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PublicStatus {
    /// The CDR's own word for its state.
    pub status: String,
    /// The CDR's release.
    pub server_version: String,
    /// The ITS-REST release it implements.
    pub openehr_rest_api_version: String,
    /// The deployment the CDR declares.
    pub deployment: Deployment,
}

/// The `deployment` block of the public status document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Deployment {
    /// The profile the CDR was configured with.
    pub profile: Profile,
}

/// A CDR's deployment profile, as its status document names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// A deployment that must not hold real patient data.
    Sandbox,
    /// A deployment that refuses to start with a production safeguard open.
    Production,
}

/// The CDR the viewer is a client of.
#[derive(Debug, Clone)]
pub struct Cdr {
    transport: ReqwestTransport,
    /// The client of an answer read while the CDR writes it, which ends one
    /// that stays silent for the time another call may take.
    streaming: reqwest::Client,
    tls: PresentedTls,
    root: Url,
    public_root: Option<Url>,
    api: Url,
    extensions: Url,
    fhir: Url,
    management: Url,
    purposes: purpose::Purposes,
    standing: standing::Standing,
}

impl Cdr {
    /// A client of the CDR `settings` names.
    ///
    /// # Errors
    /// Returns [`CdrError::Transport`] when the HTTP client cannot be built,
    /// and [`CdrError::Call`] when the product root carries no openEHR API
    /// path.
    pub fn new(settings: &CdrSettings) -> Result<Self, CdrError> {
        let builder = || {
            reqwest::Client::builder()
                .use_preconfigured_tls(rustls::ClientConfig::clone(settings.tls.config()))
        };
        let unbuilt = |source| CdrError::Transport { source };
        let below = |path: &str| {
            settings
                .root
                .join(path)
                .map_err(|_unjoined| CdrError::Call {
                    source: ClientError::BaseUrl {
                        base: settings.root.clone(),
                    },
                })
        };
        let api = below("openehr/v1/")?;
        let extensions = below("extensions/v1/")?;
        let fhir = below("fhir/r4/")?;
        Ok(Self {
            transport: ReqwestTransport::with_builder_timeout(builder(), settings.timeout)
                .map_err(unbuilt)?,
            streaming: builder()
                .read_timeout(settings.timeout)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(unbuilt)?,
            tls: settings.tls.clone(),
            root: settings.root.clone(),
            public_root: settings.public_root.clone(),
            api,
            extensions,
            fhir,
            management: settings.management.clone(),
            purposes: purpose::Purposes::new(settings.purpose_of_use.clone()),
            standing: standing::Standing::default(),
        })
    }

    /// Reads the CDR's public status document (`GET {root}status`), which
    /// takes no credential.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and
    /// [`CdrError::Call`] when the call failed or the body is not the
    /// document.
    pub async fn status(&self) -> Result<PublicStatus, CdrError> {
        self.tls.clear(&self.root).await;
        let client = Client::new(self.transport.clone(), self.root.clone())
            .map_err(|source| CdrError::Call { source })?;
        let answer = client
            .execute(Request::new(Method::GET, String::from("/status")))
            .await
            .map_err(|source| CdrError::Call { source })?;
        decode(&answered(answer, StatusCode::OK)?)
    }

    /// Checks a CDR account's user name and password with a read every
    /// account may make, the ADL 1.4 template list
    /// (`GET {api}definition/template/adl1.4`, ITS-REST 1.1.0 Definition
    /// API).
    ///
    /// # Errors
    /// Returns [`CdrError::Call`] carrying the `401` of a refused account,
    /// and the errors of any other failed call.
    pub async fn check(&self, credential: &Credential) -> Result<(), CdrError> {
        let request = Request::new(Method::GET, String::from("/definition/template/adl1.4"));
        self.answer(&self.api, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }

    /// Sends `request` below the openEHR API as the user and decodes its
    /// `200` answer.
    async fn send<T: serde::de::DeserializeOwned>(
        &self,
        request: Request,
        credential: &Credential,
    ) -> Result<T, CdrError> {
        decode(
            &self
                .answer(&self.api, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Sends `request` below `base` as the user, with the purpose of
    /// use and the reason they declare, and returns its answer when the CDR answered
    /// `expected`; any other status is a [`CdrError::Status`].
    async fn answer(
        &self,
        base: &Url,
        mut request: Request,
        credential: &Credential,
        expected: StatusCode,
    ) -> Result<Answer, CdrError> {
        self.declare(&mut request, credential).await?;
        self.exchange(base, request, credential, expected).await
    }

    /// Sends `request` as it is below `base` as the user and returns its
    /// answer when the CDR answered `expected`; any other status is a
    /// [`CdrError::Status`].
    async fn exchange(
        &self,
        base: &Url,
        mut request: Request,
        credential: &Credential,
        expected: StatusCode,
    ) -> Result<Answer, CdrError> {
        // NOTE: RFC 3881 §5.3.2: the network access point is the user's, "which may be distinct
        // from the server that performed the action", so the CDR's audit record needs it.
        if let Some(address) = credential.forwarded_for() {
            request.headers_mut().insert(FORWARDED_FOR, address);
        }
        self.tls.clear(&self.root).await;
        let client = Client::new(self.transport.clone(), base.clone())
            .map_err(|source| CdrError::Call { source })?
            .with_credentials(credential.credentials());
        let answer = client
            .execute(request)
            .await
            .map_err(|source| CdrError::Call { source })
            .and_then(|answer| answered(answer, expected));
        if let Err(error) = &answer {
            self.standing.doubt(error);
        }
        answer
    }
}

/// `request`, asking for the details of a refusal: the role an operation
/// needs and the user's own ([`CdrError::needed_role`]).
fn detailed(mut request: Request) -> Result<Request, CdrError> {
    // NOTE: ITS-REST 1.1.0 overview Requests_and_responses.md: a service adds its error details
    // to the answer of a request with this preference.
    request
        .header("Prefer", "return=representation")
        .map_err(|source: ClientError| CdrError::Call { source })?;
    Ok(request)
}

/// `answer` when the CDR answered `expected`, else its status as a refusal.
fn answered(answer: Answer, expected: StatusCode) -> Result<Answer, CdrError> {
    if answer.status() == expected {
        Ok(answer)
    } else {
        Err(CdrError::Status {
            status: answer.status(),
            body: answer.error_body(),
        })
    }
}

/// The body of a `200` answer as text; a body that is no UTF-8 is no text
/// the viewer can show.
fn text(answer: &Answer) -> Result<String, CdrError> {
    String::from_utf8(answer.body().to_vec())
        .ok()
        .ok_or(CdrError::Shape)
}

/// The body of a `200` answer as `T`.
fn decode<T: serde::de::DeserializeOwned>(answer: &Answer) -> Result<T, CdrError> {
    answer.json().map_err(|source| CdrError::Call { source })
}
