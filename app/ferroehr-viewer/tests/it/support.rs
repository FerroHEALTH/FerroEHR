// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer a test drives: signed in at the suite's OpenID Provider and
//! calling a `wiremock` CDR.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::sync::Mutex;

use app::cdr::Cdr;
use app::cdr::dashboard::{COMMITTED, COMPOSITIONS, EHRS, EHRS_SINCE};
use app::cdr::drafts::DRAFTS;
use app::cdr::filed::{
    ALLERGIES, ALLERGY_SECTIONS, MEDICATION, MEDICATION_SECTIONS, PROBLEM_SECTIONS, PROBLEMS,
    STATED, STATED_SECTIONS,
};
use app::cdr::left_out::BRANCHED;
use app::cdr::record::{RECENT, RESULTS, STEPS, VITALS, Vital};
use app::config::{Config, Server, SignInSection, Site};
use app::launch::{LaunchApp, LaunchSection};
use app::sign_in::sign_in;
use app::terminology::TerminologySection;
use ferrohealth_config::units::Duration;
use ferrohealth_secret::secret::Secret;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_session::clock::ManualClock;
use ferrohealth_session::config::oidc::OidcSection;
use ferrohealth_session::config::session::SessionSection;
use ferrohealth_smart::config::endpoint::EndpointSection;
use ferrohealth_smart::jws::algorithm::Algorithm;
use laravel::Application;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;
use stub_server::MockServer;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use url::Url;
use wiremock::matchers::{
    body_partial_json, body_string_contains, header, method, path, path_regex,
};
use wiremock::{Mock, ResponseTemplate};

use crate::provider::Provider;

/// Where the CDR answers an ad hoc query.
pub(crate) const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// What a query for records and their subjects selects first.
pub(crate) const RECORDS: &str = "SELECT e/ehr_id/value, e/time_created/value";

/// The synthetic access token every test user signs in with.
pub(crate) const ACCESS: &str = "synthetic-user-access-token";

/// The synthetic refresh token a test user's sign-in leaves.
pub(crate) const REFRESH: &str = "synthetic-user-refresh-token";

/// The synthetic password of the test CDR account.
pub(crate) const PASSWORD: &str = "synthetic-account-password";

/// The session cookie of the viewer, `Secure` off on loopback.
pub(crate) const SESSION_COOKIE: &str = "ferroehr_viewer_session";

/// The base a launched app gets as `iss`.
pub(crate) const LAUNCH_BASE: &str = "https://cdr.example.org/ferroehr/rest/openehr/v1";

/// The launch URL of the one app the launching viewer offers.
pub(crate) const LAUNCH_URL: &str = "https://apps.example.org/growth/launch";

/// The CDR fixture `name`, as the stub CDR of the browser suite serves it
/// too.
pub(crate) fn fixture(name: &str) -> Result<String, Box<dyn Error>> {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cdr")
        .join(name);
    Ok(std::fs::read_to_string(file)?)
}

/// The part of an ad hoc query's body a mock matches: its AQL.
#[derive(Serialize)]
struct Query<'a> {
    q: &'a str,
}

/// The CDR's route for who the signed-in user is to it.
pub(crate) const CALLER: &str = "/ferroehr/rest/extensions/v1/access/caller";

/// `[sign_in]` with the account form when `basic` says so, and no demo
/// account.
fn form(basic: bool) -> SignInSection {
    SignInSection {
        basic,
        ..SignInSection::default()
    }
}

/// The part of an ad hoc query that says which record it reads.
#[derive(serde::Deserialize)]
struct Reads {
    q: String,
    query_parameters: Option<Compared>,
}

/// The EHR a query compares, among its parameters.
#[derive(serde::Deserialize)]
struct Compared {
    ehr_id: Option<String>,
}

/// Whether `request` is one of the viewer's own queries over one record that
/// does not name its EHR in `openehr-ehr-id`, or that names another.
fn unnamed(request: &wiremock::Request) -> bool {
    if !request.url.path().ends_with("/query/aql") {
        return false;
    }
    let Ok(reads) = serde_json::from_slice::<Reads>(&request.body) else {
        return false;
    };
    let compared = reads.query_parameters.and_then(|compared| compared.ehr_id);
    let named = request
        .headers
        .get("openehr-ehr-id")
        .and_then(|value| value.to_str().ok());
    reads.q.contains("$ehr_id") && (compared.is_none() || named != compared.as_deref())
}

