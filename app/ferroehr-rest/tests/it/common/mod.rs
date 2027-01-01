// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Shared test fixture: the REST router over a **real** `FerroEhrService` on a
//! **real `PostgreSQL` 18** from the shared `testkit` harness (one server,
//! one migrated template database, one `CREATE DATABASE … TEMPLATE` clone
//! per call — see `tools/testkit`).
//!
//! Hold the returned [`testkit::TestDb`] guard for the test's lifetime;
//! dropping it releases the clone.

pub(crate) mod held;
pub(crate) mod pg_message;
pub(crate) mod scopes;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferroehr::config::auth_section::AuthConfig;
use ferroehr::config::rest::ApiConfig;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::grants::bootstrap::PersonGrant;
use ferroehr::party_binding::grants::operation::{GrantCeiling, Operation};
use ferroehr::service::FerroEhrService;
use ferroehr_rest::config::AppConfig;
use ferroehr_rest::extensions::access::authn::Authenticator;
use ferroehr_rest::state::AppState;
use ferrohealth_smart::config::{AuthSection, BasicSection, BasicUser, IssuerEntry};
use http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

/// The configured openEHR base path the ITS-REST routes hang off.
pub(crate) const BASE: &str = "/ferroehr/rest/openehr/v1";

/// The root FerroEHR's own extensions hang off, beside [`BASE`] (#4330).
pub(crate) const EXT: &str = "/ferroehr/rest/extensions/v1";

/// The root of the FHIR and IHE interfaces, beside [`BASE`] (#4330).
pub(crate) const FHIR: &str = "/ferroehr/rest/fhir/r4";

/// The paths below [`EXT`] the tests name relative to their namespace: every
/// route ITS-REST does not define that is no FHIR interface.
const EXTENSION_ROOTS: &[&str] = &[
    "/admin/access-delay",
    "/admin/access_policy",
    "/admin/ehr-access",
    "/admin/ehr-existence",
    "/admin/outbox",
    "/admin/registers",
    "/admin/research-objection",
    "/admin/restriction",
    "/admin/retention",
    "/definition/archetype",
    "/demographic/party_relationship",
    "/demographic/versioned_party_relationship",
    "/message",
    "/query/cohort",
];

/// The full server path of a route a test names relative to its namespace:
/// below [`EXT`] for an extension, below the REST root for `/fhir/r4/...`,
/// below [`BASE`] for everything else. A path already spelled from the REST
/// root (`/ferroehr/...`) is returned as it is.
pub(crate) fn full(relative: &str) -> String {
    if relative.starts_with("/ferroehr/") {
        return relative.to_owned();
    }
    let under = |root: &str| {
        relative
            .strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
    };
    if EXTENSION_ROOTS.iter().any(|root| under(root)) {
        format!("{EXT}{relative}")
    } else if let Some(fhir) = relative.strip_prefix("/fhir/r4") {
        format!("{FHIR}{fhir}")
    } else {
        format!("{BASE}{relative}")
    }
}

/// A fresh, fully migrated database from the shared harness.
pub(crate) async fn test_db() -> testkit::TestDb {
    let db = testkit::db().await.expect("testkit database");
    if let Ok(mut pools) = TEST_POOLS.lock() {
        pools.push(db.pool());
    }
    db
}

/// Every database this test process made through [`test_db`], which
/// [`first_party`] records the configuration's key spaces in.
static TEST_POOLS: std::sync::Mutex<Vec<PgPool>> = std::sync::Mutex::new(Vec::new());

/// A fresh, fully-migrated database and its pool. Hold the guard with the
/// pool.
pub(crate) async fn migrated_pool() -> (testkit::TestDb, PgPool) {
    let db = test_db().await;
    let pool = db.pool();
    (db, pool)
}

/// The real platform service over a fresh database.
pub(crate) async fn test_service() -> (testkit::TestDb, Arc<FerroEhrService>) {
    let (db, pool) = migrated_pool().await;
    (
        db,
        Arc::new(FerroEhrService::new(
            &ferroehr::db::domain::DomainPools::from_shared(&pool),
        )),
    )
}

/// An auth-off router whose server and service run `profile`, on an existing
/// pool.
pub(crate) async fn router_for_profile(
    profile: ferroehr::config::profile::SpecProfile,
    pool: &PgPool,
) -> Router {
    let mut config = AppConfig {
        server: server(),
        ..AppConfig::default()
    };
    config.auth.shared.enabled = false;
    config.spec_profile = profile;
    router_with(
        config,
        Arc::new(
            FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
                .with_spec_profile(profile),
        ),
    )
    .await
}

/// The assembled router over a real service with the given configuration —
/// the same wiring as [`ferroehr_rest::build_with`], split open so tests can
/// hand-tune `AppConfig` (auth modes, admin/extension toggles). Every caller
/// is looked up in the local party source over `service`, as the server does.
pub(crate) async fn router_with(config: AppConfig, service: Arc<FerroEhrService>) -> Router {
    let source = service
        .party_source(config.party_binding.namespace.clone())
        .with_creator(Arc::clone(&service));
    open_configured_key_spaces(&config).await;
    let authenticator = Authenticator::new(
        &config,
        Some(Arc::new(source)),
        Arc::new(ferrohealth_smart::sender::replay::MemoryReplayStore::new()),
    )
    .await
    .expect("test auth config is valid");
    // A router a test drives is serving, as `build_with` marks it.
    let observability = ferroehr_rest::extensions::management::Observability::default();
    observability.lifecycle.booted();
    let state = AppState::with_parts(config, service, None, observability);
    ferroehr_rest::router::router(state, authenticator)
}

/// The assembled router over a real service with authentication disabled —
/// the baseline most HTTP tests want (auth-specific tests build their own
/// [`AppConfig`] via [`router_with`]).
pub(crate) async fn test_router() -> (testkit::TestDb, Router) {
    let (db, service) = test_service().await;
    (db, unauthenticated_router(service).await)
}

/// The assembled router over `service` with authentication disabled.
pub(crate) async fn unauthenticated_router(service: Arc<FerroEhrService>) -> Router {
    let mut config = AppConfig {
        server: server(),
        ..AppConfig::default()
    };
    config.auth.shared.enabled = false;
    router_with(config, service).await
}

/// The `[server]` section the wire suites serve under: the family defaults with
/// a body ceiling that admits the operational templates they upload, which a
/// deployment raises the same way (`server.body_limit`); the IPS template
/// alone is larger than the family's 1 MiB default.
pub(crate) fn server() -> ferrohealth_server::section::ServerSection {
    ferrohealth_server::section::ServerSection {
        body_limit: ferrohealth_config::units::ByteSize::from_mib(64),
        ..ferrohealth_server::section::ServerSection::default()
    }
}

/// The unauthenticated API configuration the wire suites drive: [`BASE`] as the
/// base path, no Swagger UI, no permissive CORS, and the ADMIN group gated by
/// `admin_enabled`.
pub(crate) fn api_config(admin_enabled: bool) -> AppConfig {
    {
        let mut c = AppConfig {
            server: server(),
            api: ApiConfig {
                base_path: BASE.to_owned(),
                openapi_ui: ferroehr::config::management::AccessLevel::Off,
                ..Default::default()
            },
            auth: auth_off(),
            ..Default::default()
        };
        c.api.admin = admin_enabled;
        c
    }
}

/// The scopes a test token or a test Basic user carries when the test is not
/// about SMART: every SMART on openEHR family with every permission, and the
/// product scope that admits the ADMIN and DEMOGRAPHIC APIs. Every route then
/// passes the SMART layer, and the test exercises the layer it is about.
pub(crate) const FULL_SCOPES: &str =
    "user/composition-*.cruds user/template-*.cruds user/aql-*.cruds __ferroehr.platform";

/// The `kid` of the committed CNF test key the fixtures sign with.
const TEST_KID: &str = "cnf-smart-test";

/// The committed CNF test issuer's public key set
/// (`docs/conformance/party/smart/`), written once to a file the resource
/// server reads.
pub(crate) fn jwks_file() -> PathBuf {
    static FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let path =
            std::env::temp_dir().join(format!("ferroehr-rest-it-jwks-{}.json", std::process::id()));
        std::fs::write(
            &path,
            include_str!("../../../../../docs/conformance/party/smart/jwks.json"),
        )
        .expect("write the test key set");
        path
    })
    .clone()
}

/// The client every test token names unless it names its own.
pub(crate) const TEST_CLIENT: &str = "ferroehr-test-client";

/// The `[auth.issuer.<name>]` name the tests give the issuer `issuer`: its
/// identifier in lower case with every other character `_`, after `i_`, the
/// last 62 characters kept, the name form `ferrohealth-smart` holds a table
/// name to.
pub(crate) fn name_of(issuer: &str) -> String {
    let folded: String = issuer
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let tail = folded.len().saturating_sub(62);
    format!("i_{}", &folded[tail..])
}

/// The `[auth.issuer.<name>]` tables of `entries`, each under
/// [`name_of`] its identifier.
pub(crate) fn named(
    entries: impl IntoIterator<Item = IssuerEntry>,
) -> std::collections::BTreeMap<String, IssuerEntry> {
    entries
        .into_iter()
        .map(|entry| (name_of(entry.issuer.expose()), entry))
        .collect()
}

/// The `[auth.issuer.<name>]` tables of `entries` as [`named`] names them,
/// each holding the one of `parties` whose `issuer` is its identifier as its
/// `[auth.issuer.<name>.party]` table.
pub(crate) fn bound(
    entries: impl IntoIterator<Item = IssuerEntry>,
    parties: impl IntoIterator<Item = ferrohealth_smart::party::config::PartySection>,
) -> std::collections::BTreeMap<String, IssuerEntry> {
    let mut tables = named(entries);
    for party in parties {
        let entry = tables
            .values_mut()
            .find(|entry| entry.issuer == party.issuer)
            .expect("a party table names a trusted issuer");
        entry.party = Some(party);
    }
    tables
}

/// Adds the table of `entry` to `config` under [`name_of`] its identifier.
pub(crate) fn add_issuer(config: &mut AppConfig, entry: IssuerEntry) {
    config
        .auth
        .shared
        .issuer
        .insert(name_of(entry.issuer.expose()), entry);
}

/// The table of the issuer `issuer` in `config`.
pub(crate) fn issuer_table<'a>(config: &'a mut AppConfig, issuer: &str) -> &'a mut IssuerEntry {
    config
        .auth
        .shared
        .issuer
        .values_mut()
        .find(|entry| entry.issuer.expose() == issuer)
        .expect("the issuer is trusted")
}

pub(crate) fn entry(issuer: &str, audience: &str) -> IssuerEntry {
    IssuerEntry {
        issuer: ferrohealth_secret::secret_url::SecretUrl::new(issuer.to_owned()),
        audience: vec![audience.to_owned()],
        ..IssuerEntry::default()
    }
}

/// `service` with `operations` allowed beside the operations its ceiling
/// allows already.
pub(crate) fn allowing(service: &FerroEhrService, operations: &[Operation]) {
    let held = service.grants().ceiling();
    service.grants().set_ceiling(GrantCeiling::new(
        held.allowed().chain(operations.iter().copied()),
    ));
}

/// [`ferroehr_rest::build_with`] after [`open_configured_key_spaces`].
pub(crate) async fn build_with(config: AppConfig, service: Arc<FerroEhrService>) -> Router {
    Box::pin(open_configured_key_spaces(&config)).await;
    Box::pin(ferroehr_rest::build_with(config, service))
        .await
        .expect("the router builds")
}

/// [`ferroehr_rest::build_full`] after [`open_configured_key_spaces`].
pub(crate) async fn build_full(
    config: AppConfig,
    service: Arc<FerroEhrService>,
    authz: Option<Arc<ferroehr_rest::extensions::access::authz::AuthzHandle>>,
    observability: ferroehr_rest::extensions::management::Observability,
) -> Router {
    Box::pin(open_configured_key_spaces(&config)).await;
    Box::pin(ferroehr_rest::build_full(
        config,
        service,
        authz,
        observability,
    ))
    .await
    .expect("the router builds")
}

/// The `[auth]` table of `section`, with no vendor adapter table.
pub(crate) fn auth(section: AuthSection) -> AuthConfig {
    AuthConfig {
        shared: Box::new(section),
        ..AuthConfig::default()
    }
}

/// The `[auth]` table trusting the issuers `entries`.
pub(crate) fn trusting(entries: Vec<IssuerEntry>) -> AuthConfig {
    auth(AuthSection {
        issuer: named(entries),
        ..AuthSection::default()
    })
}

/// Authentication switched off.
pub(crate) fn auth_off() -> AuthConfig {
    auth(AuthSection {
        enabled: false,
        ..AuthSection::default()
    })
}

/// Bearer authentication trusting `issuer` for `audience`, its key set read
/// from the committed test key's file — no authorization server is reached.
pub(crate) fn issuer_auth(issuer: &str, audience: &str) -> AuthConfig {
    trusting(vec![IssuerEntry {
        jwks_file: jwks_file().display().to_string(),
        ..entry(issuer, audience)
    }])
}

static METADATA_ISSUER: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();