/// The queries over the access log that named their EHR as the scope.
///
/// A record its subject restricted answers `404` to such a query, and an
/// administrator reads its log with the EHR in the query alone, so the same
/// query asked after it may leave the scope out.
#[derive(Default)]
struct ScopedLog(Mutex<BTreeSet<Vec<u8>>>);

impl ScopedLog {
    /// Whether `request` asks one of them again without a scope; a query that
    /// names one is held for the next.
    fn asked_again(&self, request: &wiremock::Request) -> bool {
        let over_log = std::str::from_utf8(&request.body)
            .is_ok_and(|body| body.contains("FROM ACCESS_LOG_ENTRY"));
        if !over_log {
            return false;
        }
        let mut held = self.0.lock().expect("the lock is not poisoned");
        if request.headers.contains_key("openehr-ehr-id") {
            held.insert(request.body.clone());
            return false;
        }
        held.contains(&request.body)
    }
}

/// A CDR that never answers: a loopback port of its own, which no other server is
/// given for as long as this lives, and what it does with a connection.
struct Away {
    /// The task that holds the port, stopped when this is dropped.
    _port: JoinSet<()>,
    /// The root the viewer calls.
    root: String,
    /// How long the viewer waits for it.
    timeout: Duration,
}

impl Away {
    /// A CDR that resets each connection it accepts.
    async fn resetting() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let root = format!("http://{}/ferroehr/rest/", listener.local_addr()?);
        let mut port = JoinSet::new();
        port.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if stream.set_zero_linger().is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            _port: port,
            root,
            timeout: app::config::Cdr::default().timeout,
        })
    }

    /// A CDR that keeps each connection it accepts and says nothing on it.
    async fn silent(timeout: Duration) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let root = format!("http://{}/ferroehr/rest/", listener.local_addr()?);
        let mut port = JoinSet::new();
        port.spawn(async move {
            let mut kept = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                kept.push(stream);
            }
        });
        Ok(Self {
            _port: port,
            root,
            timeout,
        })
    }
}

/// A viewer signed in at a test provider, over a `wiremock` CDR.
pub(crate) struct Viewer {
    /// The app.
    pub(crate) app: Application,
    /// The provider.
    pub(crate) provider: Provider,
    /// The CDR.
    pub(crate) cdr: MockServer,
    /// The FHIR terminology server the care roles are asked of.
    pub(crate) terminology: MockServer,
    /// The clock of the sessions, which stands still until a case moves it.
    pub(crate) clock: ManualClock,
    /// The CDR that never answers, when the viewer calls one.
    _away: Option<Away>,
}

impl Viewer {
    /// A viewer whose provider and CDR are fresh, with no account form.
    pub(crate) async fn start() -> Result<Self, Box<dyn Error>> {
        Self::offering(false).await
    }