/// The URI of an authorization server shared by the whole test binary: it
/// serves RFC 8414 metadata naming a `token_endpoint` and the committed test
/// key set, so a server that serves the SMART discovery document can boot
/// against it. `wiremock` runs each server on a thread of its own, so the one
/// started here outlives the runtime of the test that started it.
pub(crate) async fn metadata_issuer() -> &'static str {
    METADATA_ISSUER
        .get_or_init(|| async {
            use stub_server::MockServer;
            use wiremock::matchers::{method, path};
            use wiremock::{Mock, ResponseTemplate};
            let server = MockServer::start().await;
            let uri = server.uri();
            Mock::given(method("GET"))
                .and(path("/.well-known/oauth-authorization-server"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "issuer": uri,
                    "jwks_uri": format!("{uri}/jwks"),
                    "authorization_endpoint": format!("{uri}/authorize"),
                    "token_endpoint": format!("{uri}/token"),
                    "grant_types_supported": ["authorization_code", "client_credentials"],
                    "token_endpoint_auth_methods_supported": ["client_secret_basic"],
                    "response_types_supported": ["code"],
                    "code_challenge_methods_supported": ["S256"],
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/jwks"))
                .respond_with(ResponseTemplate::new(200).set_body_string(include_str!(
                    "../../../../../docs/conformance/party/smart/jwks.json"
                )))
                .mount(&server)
                .await;
            Box::leak(Box::new(server));
            uri
        })
        .await
}

/// The URI [`metadata_issuer`] started; call it only after that has run.
pub(crate) fn started_metadata_issuer() -> &'static str {
    METADATA_ISSUER
        .get()
        .expect("metadata_issuer runs before a token names it")
}

/// Bearer authentication trusting the issuers `persons` and `patients`, both
/// for `audience`, both reading the committed test key set and both binding
/// their logins ([`bind_issuer`]): patients and professionals sign in at
/// separate issuers.
pub(crate) fn persons_and_patients(persons: &str, patients: &str, audience: &str) -> AuthConfig {
    let jwks_file = jwks_file().display().to_string();
    let bound = |issuer: &str| ferrohealth_smart::party::config::PartySection {
        identifier_issuer: logins_of(issuer),
        identifier_type: "guid".to_owned(),
        ..ferrohealth_smart::party::config::PartySection::default()
    };
    trusting(vec![
        IssuerEntry {
            jwks_file: jwks_file.clone(),
            party: Some(bound(persons)),
            ..entry(persons, audience)
        },
        IssuerEntry {
            jwks_file,
            party: Some(bound(patients)),
            ..entry(patients, audience)
        },
    ])
}

/// The RBAC rules whose privileged roles the tokens of `issuer` may grant.
pub(crate) fn rbac_trusting(issuer: &str) -> ferroehr::config::authz::RbacConfig {
    ferroehr::config::authz::RbacConfig {
        role_issuers: vec![name_of(issuer)],
        ..ferroehr::config::authz::RbacConfig::default()
    }
}

/// The Basic users `(user, Argon2id PHC hash)`, each a credential alone.
pub(crate) fn basic_section(users: &[(&str, &str)]) -> BasicSection {
    BasicSection {
        users: users
            .iter()
            .map(|(user, hash)| BasicUser {
                user: (*user).to_owned(),
                password_hash: Some(secrecy::SecretString::from((*hash).to_owned())),
                password_hash_file: None,
            })
            .collect(),
        cache_ttl: ferrohealth_config::units::Duration::from_secs(60),
    }
}

/// The Argon2id PHC hash of `password`, under a fixed salt so the fixtures
/// stay hermetic, at the default (OWASP-floor) costs.
pub(crate) fn hash_password(password: &str) -> String {
    use argon2::password_hash::PasswordHasher as _;
    argon2::Argon2::default()
        .hash_password_with_salt(password.as_bytes(), b"1234567890123456")
        .expect("hash")
        .to_string()
}

/// The `persons` issuer the test Basic users bind under; it signs nothing.
pub(crate) const BASIC_ISSUER: &str = "https://basic-users.ferroehr.invalid";

/// The identifier issuer of the test Basic users' binding keys.
pub(crate) const BASIC_LOGIN: &str = "urn:ferroehr:basic-user";

/// Turns Basic authentication on in `config` for each `(user, roles)` and
/// commits each user's `PERSON` with its grants into `pool`, which `service`
/// honours ([`basic_users`], [`grant_basic_users`]).
pub(crate) async fn with_basic_users(
    config: &mut AppConfig,
    service: &FerroEhrService,
    pool: &PgPool,
    users: &[(&str, &[&str])],
) {
    basic_users(config, users);
    grant_basic_users(service, pool, users).await;
}

/// Turns Basic authentication on in `config` for the one user `user`, with
/// the password `pw`: the first administrator, bound to no party, holding
/// `admin_role` and the product scope from the configuration alone.
pub(crate) fn first_admin_only(config: &mut AppConfig, user: &str) {
    let hash = hash_password("pw");
    config.auth.shared.enabled = true;
    config.auth.shared.basic = Some(basic_section(&[(user, hash.as_str())]));
    config.rbac.first_admin = Some(user.to_owned());
}

/// Turns Basic authentication on in `config` for each `(user, roles)`, every
/// user with the password `pw`, beside the issuers `config` trusts already.
///
/// Each user is a person bound to the `PERSON` carrying its own name as its
/// key under [`BASIC_LOGIN`], which [`grant_basic_users`] commits with the
/// grants of [`FULL_SCOPES`] and the roles; the user holding `admin_role` is
/// `[authz.rbac] first_admin`, since no grant gives the admin role.
pub(crate) fn basic_users(config: &mut AppConfig, users: &[(&str, &[&str])]) {
    let hash = hash_password("pw");
    let entries: Vec<(&str, &str)> = users
        .iter()
        .map(|(user, _)| (*user, hash.as_str()))
        .collect();
    let shared = &mut config.auth.shared;
    shared.enabled = true;
    shared.basic = Some(basic_section(&entries));
    shared
        .issuer
        .retain(|_, entry| entry.issuer.expose() != BASIC_ISSUER);
    add_issuer(
        config,
        IssuerEntry {
            jwks_file: jwks_file().display().to_string(),
            audience: vec!["ferroehr-basic-users".to_owned()],
            party: Some(ferrohealth_smart::party::config::PartySection {
                identifier_issuer: BASIC_LOGIN.to_owned(),
                identifier_type: "guid".to_owned(),
                group_claim: "groups".to_owned(),
                group_identifier_issuer: "urn:ferroehr:groups".to_owned(),
                ..ferrohealth_smart::party::config::PartySection::default()
            }),
            ..entry(BASIC_ISSUER, "ferroehr-basic-users")
        },
    );
    config.party_binding.basic_user = users
        .iter()
        .map(|(user, _)| ferroehr::config::binding::BasicUserKey {
            user: (*user).to_owned(),
            key_issuer: BASIC_LOGIN.to_owned(),
            key: (*user).to_owned(),
        })
        .collect();
    let admin = config.rbac.admin_role.clone();
    config.rbac.first_admin = users
        .iter()
        .find(|(_, roles)| roles.iter().any(|role| role.eq_ignore_ascii_case(&admin)))
        .map(|(user, _)| (*user).to_owned());
}

/// Adds to the Basic users of `config` the user `user`, with the password
/// `pw`, bound to the `PERSON` carrying the key `key` under the identifier
/// issuer `issuer`, which a test commits itself.
pub(crate) fn portal_basic_user(config: &mut AppConfig, user: &str, (issuer, key): (&str, &str)) {
    let hash = hash_password("pw");
    let added = basic_section(&[(user, hash.as_str())]).users;
    let basic = config.auth.shared.basic.as_mut();
    basic
        .expect("Basic authentication is on")
        .users
        .extend(added);
    let mapped = ferroehr::config::binding::BasicUserKey {
        user: user.to_owned(),
        key_issuer: issuer.to_owned(),
        key: key.to_owned(),
    };
    config.party_binding.basic_user.push(mapped);
}