    /// A viewer whose provider and CDR are fresh, offering the account form
    /// when `basic` says so.
    pub(crate) async fn offering(basic: bool) -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let root = format!("{}/ferroehr/rest/", cdr.uri());
        Self::over(cdr, root, form(basic), None, Some("NL"), None, None).await
    }

    /// A viewer whose sign-in page shows the demo account of `sign_in`.
    pub(crate) async fn signing_in(sign_in: SignInSection) -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let root = format!("{}/ferroehr/rest/", cdr.uri());
        Self::over(cdr, root, sign_in, None, Some("NL"), None, None).await
    }

    /// A viewer that launches one app, Growth chart, through the provider,
    /// signing as its `[oidc]` client with a P-384 key made for the run, and
    /// sending a subject of `namespaces` as the FHIR `patient`.
    pub(crate) async fn launching(namespaces: &[&str]) -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let root = format!("{}/ferroehr/rest/", cdr.uri());
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384)?.serialize_pem();
        let section = LaunchSection {
            resource: String::from(LAUNCH_BASE),
            patient_namespaces: namespaces
                .iter()
                .map(|namespace| (*namespace).to_owned())
                .collect(),
            app: vec![LaunchApp {
                name: String::from("Growth chart"),
                client_id: String::from("growth-chart"),
                launch_url: String::from(LAUNCH_URL),
            }],
            ..LaunchSection::default()
        };
        Self::over(
            cdr,
            root,
            form(false),
            None,
            Some("NL"),
            None,
            Some((section, Secret::new(key))),
        )
        .await
    }

    /// A viewer whose site names no territory, so it writes no composition.
    pub(crate) async fn without_territory() -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let root = format!("{}/ferroehr/rest/", cdr.uri());
        Self::over(cdr, root, form(false), None, None, None, None).await
    }

    /// A viewer that declares `purpose` on every request to the CDR.
    pub(crate) async fn declaring(purpose: &str) -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let root = format!("{}/ferroehr/rest/", cdr.uri());
        Self::over(
            cdr,
            root,
            form(false),
            None,
            Some("NL"),
            Some(purpose),
            None,
        )
        .await
    }

    /// A viewer whose CDR resets every connection.
    pub(crate) async fn unreachable() -> Result<Self, Box<dyn Error>> {
        Self::without_cdr(Away::resetting().await?).await
    }

    /// A viewer whose CDR accepts every connection and never answers, waiting
    /// `timeout` for it.
    pub(crate) async fn unanswered(timeout: Duration) -> Result<Self, Box<dyn Error>> {
        Self::without_cdr(Away::silent(timeout).await?).await
    }

    /// A viewer that calls `away`.
    async fn without_cdr(away: Away) -> Result<Self, Box<dyn Error>> {
        Self::over(
            MockServer::start().await,
            away.root.clone(),
            form(false),
            Some(away),
            Some("NL"),
            None,
            None,
        )
        .await
    }

    /// A viewer whose calls go to `root`, with `cdr` and the CDR
    /// that is `away` kept beside it, at a site in `territory`, declaring
    /// `purpose`.
    async fn over(
        cdr: MockServer,
        root: String,
        offer: SignInSection,
        away: Option<Away>,
        territory: Option<&str>,
        purpose: Option<&str>,
        launch: Option<(LaunchSection, Secret)>,
    ) -> Result<Self, Box<dyn Error>> {
        let (launch, key) = launch.unzip();
        let provider = Provider::start().await?;
        if launch.is_some() {
            provider.serve_discovery().await?;
        }
        let config = Config {
            // The test client sends from 127.0.0.1, which is no trusted proxy.
            server: Server {
                trusted_proxies: vec!["10.0.0.0/8".parse()?],
            },
            site: Site {
                organisation: String::from("Example Hospital"),
                territory: territory.map(str::to_owned),
                ..Site::default()
            },
            cdr: app::config::Cdr {
                base_url: root,
                purpose_of_use: purpose.map(str::to_owned),
                timeout: away
                    .as_ref()
                    .map_or_else(|| app::config::Cdr::default().timeout, |away| away.timeout),
                ..app::config::Cdr::default()
            },
            sign_in: offer,
            oidc: Some(OidcSection {
                private_key: key,
                ..provider.section()
            }),
            launch: launch.unwrap_or_default(),
            session: SessionSection {
                secure_cookie: false,
                ..SessionSection::default()
            },
            ..Config::default()
        };
        Self::on(config, provider, cdr, away).await
    }

    /// A viewer that takes an ID Token signed with one of `algorithms` alone,
    /// signing its user in at `provider`.
    pub(crate) async fn verifying(
        provider: Provider,
        algorithms: Vec<Algorithm>,
    ) -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let config = Config {
            cdr: app::config::Cdr {
                base_url: format!("{}/ferroehr/rest/", cdr.uri()),
                ..app::config::Cdr::default()
            },
            oidc: Some(OidcSection {
                algorithms: Some(algorithms),
                ..provider.section()
            }),
            session: SessionSection {
                secure_cookie: false,
                ..SessionSection::default()
            },
            ..Config::default()
        };
        Self::on(config, provider, cdr, None).await
    }

    /// A viewer with no `[oidc]` section, which offers the account form alone.
    pub(crate) async fn without_provider() -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        let config = Config {
            cdr: app::config::Cdr {
                base_url: format!("{}/ferroehr/rest/", cdr.uri()),
                ..app::config::Cdr::default()
            },
            sign_in: form(true),
            session: SessionSection {
                secure_cookie: false,
                ..SessionSection::default()
            },
            ..Config::default()
        };
        Self::on(config, Provider::start().await?, cdr, None).await
    }

    /// The viewer of `config`, its CDR answering what every record page asks
    /// first.
    async fn on(
        config: Config,
        provider: Provider,
        cdr: MockServer,
        away: Option<Away>,
    ) -> Result<Self, Box<dyn Error>> {
        crate::served::guard(&cdr).await?;
        // NOTE: RM 1.2.0 EHR_STATUS.is_queryable and ITS-REST 1.1.0 docs/query/Request.md: a CDR
        // reads a query that names no EHR as one over the population, so a stub that answered it
        // would hide a record drawn as empty.
        let log = ScopedLog::default();
        Mock::given(move |request: &wiremock::Request| {
            !log.asked_again(request) && unnamed(request)
        })
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"q":"","columns":[],"rows":[]}"#, "application/json"),
        )
        .with_priority(1)
        .mount(&cdr)
        .await;
        Mock::given(method("GET"))
            .and(path_regex(
                "^/ferroehr/rest/openehr/v1/ehr/[0-9a-f-]{36}/ehr_status$",
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(fixture("ehr-status.json")?, "application/json"),
            )
            .with_priority(200)
            .mount(&cdr)
            .await;
        let terminology = MockServer::start().await;
        let config = Config {
            terminology: Some(TerminologySection {
                endpoint: EndpointSection {
                    url: SecretUrl::new(format!("{}/r4b", terminology.uri())),
                    ..EndpointSection::default()
                },
            }),
            ..config
        };
        let settings = config.resolve()?;
        let clock = ManualClock::new(jiff::Timestamp::now().as_second());
        let sign_in = sign_in(&settings, clock.clock()).await?;
        let app = app::testing::configure(
            settings.server,
            settings.site,
            settings.sign_in,
            sign_in,
            Cdr::new(&settings.cdr)?,
            settings.terminology,
            settings.launch,
        )
        .create();
        Ok(Self {
            app,
            provider,
            cdr,
            terminology,
            clock,
            _away: away,
        })
    }

    /// Mounts every fixture at its path on the CDR.
    pub(crate) async fn serve_fixtures(&self) -> Result<(), Box<dyn Error>> {
        for (at, name) in [
            ("/ferroehr/rest/status", "status.json"),
            (
                "/ferroehr/rest/openehr/v1/definition/template/adl1.4",
                "templates-adl1.4.json",
            ),
            (
                "/ferroehr/rest/openehr/v1/definition/template/adl2",
                "templates-adl2.json",
            ),
            (
                "/ferroehr/rest/openehr/v1/definition/query",
                "stored-queries.json",
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(
                    ResponseTemplate::new(200).set_body_raw(fixture(name)?, "application/json"),
                )
                .mount(&self.cdr)
                .await;
        }
        for (aql, name) in [
            (EHRS, "count-ehrs.json"),
            (EHRS_SINCE, "count-ehrs-since.json"),
            (COMPOSITIONS, "count-compositions.json"),
            (COMMITTED, "count-committed.json"),
        ] {
            Mock::given(method("POST"))
                .and(path("/ferroehr/rest/openehr/v1/query/aql"))
                .and(body_partial_json(Query { q: aql }))
                .respond_with(
                    ResponseTemplate::new(200).set_body_raw(fixture(name)?, "application/json"),
                )
                .mount(&self.cdr)
                .await;
        }
        Ok(())
    }

    /// Mounts the query that reads the version `uid` of a record's access
    /// settings: it holds `access` in the lifecycle state `state`.
    pub(crate) async fn serve_access_version(
        &self,
        uid: &str,
        state: VersionLifecycleState,
        access: &impl Serialize,
    ) {
        let access = serde_json::to_string(access).expect("the settings");
        let set = format!(
            r#"{{"q":"","rows":[["{uid}","{}",{access}]]}}"#,
            state.code()
        );
        Mock::given(method("POST"))
            .and(path("/ferroehr/rest/openehr/v1/query/aql"))
            .and(body_string_contains("CONTAINS EHR_ACCESS a"))
            .and(body_string_contains(uid))
            .respond_with(ResponseTemplate::new(200).set_body_raw(set, "application/json"))
            .with_priority(1)
            .mount(&self.cdr)
            .await;
    }

    /// Mounts the version at `at` as an `ORIGINAL_VERSION` in the lifecycle
    /// state `state`.
    pub(crate) async fn serve_state(&self, at: &str, state: VersionLifecycleState) {
        let version = format!(
            r#"{{"_type":"ORIGINAL_VERSION","lifecycle_state":{{"_type":"DV_CODED_TEXT","value":"{}",
                "defining_code":{{"_type":"CODE_PHRASE","code_string":"{}",
                    "terminology_id":{{"_type":"TERMINOLOGY_ID","value":"openehr"}}}}}}}}"#,
            state.rubric(),
            state.code()
        );
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_raw(version, "application/json"))
            .mount(&self.cdr)
            .await;
    }

    /// Mounts the answer to the query for the state of the version `uid`, which
    /// is in `state` (QUERY AQL 1.1).
    pub(crate) async fn serve_queried_state(&self, uid: &str, state: VersionLifecycleState) {
        let set = format!(r#"{{"q":"","rows":[["{uid}","{}"]]}}"#, state.code());
        Mock::given(method("POST"))
            .and(path("/ferroehr/rest/openehr/v1/query/aql"))
            .and(body_string_contains("v/lifecycle_state"))
            .and(body_string_contains(uid))
            .respond_with(ResponseTemplate::new(200).set_body_raw(set, "application/json"))
            .with_priority(1)
            .mount(&self.cdr)
            .await;
    }

    /// Mounts the version at `at` as an `ORIGINAL_VERSION` of `data` in the
    /// lifecycle state `state`.
    #[expect(
        clippy::disallowed_types,
        reason = "the version is built from a canonical JSON fixture, whatever class it holds"
    )]
    pub(crate) async fn serve_version(
        &self,
        at: &str,
        state: VersionLifecycleState,
        data: &impl Serialize,
    ) {
        let version = fixture("party-version.json").expect("a fixture");
        let mut version: serde_json::Value = serde_json::from_str(&version).expect("a version");
        version["uid"]["value"] = at.rsplit('/').next().unwrap_or_default().into();
        version["lifecycle_state"]["value"] = state.rubric().into();
        version["lifecycle_state"]["defining_code"]["code_string"] = state.code().into();
        version["data"] = serde_json::to_value(data).expect("the content as JSON");
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(version))
            .mount(&self.cdr)
            .await;
    }

    /// Mounts the reads of the record of the invented EHR: whom it is about
    /// and each summary query.
    pub(crate) async fn serve_record(&self) -> Result<(), Box<dyn Error>> {
        Mock::given(method("GET"))
            .and(path(CALLER))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(r#"{"party":null}"#, "application/json"),
            )
            .mount(&self.cdr)
            .await;
        for (aql, name) in [
            (RECENT, "record-recent.json"),
            (DRAFTS, "record-no-sections.json"),
            (BRANCHED, "record-no-sections.json"),
            (PROBLEMS, "record-problems.json"),
            (MEDICATION, "record-medication.json"),
            (ALLERGIES, "record-allergies.json"),
            (STATED, "record-no-sections.json"),
            (STATED_SECTIONS, "record-no-sections.json"),
            (PROBLEM_SECTIONS, "record-problem-sections.json"),
            (MEDICATION_SECTIONS, "record-no-sections.json"),
            (ALLERGY_SECTIONS, "record-no-sections.json"),
            (RESULTS, "record-results.json"),
            (STEPS, "record-steps.json"),
        ]
        .into_iter()
        .chain(
            VITALS
                .iter()
                .map(|(vital, aql)| (aql.as_str(), vital_fixture(*vital))),
        ) {
            Mock::given(method("POST"))
                .and(path("/ferroehr/rest/openehr/v1/query/aql"))
                .and(body_partial_json(Query { q: aql }))
                .respond_with(
                    ResponseTemplate::new(200).set_body_raw(fixture(name)?, "application/json"),
                )
                .mount(&self.cdr)
                .await;
        }
        self.serve_subject().await
    }

    /// Answers each query whose body holds every one of `parts` with the
    /// result set `set`, before the answers of the other mounts.
    pub(crate) async fn serve_queried(&self, parts: &[&str], set: impl Into<String>) {
        parts
            .iter()
            .fold(Mock::given(method("POST")).and(path(AQL)), |mock, part| {
                mock.and(body_string_contains(*part))
            })
            .respond_with(ResponseTemplate::new(200).set_body_raw(set.into(), "application/json"))
            .with_priority(3)
            .mount(&self.cdr)
            .await;
    }

    /// Mounts the invented patients: the persons, and their records `records`
    /// to each query of records that holds every one of `parts`.
    pub(crate) async fn serve_people(
        &self,
        parts: &[&str],
        records: impl Into<String>,
    ) -> Result<(), Box<dyn Error>> {
        self.serve_no_other().await;
        self.serve_queried(&[&[RECORDS], parts].concat(), records)
            .await;
        self.serve_queried(
            &["SELECT p FROM PERSON p"],
            fixture("patient-persons.json")?,
        )
        .await;
        Ok(())
    }

    /// Answers that no other record is about a person, after the other mounts.
    async fn serve_no_other(&self) {
        Mock::given(method("POST"))
            .and(path(AQL))
            .and(body_string_contains(RECORDS))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(r#"{"rows":[]}"#, "application/json"),
            )
            .with_priority(9)
            .mount(&self.cdr)
            .await;
    }

    /// Mounts the invented persons, of whom the status of every EHR names the first
    /// as its subject.
    pub(crate) async fn serve_subject(&self) -> Result<(), Box<dyn Error>> {
        self.serve_no_other().await;
        Mock::given(method("POST"))
            .and(path(AQL))
            .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
            .and(body_string_contains("SELECT p FROM PERSON p"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(fixture("patient-persons.json")?, "application/json"),
            )
            .with_priority(4)
            .mount(&self.cdr)
            .await;
        Ok(())
    }

    /// Signs a user in at the provider and returns the session cookie's
    /// value, with every answer of the flow for a test that inspects them.
    pub(crate) async fn sign_in(&self) -> Result<(String, Vec<TestResponse>), Box<dyn Error>> {
        let begun = self.app.get("/login?return=%2F").await;
        let location = Url::parse(begun.header("location").ok_or("a redirect")?)?;
        let query: BTreeMap<String, String> = location.query_pairs().into_owned().collect();
        let nonce = query.get("nonce").ok_or("a nonce")?;
        let state = query.get("state").ok_or("a state")?;
        self.provider.answer_grant(nonce, ACCESS, REFRESH).await?;
        let back = self
            .app
            .get(format!("/auth/callback?code=synthetic-code&state={state}"))
            .with_cookies_from(&begun)
            .await;
        let session = back.cookie(SESSION_COOKIE).ok_or("a session cookie")?;
        Ok((session, vec![begun, back]))
    }
}