/// Commits the `PERSON` of each Basic user `(user, roles)` of
/// [`basic_users`] into `pool`, with a `ROLE` granting it [`FULL_SCOPES`] and
/// its roles, and lets `service` honour both grants; the server never
/// honours a grant of a privileged role.
///
/// The commits go through a service of their own, which records no access,
/// so a test of what `service` records sees only its own requests; a user
/// whose `PERSON` exists already is left as it is, so every replica of a
/// test may call it.
pub(crate) async fn grant_basic_users(
    service: &FerroEhrService,
    pool: &PgPool,
    users: &[(&str, &[&str])],
) {
    open_key_spaces(pool, &[BASIC_LOGIN]).await;
    let honoured = [Operation::HoldRoles, Operation::HoldScopes];
    allowing(service, &honoured);
    let committer = binding_service(pool)
        .with_outbox_gate(ferroehr::extensions::outbox::OutboxGate::WhileGranted);
    allowing(&committer, &honoured);
    for (user, roles) in users {
        if bound_already(pool, BASIC_LOGIN, user).await {
            continue;
        }
        let (uid, _) =
            crate::party_binding_http::professional_of(&committer, BASIC_LOGIN, user, "532").await;
        let person = crate::party_binding_http::vo(&uid).0;
        let scopes = FULL_SCOPES
            .split_whitespace()
            .map(
                |scope| ferroehr::party_binding::grants::bootstrap::GrantElement::Text {
                    code: "scope".to_owned(),
                    text: scope.to_owned(),
                },
            )
            .collect();
        let held = roles
            .iter()
            .map(
                |role| ferroehr::party_binding::grants::bootstrap::GrantElement::Text {
                    code: "role".to_owned(),
                    text: (*role).to_owned(),
                },
            )
            .collect::<Vec<_>>();
        let mut grants = vec![(Operation::HoldScopes, scopes)];
        if !held.is_empty() {
            grants.push((Operation::HoldRoles, held));
        }
        for (operation, elements) in grants {
            committer
                .grant_person(&PersonGrant {
                    person,
                    operation,
                    elements,
                })
                .await
                .expect("the Basic user's PERSON is granted");
        }
    }
}

/// A service over `pool` binding by the mapping of
/// [`crate::party_binding_http::mapping`], as a Basic user of
/// [`with_basic_users`] needs.
pub(crate) fn binding_service(pool: &PgPool) -> FerroEhrService {
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
        .with_binding_mapping(crate::party_binding_http::mapping())
}

/// A Basic `Authorization` field value for `user`, with the password
/// [`with_basic_users`] gives every user.
pub(crate) fn basic_credential(user: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:pw").as_bytes())
    )
}

/// The namespace the synthetic patient subjects of the audit tests are issued
/// in.
pub(crate) const TEST_SUBJECTS: &str = "urn:ferroehr:test-subjects";

/// An `EHR_STATUS` whose subject is the `PERSON` `subject` of
/// [`TEST_SUBJECTS`], the body of an EHR create that stores that subject.
pub(crate) fn subject_status(subject: &str) -> String {
    serde_json::json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": {
            "_type": "PARTY_SELF",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": TEST_SUBJECTS,
                "type": "PERSON",
                "id": { "_type": "GENERIC_ID", "value": subject, "scheme": "local" }
            }
        },
        "is_queryable": true,
        "is_modifiable": true
    })
    .to_string()
}

/// An audited app over the local Audit Record Repository, with `user` an
/// ADMIN, every EHR resolving to the synthetic `subject`, and one EHR that
/// `user` created with that subject stored in its `EHR_STATUS`; returns the
/// EHR id with the store's pool.
pub(crate) async fn audited_app(
    subject: &'static str,
    user: &str,
) -> (testkit::TestDb, PgPool, Router, String) {
    use ferroehr::system_log::sender::{
        AuditHandle, ResolvedSubject, SubjectLookup, SubjectResolver, start,
    };
    let (db, pool) = migrated_pool().await;
    let audit = local_audit();
    let resolver: SubjectResolver = Arc::new(move |_ehr_id| {
        Box::pin(async move {
            SubjectLookup::Found(ResolvedSubject {
                id: subject.to_owned(),
                namespace: Some(TEST_SUBJECTS.to_owned()),
            })
        })
    });
    let (sender, _handle): (_, AuditHandle) = start(audit, Some(resolver), pool.clone())
        .await
        .expect("the audit sender");
    let svc = Arc::new(
        binding_service(&pool)
            .with_audit(sender)
            .with_audit_store(ferroehr::system_log::store::AuditStore::new(pool.clone())),
    );
    let mut config = api_config(true);
    with_basic_users(&mut config, &svc, &pool, &[(user, &["ADMIN"])]).await;
    let app = build_full(
        config,
        svc,
        None,
        ferroehr_rest::extensions::management::Observability::default(),
    )
    .await;
    let req = Request::post(format!("{BASE}/ehr"))
        .header(header::AUTHORIZATION, basic_credential(user))
        .header(header::CONTENT_TYPE, "application/json")
        .header("Prefer", "return=representation")
        .body(Body::from(subject_status(subject)))
        .expect("the EHR create request");
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let value: Value = serde_json::from_str(&body).expect("EHR json");
    let ehr = value
        .pointer("/ehr_id/value")
        .and_then(Value::as_str)
        .expect("ehr_id")
        .to_owned();
    (db, pool, app, ehr)
}

/// An `Authorization` field value carrying `claims` as an RFC 9068 access
/// token (`typ` `at+jwt`) signed with the committed test key.
///
/// The RFC 9068 §2.2 claims a test leaves out are filled in (`iat`, `jti`,
/// `client_id`), and a token whose claims name no `scope` carries
/// [`FULL_SCOPES`], so only a test about the scopes needs to name them.
pub(crate) fn bearer(claims: &Value) -> String {
    sign(claims, None)
}

/// The [`bearer`] of `claims` with no `omitted` claim, not even the default
/// [`bearer`] fills in.
pub(crate) fn bearer_without(claims: &Value, omitted: &str) -> String {
    sign(claims, Some(omitted))
}

/// The `Authorization` value of `claims`, the defaults filled in and
/// `omitted` removed.
fn sign(claims: &Value, omitted: Option<&str>) -> String {
    let mut claims = claims.clone();
    let now = jiff::Timestamp::now().as_second();
    if let Some(object) = claims.as_object_mut() {
        object.entry("iat").or_insert(serde_json::json!(now));
        object
            .entry("jti")
            .or_insert_with(|| serde_json::json!(uuid::Uuid::now_v7().to_string()));
        object
            .entry("client_id")
            .or_insert(serde_json::json!(TEST_CLIENT));
        object
            .entry("scope")
            .or_insert(serde_json::json!(FULL_SCOPES));
        if let Some(omitted) = omitted {
            object.remove(omitted);
        }
    }
    let mut header = Header::new(Algorithm::RS256);
    header.typ = Some("at+jwt".to_owned());
    header.kid = Some(TEST_KID.to_owned());
    let key = EncodingKey::from_rsa_pem(include_bytes!(
        "../../../../../docs/conformance/party/smart/cnf-smart-test.key.pem"
    ))
    .expect("the committed test key");
    let token = encode(&header, &claims, &key).expect("encode");
    format!("Bearer {token}")
}

/// The operator `name` of a `ferroehr` command, as the binary names one.
pub(crate) fn operator(name: &str) -> ferroehr::versioning::committer::CommitterIdentity {
    ferroehr::versioning::committer::CommitterIdentity {
        subject: name.to_owned(),
        id_type: "operator",
        issuer: None,
        local_issuer: ferroehr::service::DEFAULT_SYSTEM_ID.into(),
        client: Some("os:operator/1001".to_owned()),
        person: false,
        party: None,
        representative: false,
        bound: None,
        system: false,
        agent: None,
        external: None,
    }
}

/// Auditing on, recording to the local audit store with no retention or
/// verification schedule.
pub(crate) fn local_audit() -> ferroehr::system_log::config::AuditConfig {
    ferroehr::system_log::config::AuditConfig {
        enabled: true,
        store: ferroehr::system_log::config::StoreConfig {
            verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            full_verify_interval: ferrohealth_config::units::Duration::from_secs(0),
            max_verify_lag: ferrohealth_config::units::Duration::from_secs(0),
            ..ferroehr::system_log::config::StoreConfig::default()
        },
        ..ferroehr::system_log::config::AuditConfig::default()
    }
}

/// A router built with `config` over a fresh real service; hold the returned
/// database guard for the test's lifetime.
pub(crate) async fn app(config: AppConfig) -> (testkit::TestDb, Router) {
    let (db, service) = test_service().await;
    (db, router_with(config, service).await)
}

/// [`app`] with the `PERSON`s of the Basic users `users` of [`basic_users`]
/// committed with their grants ([`grant_basic_users`]), and a `PERSON` for
/// each `(issuer, sub)` of `bound` ([`bind_issuer`], [`bind_subjects`]).
pub(crate) async fn app_granting(
    config: AppConfig,
    users: &[(&str, &[&str])],
    bound: &[(&str, &str)],
) -> (testkit::TestDb, Router) {
    let (db, pool) = migrated_pool().await;
    let service = Arc::new(FerroEhrService::new(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    ));
    grant_basic_users(&service, &pool, users).await;
    bind_subjects(&pool, bound).await;
    (db, router_with(config, service).await)
}

/// The identifier issuer the logins of the issuer `issuer` bind
/// under in [`bind_issuer`].
pub(crate) fn logins_of(issuer: &str) -> String {
    format!("{issuer}/logins")
}

/// Binds the logins of the issuer `issuer` in `config`: once a party table
/// binds the Basic users, every person is bound, the tokens of every issuer
/// included.
pub(crate) fn bind_issuer(config: &mut AppConfig, issuer: &str) {
    issuer_table(config, issuer).party = Some(ferrohealth_smart::party::config::PartySection {
        identifier_issuer: logins_of(issuer),
        identifier_type: "guid".to_owned(),
        ..ferrohealth_smart::party::config::PartySection::default()
    });
}

/// Commits into `pool` the `PERSON` each login `(issuer, sub)` binds to under
/// [`bind_issuer`], unless one carries its key already.
pub(crate) async fn bind_subjects(pool: &PgPool, bound: &[(&str, &str)]) {
    let committer = binding_service(pool);
    for (issuer, sub) in bound {
        let logins = logins_of(issuer);
        open_key_spaces(pool, &[logins.as_str()]).await;
        if !bound_already(pool, &logins, sub).await {
            crate::party_binding_http::professional_of(&committer, &logins, sub, "532").await;
        }
    }
}

/// Commits into `pool` the `PERSON` of the patient whose login is `login`
/// under [`bind_issuer`] of `issuer`, with no professional `ROLE`, unless one
/// carries that key already; its container id. A patient's token is the
/// patient only when its login is a key of the launch EHR's subject (#6080).
pub(crate) async fn patient_person(pool: &PgPool, issuer: &str, login: &str) -> uuid::Uuid {
    let logins = logins_of(issuer);
    open_key_spaces(pool, &[logins.as_str()]).await;
    if let Some(person) = bound_person(pool, &logins, login).await {
        return person;
    }
    let committer = binding_service(pool);
    let body = crate::party_binding_http::person(&logins, login);
    let created = Box::pin(committer.party_create(
        ferroehr::service::demographic::types::PartyKind::Person,
        crate::party_binding_http::write(&body, "532", None),
    ))
    .await
    .expect("the patient's PERSON commits");
    crate::party_binding_http::vo(&crate::party_binding_http::uid(&created)).0
}

/// Commits through `svc` the `PERSON` of the shipped patient template named
/// `display`, whose binding key is `login` under `issuer`, as the default
/// person mapping writes it; its container id.
pub(crate) async fn shipped_patient(
    svc: &FerroEhrService,
    (issuer, login): (&str, &str),
    display: &str,
) -> String {
    let binding = ferroehr::config::binding::PartyBindingConfig::default();
    let template_id = ferroehr::party_binding::shipped::PATIENT;
    let template = binding
        .person()
        .template
        .iter()
        .find(|template| template.template_id == template_id)
        .expect("the shipped mapping names the patient template");
    let name = binding
        .person()
        .attribute
        .iter()
        .find(|attribute| attribute.name)
        .and_then(|attribute| attribute.path_for(template_id))
        .expect("the shipped mapping names the patient's name");
    let mut values = Vec::new();
    for (path, text, identifier_type) in [
        (
            template.key.path.as_str(),
            login,
            template.key.identifier_type.as_str(),
        ),
        (name, display, ""),
    ] {
        let value = svc
            .mapped_text_value(template_id, path, text, (issuer, identifier_type))
            .await
            .expect("the template draws the value");
        values.push((path.to_owned(), value));
    }
    let body = svc
        .mapped_party_body(None, template_id, &values)
        .await
        .expect("the patient's PERSON body");
    let created = Box::pin(svc.party_create(
        ferroehr::service::demographic::types::PartyKind::Person,
        crate::party_binding_http::write(&body, "532", None),
    ))
    .await
    .expect("the patient's PERSON commits");
    crate::party_binding_http::vo(&crate::party_binding_http::uid(&created)).to_string()
}

/// An `EHR_STATUS` whose subject is the `PERSON` `person` of this CDR's
/// demographic namespace, the body of an EHR create that stores it.
pub(crate) fn person_status(person: uuid::Uuid) -> Value {
    serde_json::json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": {
            "_type": "PARTY_SELF",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": "demographic",
                "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": person.to_string() }
            }
        },
        "is_queryable": true,
        "is_modifiable": true
    })
}