/// The `Authorization` header of the test account, `user:password` in
/// base64 (RFC 7617 §2).
pub(crate) const BASIC: &str = "Basic c3ludGhldGljLXVzZXI6c3ludGhldGljLWFjY291bnQtcGFzc3dvcmQ=";

/// Signs the test account in at `viewer`, which offers the account form, and
/// returns the session cookie's value. The CDR knows the account as `party`, the
/// body of its caller route.
pub(crate) async fn sign_in_account(
    viewer: &Viewer,
    party: &str,
) -> Result<String, Box<dyn Error>> {
    for (at, body) in [
        (
            "/ferroehr/rest/openehr/v1/definition/template/adl1.4",
            fixture("templates-adl1.4.json")?,
        ),
        (CALLER, party.to_owned()),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("authorization", BASIC))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
    }
    let form = BTreeMap::from([("username", "synthetic-user"), ("password", PASSWORD)]);
    let signed = viewer.app.post("/sign-in").form(form).await;
    Ok(signed.cookie(SESSION_COOKIE).ok_or("a session cookie")?)
}

/// Everything `response` carries: its status, every header and its body.
pub(crate) fn carried(response: &TestResponse) -> String {
    let headers: Vec<String> = response
        .headers()
        .iter()
        .map(|(name, value)| format!("{name}: {}", String::from_utf8_lossy(value.as_bytes())))
        .collect();
    format!(
        "{}\n{}\n{}",
        response.status(),
        headers.join("\n"),
        response.text()
    )
}