/// Creates through `svc` the EHR whose subject is the `PERSON` `person`
/// ([`person_status`]); its id.
pub(crate) async fn person_ehr(svc: &FerroEhrService, person: uuid::Uuid) -> String {
    let status = openehr_its::json::from_canonical_value::<openehr_rm::prelude::EhrStatus>(
        &person_status(person),
    )
    .expect("an EHR_STATUS");
    let (ehr, _) = Box::pin(svc.create_ehr_meta(
        ferroehr::service::version_update::WriteRequest::new(Some(status)),
    ))
    .await
    .expect("the EHR commits");
    ehr.to_string()
}

/// Grants the `PERSON` of the Basic user `user` of [`with_basic_users`]
/// `operation` in `pool`, and lets `service` honour it: an operation such as
/// `read_subject_audit` or `access_service` a deployment grants a person.
pub(crate) async fn grant_to(
    service: &FerroEhrService,
    pool: &PgPool,
    user: &str,
    operation: Operation,
) {
    allowing(service, &[operation]);
    let committer = binding_service(pool);
    allowing(&committer, &[operation]);
    let person = bound_person(pool, BASIC_LOGIN, user)
        .await
        .expect("the Basic user's PERSON is committed");
    committer
        .grant_person(&PersonGrant {
            person,
            operation,
            elements: Vec::new(),
        })
        .await
        .expect("the PERSON is granted");
}

/// Whether a live `PERSON` in `pool` carries the key `key` under `issuer`.
async fn bound_already(pool: &PgPool, issuer: &str, key: &str) -> bool {
    bound_person(pool, issuer, key).await.is_some()
}

/// The `PERSON` the subject `sub` of the issuer `issuer` of [`bind_subjects`]
/// is bound to.
pub(crate) async fn issuer_person(pool: &PgPool, issuer: &str, sub: &str) -> uuid::Uuid {
    bound_person(pool, &logins_of(issuer), sub)
        .await
        .expect("the subject is bound to a PERSON")
}

/// The `PERSON` the Basic user `user` of [`grant_basic_users`] is bound to.
pub(crate) async fn basic_person(pool: &PgPool, user: &str) -> uuid::Uuid {
    bound_person(pool, BASIC_LOGIN, user)
        .await
        .expect("the Basic user is bound to a PERSON")
}

/// `access_directives` settings of the `access default` code `default`, whose
/// gate-keepers are the `PERSON`s `gate_keepers`.
pub(crate) fn access_settings(default: &str, gate_keepers: &[uuid::Uuid]) -> Value {
    let mut settings = serde_json::json!({
        "_type": "ACCESS_DIRECTIVE_SETTINGS",
        "default_access": { "_type": "DV_CODED_TEXT", "value": default,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID",
                    "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                "code_string": default } }
    });
    if !gate_keepers.is_empty() {
        settings["gate_keepers"] = gate_keepers
            .iter()
            .map(|person| {
                serde_json::json!({ "_type": "PARTY_IDENTIFIED",
                    "external_ref": { "_type": "PARTY_REF", "namespace": "demographic",
                        "type": "PERSON",
                        "id": { "_type": "HIER_OBJECT_ID", "value": person.to_string() } } })
            })
            .collect();
    }
    settings
}

/// A deny directive of the access control `kind` (`restriction` or
/// `opt_out`) that a declared emergency lifts, covering the versioned objects
/// `objects`, or the whole EHR when there are none (EHDS Art. 8 and Art. 10).
pub(crate) fn access_directive(kind: &str, objects: &[&str]) -> Value {
    let term = |code: &str| {
        serde_json::json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID",
                    "value": ferroehr::party_binding::policy_mark::TERMINOLOGY },
                "code_string": code } })
    };
    let provision = |code: &str| {
        let mut value = term(code);
        value["defining_code"]["terminology_id"]["value"] = serde_json::json!(
            openehr_rm::draft::access_control::terminology::TERMINOLOGY_ID_CONSENT_PROVISION_TYPE
        );
        value
    };
    let mut directive = serde_json::json!({
        "_type": "ACCESS_DIRECTIVE",
        "name": { "_type": "DV_TEXT", "value": kind },
        "archetype_node_id": "at0001",
        "kind": term(kind),
        "effect": provision("deny"),
        "emergency_override": true
    });
    if !objects.is_empty() {
        let refs: Vec<Value> = objects
            .iter()
            .map(|id| {
                serde_json::json!({ "_type": "OBJECT_REF", "namespace": "local",
                    "type": "VERSIONED_COMPOSITION",
                    "id": { "_type": "HIER_OBJECT_ID", "value": id } })
            })
            .collect();
        directive["data"] = serde_json::json!([{ "objects": refs }]);
    }
    directive
}

/// `access_directives` settings, open where no directive applies, holding
/// `directives`.
pub(crate) fn directive_settings(directives: &[Value]) -> Value {
    let mut settings = access_settings("open", &[]);
    if !directives.is_empty() {
        settings["directives"] = Value::Array(directives.to_vec());
    }
    settings
}

/// The header the default configuration reads the reason for a justified
/// access from.
pub(crate) const REASON_HEADER: &str = "x-access-reason";

/// The header the default configuration reads the declared purpose from.
pub(crate) const PURPOSE_HEADER: &str = "x-purpose-of-use";

/// A justification of an access policy for the `HL7_ActReason` `purposes`,
/// an emergency one when `emergency`, invoked by the callers of the `access
/// caller kind` codes `kinds`.
pub(crate) fn justification(purposes: &[&str], emergency: bool, kinds: &[&str]) -> Value {
    let coded = |terminology: &str, code: &str| {
        serde_json::json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code } })
    };
    serde_json::json!({
        "_type": "ACCESS_JUSTIFICATION",
        "emergency": emergency,
        "purposes": purposes.iter().map(|code| coded("HL7_ActReason", code)).collect::<Vec<_>>(),
        "applies_to": kinds
            .iter()
            .map(|kind| serde_json::json!({ "_type": "ACCESS_ACTOR_SCOPE",
                "caller_kind": coded("openehr_access", kind) }))
            .collect::<Vec<_>>(),
    })
}

/// Commits, as the controller, the first access policy, holding
/// `justifications`, when there are any, and `members`.
pub(crate) async fn commit_justified_policy(
    svc: &FerroEhrService,
    justifications: &[Value],
    members: &Value,
) {
    let archetype = "openEHR-EHR-ACCESS_POLICY.controller.v1";
    let mut policy = serde_json::json!({
        "_type": "ACCESS_POLICY",
        "name": { "_type": "DV_TEXT", "value": "Access policy" },
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.2.0" },
        "controller": { "_type": "PARTY_REF", "namespace": "demographic", "type": "ORGANISATION",
            "id": { "_type": "HIER_OBJECT_ID", "value": "2c3d4e5f-6a7b-4c8d-9e0f-a1b2c3d4e5f7" } },
        "care_relationship_required": false,
        "purpose_required": false
    });
    if !justifications.is_empty() {
        policy["justifications"] = Value::Array(justifications.to_vec());
    }
    if let (Some(p), Some(members)) = (policy.as_object_mut(), members.as_object()) {
        p.extend(members.clone());
    }
    svc.put_access_policy(
        &ferroehr::service::admin::access_policy::PolicyPrecondition::Create,
        &policy,
    )
    .await
    .expect("the controller commits the policy");
}

/// Commits `settings` as the `EHR_ACCESS` settings of `ehr_id` through the
/// controller's service call, over the current version.
pub(crate) async fn commit_access_settings(svc: &FerroEhrService, ehr_id: EhrId, settings: Value) {
    let versions = svc
        .ehr_access_versions(ehr_id)
        .await
        .expect("the EHR_ACCESS versions read");
    let (current, _) = versions.first().expect("a current EHR_ACCESS version");
    svc.commit_ehr_access_settings(ehr_id, current, settings)
        .await
        .expect("the controller commits the settings");
}

/// Records each of `issuers` as an `active` key space in `pool`, as a
/// replica's first fill does for its mapping's key issuers: a key binds only
/// under an active key space (`ferroehr::party_binding::key_space`), and a
/// test service takes no lease.
pub(crate) async fn open_key_spaces(pool: &PgPool, issuers: &[&str]) {
    for issuer in issuers {
        sqlx::query(
            "INSERT INTO party.binding_key_space (issuer, state) VALUES ($1, 'active') \
             ON CONFLICT (issuer) DO UPDATE SET state = 'active'",
        )
        .bind(issuer)
        .execute(pool)
        .await
        .expect("the key space is recorded");
    }
}

/// Records the key issuers `config` declares, each `[auth.issuer.<name>.party]`
/// `identifier_issuer`, as `active` key spaces in
/// every live database of this test process that holds no lease, as a
/// replica booting on `config` fills them; a database with a lease has its
/// key spaces kept by its replicas.
pub(crate) async fn open_configured_key_spaces(config: &AppConfig) {
    let Ok(resolved) =
        ferroehr::config::auth::resolve(&config.auth.shared, &config.audience_bases())
    else {
        return;
    };
    let spaces: Vec<String> = ferroehr::config::binding::key_issuers(&resolved)
        .into_iter()
        .collect();
    let pools = TEST_POOLS.lock().map_or_default(|pools| pools.clone());
    let spaces: Vec<&str> = spaces.iter().map(String::as_str).collect();
    for pool in &pools {
        // A database whose test dropped it answers no query and serves no
        // request, so it is no database to record the key spaces in.
        let Ok(leased) =
            sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM party.binding_lease)")
                .fetch_one(pool)
                .await
        else {
            continue;
        };
        if !leased {
            open_key_spaces(pool, &spaces).await;
        }
    }
}

/// The live `PERSON` in `pool` carrying the key `key` under `issuer`.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
pub(crate) async fn bound_person(pool: &PgPool, issuer: &str, key: &str) -> Option<uuid::Uuid> {
    let party = ferroehr::db::domain_pool_from(pool, ferroehr::db::domain::Domain::Party);
    let today = jiff::ZonedDateTime::now()
        .with_time_zone(jiff::tz::TimeZone::UTC)
        .date()
        .to_string();
    let mut conn = party.acquire().await.expect("a connection");
    ferroehr::party_binding::lookup::key_rows(&mut conn, issuer, "guid", key, &today)
        .await
        .expect("the binding key reads")
        .iter()
        .find(|row| row.live)
        .map(|row| row.party_id)
}

/// Drive one request through `app` and return its status, headers and body.
pub(crate) async fn send(
    app: &Router,
    req: Request<Body>,
) -> (StatusCode, header::HeaderMap, String) {
    let resp = app.clone().oneshot(req).await.expect("response");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// [`send`] without the response headers.
pub(crate) async fn send_body(app: &Router, req: Request<Body>) -> (StatusCode, String) {
    let (status, _headers, body) = send(app, req).await;
    (status, body)
}

/// [`send`] keeping only the response status.
pub(crate) async fn send_status(app: &Router, req: Request<Body>) -> StatusCode {
    app.clone().oneshot(req).await.expect("response").status()
}

/// A request under construction: [`req`] starts it, and the methods below set
/// its body and the headers the suites send most.
pub(crate) struct Req {
    builder: http::request::Builder,
    body: Body,
}

/// A `method` request for the absolute path `uri`, with an empty body until
/// [`Req::json`] or [`Req::body`] sets one.
pub(crate) fn req<U>(method: &str, uri: U) -> Req
where
    http::Uri: TryFrom<U>,
    <http::Uri as TryFrom<U>>::Error: Into<http::Error>,
{
    Req {
        builder: Request::builder().method(method).uri(uri),
        body: Body::empty(),
    }
}

impl Req {
    /// Adds the header `key: value`.
    pub(crate) fn header<K, V>(mut self, key: K, value: V) -> Self
    where
        header::HeaderName: TryFrom<K>,
        <header::HeaderName as TryFrom<K>>::Error: Into<http::Error>,
        header::HeaderValue: TryFrom<V>,
        <header::HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
    {
        self.builder = self.builder.header(key, value);
        self
    }

    /// Sets `body` as the request body.
    pub(crate) fn body(mut self, body: impl Into<Body>) -> Self {
        self.body = body.into();
        self
    }

    /// Sets `body` as an `application/json` request body.
    pub(crate) fn json(self, body: impl Into<Body>) -> Self {
        self.header(header::CONTENT_TYPE, "application/json")
            .body(body)
    }

    /// Adds `Accept: value`.
    pub(crate) fn accept<V>(self, value: V) -> Self
    where
        header::HeaderValue: TryFrom<V>,
        <header::HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
    {
        self.header(header::ACCEPT, value)
    }

    /// Adds `Prefer: return=representation`.
    pub(crate) fn prefer_representation(self) -> Self {
        self.header("Prefer", "return=representation")
    }

    /// Adds `If-Match: value`.
    pub(crate) fn if_match<V>(self, value: V) -> Self
    where
        header::HeaderValue: TryFrom<V>,
        <header::HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
    {
        self.header(header::IF_MATCH, value)
    }

    /// Adds `Authorization: credential`.
    pub(crate) fn auth<V>(self, credential: V) -> Self
    where
        header::HeaderValue: TryFrom<V>,
        <header::HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
    {
        self.header(header::AUTHORIZATION, credential)
    }

    /// The finished request.
    pub(crate) fn build(self) -> Request<Body> {
        self.builder.body(self.body).expect("request")
    }
}

/// [`send`] with the response body read as JSON.
pub(crate) async fn send_json(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let (status, _headers, body) = send(app, req).await;
    (
        status,
        serde_json::from_str(&body).expect("a JSON response body"),
    )
}

/// A bodyless request for `uri` (an absolute path, not a [`BASE`]-relative one).
pub(crate) fn request(method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .expect("request")
}

/// A bodyless `GET` of the absolute path `uri`.
pub(crate) fn get(uri: &str) -> Request<Body> {
    request("GET", uri)
}

/// A bodyless `GET` of the absolute path `uri`, carrying `credential` as the
/// `Authorization` field value.
pub(crate) fn get_authorized(uri: &str, credential: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, credential)
        .body(Body::empty())
        .expect("request")
}