/// The fixture of the latest reading of `vital`.
fn vital_fixture(vital: Vital) -> &'static str {
    match vital {
        Vital::BloodPressure => "vital-blood-pressure.json",
        Vital::Pulse => "vital-pulse.json",
        Vital::Temperature => "vital-temperature.json",
        Vital::Respiration => "vital-respiration.json",
        Vital::Spo2 => "vital-spo2.json",
        Vital::Consciousness => "vital-consciousness.json",
        Vital::News2 => "vital-news2.json",
    }
}

/// The CDR's `403` under the refusal `code`. As a CDR does, it names the code
/// in a member of its own only to a request that prefers the representation
/// (ITS-REST 1.1.0 overview, `Requests_and_responses.md`).
pub(crate) fn refusal(code: &str) -> impl wiremock::Respond + use<> {
    let named = format!(
        r#"{{"type":"about:blank","title":"Forbidden","status":403,"detail":"{code}","refusal":"{code}"}}"#
    );
    let unnamed =
        format!(r#"{{"type":"about:blank","title":"Forbidden","status":403,"detail":"{code}"}}"#);
    preferring(named, unnamed)
}

/// The CDR's `403` for want of the role `required` to a user with `roles`,
/// which it names only to a request that prefers the representation.
pub(crate) fn role_refusal(required: &str, roles: &str) -> impl wiremock::Respond + use<> {
    preferring(
        format!(
            r#"{{"type":"about:blank","title":"Forbidden","status":403,"required_role":"{required}","roles":{roles}}}"#
        ),
        String::from(r#"{"type":"about:blank","title":"Forbidden","status":403}"#),
    )
}

/// A `403` with the body `named` to a request that prefers the
/// representation and `unnamed` to any other.
fn preferring(named: String, unnamed: String) -> impl wiremock::Respond {
    move |request: &wiremock::Request| {
        let prefers = request
            .headers
            .get("prefer")
            .is_some_and(|value| value == "return=representation");
        let body = if prefers { &named } else { &unnamed };
        ResponseTemplate::new(403).set_body_raw(body.clone(), "application/problem+json")
    }
}

/// Serves the invented party `uid` of `parties.json` or `login-parties.json` as the latest version
/// of its `VERSIONED_PARTY`.
#[expect(
    clippy::disallowed_types,
    reason = "the stored fixture is wrapped as the JSON the CDR serves"
)]
pub(crate) async fn serve_party(viewer: &Viewer, uid: &str) -> Result<(), Box<dyn Error>> {
    let set: serde_json::Value = serde_json::from_str(&fixture("parties.json")?)?;
    let logins: serde_json::Value = serde_json::from_str(&fixture("login-parties.json")?)?;
    let party = set["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter().map(|row| &row[0]).find(|party| {
                party["uid"]["value"]
                    .as_str()
                    .is_some_and(|version| version.starts_with(uid))
            })
        })
        .or_else(|| logins.get(uid))
        .ok_or("no such party")?;
    let mut version: serde_json::Value = serde_json::from_str(&fixture("party-version.json")?)?;
    version["uid"] = party["uid"].clone();
    version["data"] = party.clone();
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{uid}/version"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(version))
        .mount(&viewer.cdr)
        .await;
    let Some(holder) = party["performer"]["id"]["value"]
        .as_str()
        .and_then(|performer| logins.get(performer))
    else {
        return Ok(());
    };
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string_contains("p/uid/value LIKE $p0"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({ "columns": [], "rows": [[holder]] })),
        )
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

/// Where the CDR answers the status of one EHR, which names its subject and says
/// what holds of the whole record.
pub(crate) const STATUS: &str = "^/ferroehr/rest/openehr/v1/ehr/[0-9a-f-]+/ehr_status$";

/// The version `original`, canonical JSON, as the `IMPORTED_VERSION` a CDR that
/// received it answers.
pub(crate) fn imported(original: &str) -> Result<String, Box<dyn Error>> {
    let copy = fixture("composition-imported.json")?;
    let open = copy.trim_end().strip_suffix('}').ok_or("an object")?;
    Ok(format!("{open},\"item\":{original}}}"))
}