/// A bodyless `DELETE` of the absolute path `uri`.
pub(crate) fn delete(uri: &str) -> Request<Body> {
    request("DELETE", uri)
}

/// A JSON `POST` of `body` to the absolute path `uri`.
pub(crate) fn post_json(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .expect("request")
}

/// The value of the response header `name`, when present and visible ASCII.
pub(crate) fn header<K: header::AsHeaderName>(
    headers: &header::HeaderMap,
    name: K,
) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The bare uid inside a weak `ETag` (`W/"{uid}"`).
pub(crate) fn etag_uid(headers: &header::HeaderMap) -> String {
    header(headers, header::ETAG)
        .expect("ETag present")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned()
}

/// Create an EHR through the released wire; return its server-assigned id
/// (read back from the create `ETag`).
pub(crate) async fn create_ehr(app: &Router) -> String {
    let (status, headers, _body) = send(app, request("POST", &format!("{BASE}/ehr"))).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create");
    etag_uid(&headers)
}

/// The vendored IPS operational template (canonical XML).
pub(crate) fn ips_opt_xml() -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt"),
    )
    .expect("ips.v0.opt vendored in openehr-its")
}

/// The Demo Vitals operational template (canonical XML) vendored in `openehr-sdt`.
pub(crate) fn demo_vitals_opt_xml() -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/openehr-sdt/tests/fixtures/better/Demo Vitals.opt"),
    )
    .expect("Demo Vitals.opt vendored in openehr-sdt")
}

/// The vendored IPS composition (canonical JSON) the template above validates.
pub(crate) fn ips_canonical_composition() -> Value {
    let text = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/ips_canonical.json",
        ),
    )
    .expect("ips_canonical.json vendored in openehr-its");
    serde_json::from_str(&text).expect("valid canonical composition")
}

/// The process's one telemetry provider for the tests, with FerroEHR's
/// instruments registered on its meter, built once as the binary builds it.
pub(crate) fn telemetry() -> &'static Arc<ferrohealth_telemetry::telemetry::Telemetry> {
    static TELEMETRY: std::sync::OnceLock<Arc<ferrohealth_telemetry::telemetry::Telemetry>> =
        std::sync::OnceLock::new();
    TELEMETRY.get_or_init(|| {
        let telemetry = ferrohealth_telemetry::telemetry::Telemetry::new(
            &ferrohealth_telemetry::section::TelemetrySection::default(),
            ferrohealth_telemetry::telemetry::Service::new(ferroehr::telemetry::SERVICE, "test"),
        )
        .expect("build the telemetry provider");
        ferroehr::telemetry::metrics::init(&telemetry.meter(ferroehr::telemetry::metrics::SCOPE));
        Arc::new(telemetry)
    })
}

/// A live console filter for `/management/loggers`, its subscriber kept for
/// the life of the test process.
pub(crate) fn log_filter() -> ferroehr_rest::extensions::management::LogFilter {
    use tracing_subscriber::layer::SubscriberExt as _;

    type Live = Box<dyn tracing::Subscriber + Send + Sync>;
    static FILTER: std::sync::OnceLock<(Live, ferroehr_rest::extensions::management::LogFilter)> =
        std::sync::OnceLock::new();
    let (_subscriber, filter) = FILTER.get_or_init(|| {
        let section = ferrohealth_telemetry::section::TelemetrySection::default();
        let layers = telemetry()
            .layers::<tracing_subscriber::Registry, _>(
                &section,
                &ferrohealth_telemetry::telemetry::Console::new(false, None),
                std::io::sink,
            )
            .expect("console layers");
        let subscriber: Live = Box::new(tracing_subscriber::registry().with(layers.layers));
        (
            subscriber,
            ferroehr_rest::extensions::management::LogFilter {
                handle: layers.filter,
                boot: section.filter,
            },
        )
    });
    filter.clone()
}

/// The FHIR `AuditEvent` the audit store serves for the record at position
/// `chain_seq` of the chain named `chain`, as `audit.access_trail` names it.
pub(crate) async fn rendered_audit_event(pool: &PgPool, chain: &str, chain_seq: i64) -> Value {
    use ferroehr::system_log::store::chains::AuditChain;
    let chain = AuditChain::named(chain).expect("a chain the trail names");
    ferroehr::system_log::store::AuditStore::new(pool.clone())
        .rendered(chain, chain_seq)
        .await
        .expect("render the stored audit record")
        .expect("the audit record is stored")
}

/// The canonical form of the access-log entry `document`, as
/// `audit.access_log_document` reads it from its row (#5784).
pub(crate) fn canonical_entry(document: &str) -> String {
    let read = serde_json::from_str::<Value>(document).expect("an entry");
    openehr_rm::v1_2::common::change_control::canonical_form_impl::canonical_json(&read)
        .expect("the canonical form")
}

/// Sets `settings.default_access` to `value` in every stored `EHR_ACCESS`
/// version of `ehr_id`, rewriting each gzip member the clinical schema holds.
pub(crate) async fn store_default_access(pool: &PgPool, ehr_id: EhrId, value: &str) {
    let rows: Vec<(uuid::Uuid, i32, Vec<u8>)> = sqlx::query_as(
        "SELECT vo_id, sys_version, body FROM version \
         WHERE kind = 'EHR_ACCESS' AND ehr_id = $1 AND body IS NOT NULL",
    )
    .bind(ehr_id)
    .fetch_all(pool)
    .await
    .expect("the stored EHR_ACCESS bodies read");
    assert!(!rows.is_empty(), "the EHR holds an EHR_ACCESS version");
    for (vo_id, sys_version, member) in rows {
        let text = ferroehr::storage::gzip::inflate(&member).expect("the body inflates");
        let mut body: Value = serde_json::from_slice(&text).expect("the body is JSON");
        body["settings"]["default_access"] = Value::from(value);
        let member = ferroehr::storage::gzip::deflate(body.to_string().as_bytes());
        sqlx::query("UPDATE version SET body = $3 WHERE vo_id = $1 AND sys_version = $2")
            .bind(vo_id)
            .bind(sys_version)
            .bind(member)
            .execute(pool)
            .await
            .expect("store settings that do not parse");
    }
}

/// The `extract_id_key` of each `EXTRACT_ENTITY_CHAPTER` of an exported
/// EXTRACT, one per entity the export carries (RM `ehr_extract`, Content).
pub(crate) fn entity_keys(extract: &Value) -> Vec<&Value> {
    extract["chapters"]
        .as_array()
        .expect("chapters")
        .iter()
        .filter(|chapter| chapter["_type"] == "EXTRACT_ENTITY_CHAPTER")
        .map(|chapter| &chapter["extract_id_key"])
        .collect()
}
